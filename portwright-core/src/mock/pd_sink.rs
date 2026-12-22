//! The PD sink of the phone scene (API-30): how a phone on the plug answers the PD source, on the scene clock.
//!
//! The source side follows the firmware's own rules from `portwright_board::pd` ([Offer], [Phase], [Record]): the
//! attach after tCCDebounce, plug VBUS in the offer's guarded mode, one fixed 5 V PDO. The sink's timings are those
//! measured with a Google Pixel on B153A (FEATURES.md API-30): Source_Capabilities 51 ms after the attach, the
//! Request 1.9 ms after its GoodCRC, Accept 1.3 ms and PS_RDY 4.6 ms after the Request. Like the Pixel, the phone
//! asks for the whole offer up to 3 A and sets Capability Mismatch below 3 A.

use std::collections::VecDeque;

use portwright_api::{PdSource, PdSourceError, VbusMode, VbusState};
use portwright_board::pd::{
    CC_DEBOUNCE_MS, Kind, Offer, Phase, Port, Record, Rp, SRC_RECOVER_MS, Sop, TxOutcome, safety,
};
use wire_weaver::prelude::*;
use ww_si::Second;

use super::scene::{Scene, SceneState};
use super::{MockServer, MockState};

/// From the source's start to the debounced attach.
const ATTACH_US: u64 = CC_DEBOUNCE_MS * 1_000;
/// From the attach to plug VBUS on.
const VBUS_ON_US: u64 = 200;
/// From the attach to the end of Source_Capabilities: the 50 ms VBUS settle, then the message.
const CAPS_US: u64 = 51_000;
/// From the end of a message to the end of its GoodCRC.
const GOOD_CRC_US: u64 = 250;
/// From the GoodCRC of Source_Capabilities to the end of the Request.
const REQUEST_US: u64 = 1_900;
/// From the Request to the end of Accept.
const ACCEPT_US: u64 = 1_300;
/// From the Request to the end of PS_RDY.
const PS_RDY_US: u64 = 4_600;

/// The most the phone asks for, in the RDO's 10 mA unit: 3 A.
const SINK_MAX_10MA: u16 = 300;
/// The share of its contract's operating current the phone draws at most.
const CONTRACT_SHARE: f64 = 0.9;

/// PD message types of the header (PD 3.2 Tab. 6.5 and 6.6).
const GOOD_CRC: u16 = 0x01;
const ACCEPT: u16 = 0x03;
const PS_RDY: u16 = 0x06;
const SOURCE_CAPABILITIES: u16 = 0x01;
const REQUEST: u16 = 0x02;
/// Specification Revision 3.x in the header.
const SPEC_REVISION_3: u16 = 0b10;

/// A negotiation of the PD source with the phone, from the source's start on.
#[derive(Clone, Debug)]
pub(crate) struct Negotiation {
    offer: Offer,
    started_us: u64,
    /// The operating current the phone asks for, in 10 mA.
    operating_10ma: u16,
    /// Plug VBUS was switched on at the attach.
    vbus_switched: bool,
    /// The attach is held: VBUS was due and refused, so nothing after it happens until it comes on.
    held: bool,
    /// How long it was held, which moves everything after the attach.
    held_us: u64,
    /// VBUS was cut after it came on: over until the sink detaches.
    failed: bool,
}

impl Negotiation {
    /// A negotiation that starts at `now_us`, with the records the source logs for it.
    pub(crate) fn start(offer: Offer, now_us: u64) -> (Self, Vec<Record>) {
        let operating_10ma = offer.max_10ma().min(SINK_MAX_10MA);
        debug_assert!(
            offer.accepts(1, operating_10ma),
            "the phone asks for no more than the offer"
        );
        let n = Negotiation {
            offer,
            started_us: now_us,
            operating_10ma,
            vbus_switched: false,
            held: false,
            held_us: 0,
            failed: false,
        };
        let records = n.records();
        (n, records)
    }

    fn attach_us(&self) -> u64 {
        self.started_us + ATTACH_US
    }

    fn vbus_on_us(&self) -> u64 {
        self.attach_us() + self.held_us + VBUS_ON_US
    }

    fn caps_us(&self) -> u64 {
        self.attach_us() + self.held_us + CAPS_US
    }

    fn request_us(&self) -> u64 {
        self.caps_us() + GOOD_CRC_US + REQUEST_US
    }

    fn contract_us(&self) -> u64 {
        self.request_us() + PS_RDY_US + GOOD_CRC_US
    }

    /// Plug VBUS is due on at `now_us` and not switched yet.
    fn vbus_due(&self, now_us: u64) -> bool {
        !self.vbus_switched && now_us >= self.vbus_on_us()
    }

    /// Where the source stands at `now_us`.
    pub(crate) fn phase(&self, now_us: u64) -> Phase {
        if self.failed {
            Phase::Failed { cc2: false }
        } else if now_us < self.attach_us() {
            Phase::Unattached
        } else if self.held || now_us < self.contract_us() {
            Phase::Attached { cc2: false }
        } else {
            Phase::Contract {
                cc2: false,
                object_position: 1,
                operating_10ma: self.operating_10ma,
                max_10ma: SINK_MAX_10MA,
            }
        }
    }

    /// The most the phone draws at `now_us`, A: the Type-C current of the source's Rp before the contract, a share
    /// of the contract's operating current after it.
    pub(crate) fn current_max_a(&self, now_us: u64) -> f64 {
        if now_us < self.contract_us() {
            match self.offer.rp() {
                Rp::DefaultUsb => 0.5,
                Rp::A1_5 => 1.5,
                Rp::A3_0 => 3.0,
            }
        } else {
            f64::from(self.operating_10ma) / 100.0 * CONTRACT_SHARE
        }
    }

    /// Every record of the negotiation, in time order.
    fn records(&self) -> Vec<Record> {
        let attach = self.attach_us();
        let caps = self.caps_us();
        let request = self.request_us();
        let tx = |time_us, bytes: &[u8]| {
            Record::message(
                time_us,
                Port::Plug,
                Kind::Tx {
                    sop: Sop::Sop,
                    outcome: TxOutcome::Sent,
                },
                bytes,
            )
        };
        let rx = |time_us, bytes: &[u8]| {
            Record::message(time_us, Port::Plug, Kind::Rx { sop: Sop::Sop }, bytes)
        };
        let mut caps_bytes = header(SOURCE_CAPABILITIES, true, 0, 1)
            .to_le_bytes()
            .to_vec();
        caps_bytes.extend(fixed_5v_pdo(self.offer.max_10ma()).to_le_bytes());
        let mut request_bytes = header(REQUEST, false, 0, 1).to_le_bytes().to_vec();
        request_bytes.extend(self.request_object().to_le_bytes());
        vec![
            Record::event(attach, Port::Plug, Kind::Attached { cc2: false }),
            Record::event(self.vbus_on_us(), Port::Plug, Kind::Vbus { on: true }),
            tx(caps, &caps_bytes),
            rx(
                caps + GOOD_CRC_US,
                &header(GOOD_CRC, false, 0, 0).to_le_bytes(),
            ),
            rx(request, &request_bytes),
            tx(
                request + GOOD_CRC_US,
                &header(GOOD_CRC, true, 0, 0).to_le_bytes(),
            ),
            tx(
                request + ACCEPT_US,
                &header(ACCEPT, true, 1, 0).to_le_bytes(),
            ),
            rx(
                request + ACCEPT_US + GOOD_CRC_US,
                &header(GOOD_CRC, false, 1, 0).to_le_bytes(),
            ),
            tx(
                request + PS_RDY_US,
                &header(PS_RDY, true, 2, 0).to_le_bytes(),
            ),
            rx(
                request + PS_RDY_US + GOOD_CRC_US,
                &header(GOOD_CRC, false, 2, 0).to_le_bytes(),
            ),
        ]
    }

    /// The phone's Request Data Object for the one fixed PDO (PD 3.2 Tab. 6.23): USB communications capable, no USB
    /// suspend, Capability Mismatch when the offer is under what it wants.
    fn request_object(&self) -> u32 {
        let mismatch = u32::from(self.operating_10ma < SINK_MAX_10MA);
        (1 << 28)
            | (mismatch << 26)
            | (1 << 25)
            | (1 << 24)
            | (u32::from(self.operating_10ma) << 10)
            | u32::from(SINK_MAX_10MA)
    }
}

/// The PD source of the mock's plug (API-30) in a scene: the phone's negotiation and the records not taken yet.
#[derive(Clone, Debug, Default)]
pub(crate) struct PdPlug {
    /// The phone scene's negotiation, `None` while the source is off or nothing on the plug speaks PD.
    negotiation: Option<Negotiation>,
    /// Records the source logged and the server has not taken yet, in time order.
    log: VecDeque<Record>,
}

impl MockState {
    /// `plug.pd.source`, as the firmware's `pd::set` and its task take it: VBUS off whatever drove it, then a
    /// new attach, after tSrcRecover when an offer replaces a running one.
    pub(crate) fn pd_set(&mut self, value: PdSource) -> Result<(), PdSourceError> {
        let offer = Offer::from_setting(&value).map_err(PdSourceError::from)?;
        if offer.is_some() && self.plug_is_sink() {
            return Err(PdSourceError::InUse {
                by: portwright_api::Holder::Ucpd2,
            });
        }
        if offer.is_some() {
            safety::check_plug(self.check_reverse().is_err()).map_err(PdSourceError::from)?;
        }
        let was_running = !matches!(self.pd_source, PdSource::Off);
        if offer.is_some() && !was_running {
            self.claims_now()
                .claim(portwright_api::Holder::PdSource)
                .map_err(|by| PdSourceError::InUse { by })?;
        }
        let vbus_was_on = self.plug_vbus == VbusState::On;
        self.plug_vbus_mode = VbusMode::ForceOff;
        self.put_away = None;
        self.plug_vbus = VbusState::Off;
        self.pd_source = offer.map_or(PdSource::Off, |o| o.setting());
        if let Some(scene) = &mut self.scene {
            let now_us = scene.now_us;
            let pd = &mut scene.pd;
            // what the old offer would have logged later never happens
            pd.log.retain(|r| r.time_us <= now_us);
            if vbus_was_on {
                pd.log
                    .push_back(Record::event(now_us, Port::Plug, Kind::Vbus { on: false }));
            }
            pd.negotiation = None;
            if let (Some(offer), Scene::Phone) = (offer, scene.scene) {
                let start_us = now_us
                    + if was_running {
                        SRC_RECOVER_MS * 1_000
                    } else {
                        0
                    };
                let (negotiation, records) = Negotiation::start(offer, start_us);
                pd.negotiation = Some(negotiation);
                pd.log.extend(records);
            }
        }
        self.scene_refresh();
        Ok(())
    }

    /// Where the source stands now.
    pub(crate) fn pd_phase(&self) -> Phase {
        if matches!(self.pd_source, PdSource::Off) {
            return Phase::Off;
        }
        self.scene
            .as_ref()
            .and_then(|s| s.pd.negotiation.as_ref().map(|n| n.phase(s.now_us)))
            .unwrap_or(Phase::Unattached)
    }

    /// The source drives plug VBUS: `plug.vbus_mode` and `vbus_cycle` are refused meanwhile.
    pub(crate) fn pd_holds_vbus(&self) -> bool {
        !matches!(self.pd_source, PdSource::Off)
    }

    /// The scene time of the next record not taken, `None` when there is none.
    pub(crate) fn pd_next_us(&self) -> Option<u64> {
        self.scene
            .as_ref()
            .and_then(|s| s.pd.log.front().map(|r| r.time_us))
    }

    /// The records due by the scene clock, taken from the log.
    fn pd_take_due(&mut self) -> Vec<Record> {
        let Some(scene) = &mut self.scene else {
            return Vec::new();
        };
        let now_us = scene.now_us;
        let n = scene
            .pd
            .log
            .iter()
            .take_while(|r| r.time_us <= now_us)
            .count();
        scene.pd.log.drain(..n).collect()
    }

    /// Plug VBUS as the firmware's PD task drives it: on in the offer's guarded mode at the attach, which is held while
    /// the receptacle's VBUS is over vSafe5V's maximum or a device feeds the plug above it. A VBUS cut later ends the
    /// negotiation.
    pub(crate) fn pd_switch_vbus(&mut self, scene: &mut SceneState) {
        let now_us = scene.now_us;
        let pd = &mut scene.pd;
        let Some(n) = &mut pd.negotiation else {
            return;
        };
        if n.vbus_switched && !n.failed && self.plug_vbus != VbusState::On {
            n.failed = true;
            // what the source would have logged later never happens
            pd.log.retain(|r| r.time_us <= now_us);
            pd.log
                .push_back(Record::event(now_us, Port::Plug, Kind::Vbus { on: false }));
        }
        if !n.vbus_due(now_us) {
            return;
        }
        let mode = n.offer.vbus_mode();
        match self.apply_plug(&mode) {
            Ok(state) => {
                n.vbus_switched = true;
                self.plug_vbus_mode = mode;
                self.plug_vbus = state;
                if n.held {
                    n.held = false;
                    n.held_us = now_us - n.vbus_on_us();
                    // the attach was logged when it happened
                    pd.log.extend(n.records().into_iter().skip(1));
                }
            }
            Err(_) if !n.held => {
                n.held = true;
                let due_us = n.vbus_on_us();
                pd.log.retain(|r| r.time_us < due_us);
            }
            Err(_) => {}
        }
    }

    /// The most the device under test draws while the PD source runs, A; `None` without a negotiation.
    pub(crate) fn pd_current_max_a(scene: &SceneState) -> Option<f64> {
        scene
            .pd
            .negotiation
            .as_ref()
            .map(|n| n.current_max_a(scene.now_us))
    }
}

impl MockServer {
    /// Sends the PD records due by the scene clock on the root `pd_log`; records due while no host holds the
    /// stream are lost, as in the firmware's `pd_pump`.
    pub(crate) async fn send_due_pd(&mut self, out: &mut impl EventOut) {
        let scene_now_us = self.state.scene.as_ref().map_or(0, |s| s.now_us);
        for mut record in self.state.pd_take_due() {
            // the device's clock, not the scene's: the host reads it with `clock.now` to put a record on its own
            let age_us = scene_now_us.saturating_sub(record.time_us);
            record.time_us = self.clock_us.saturating_sub(age_us);
            let item = record.to_api();
            let t: Second = item.time;
            _ = super::server::api_impl::stream_data_ser()
                .pd_log_send(&mut self.pd_log, &item, 1, Some(t), out)
                .await;
        }
    }

    /// `pd_log` opens: what was due before is gone, the host sees what comes from now on.
    pub(crate) fn pd_open(&mut self) {
        drop(self.state.pd_take_due());
    }
}

/// A message header (PD 3.2 Tab. 6.1) on SOP: the source is DFP, the phone UFP.
fn header(message_type: u16, from_source: bool, message_id: u16, data_objects: u16) -> u16 {
    let source = u16::from(from_source);
    message_type
        | (source << 5)
        | (SPEC_REVISION_3 << 6)
        | (source << 8)
        | ((message_id & 0b111) << 9)
        | ((data_objects & 0b111) << 12)
}

/// The vSafe5V fixed supply PDO, as usbpd's `FixedSupply::v_safe_5v` makes it: 5 V in 50 mV, the current in 10 mA,
/// no flags.
fn fixed_5v_pdo(max_10ma: u16) -> u32 {
    (100 << 10) | u32::from(max_10ma & 0x3FF)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pd::{Decoder, Direction, Packet};
    use ww_si::Ampere;

    fn offer(amps: f64) -> Offer {
        Offer::from_setting(&PdSource::Source {
            max_current: Ampere::milli((amps * 1000.0) as i32),
            sender_response: None,
        })
        .unwrap()
        .unwrap()
    }

    #[test]
    fn records_decode_as_a_negotiation() {
        let (_, records) = Negotiation::start(offer(3.0), 0);
        let mut decoder = Decoder::new();
        let names: Vec<String> = records
            .iter()
            .filter_map(|r| {
                let direction = match r.kind {
                    Kind::Rx { .. } => Direction::Rx,
                    Kind::Tx { .. } => Direction::Tx,
                    _ => return None,
                };
                let message = decoder.decode(&Packet {
                    direction,
                    sop: crate::pd::Sop::Sop,
                    delivered: true,
                    bytes: r.data(),
                });
                assert_eq!(message.undecoded, None, "{message:?}");
                assert_eq!(message.notes, Vec::<String>::new(), "{message:?}");
                Some(message.name())
            })
            .collect();
        assert_eq!(
            names,
            [
                "Source_Capabilities",
                "GoodCRC",
                "Request",
                "GoodCRC",
                "Accept",
                "GoodCRC",
                "PS_RDY",
                "GoodCRC",
            ]
        );
    }

    #[test]
    fn phone_asks_for_the_offer_up_to_3_a() {
        let (n, _) = Negotiation::start(offer(0.5), 0);
        let rdo = n.request_object();
        assert_eq!((rdo >> 10) & 0x3FF, 50, "operating current");
        assert_eq!(rdo & 0x3FF, 300, "maximum current");
        assert_eq!((rdo >> 26) & 1, 1, "Capability Mismatch under 3 A");
        let (n, _) = Negotiation::start(offer(3.0), 0);
        assert_eq!((n.request_object() >> 26) & 1, 0, "no mismatch at 3 A");
    }

    fn source(amps: f64) -> PdSource {
        crate::pd::source(amps, None)
    }

    #[test]
    fn phone_negotiates_and_charges_within_the_contract() {
        let mut state = Scene::Phone.state();
        state.pd_set(source(0.5)).unwrap();
        assert_eq!(state.plug_vbus, VbusState::Off, "VBUS off for the attach");
        assert_eq!(state.pd_phase(), Phase::Unattached);
        assert!(state.pd_holds_vbus());
        state.scene_advance(400_000);
        assert!(matches!(
            state.pd_phase(),
            Phase::Contract {
                operating_10ma: 50,
                ..
            }
        ));
        assert_eq!(state.plug_vbus, VbusState::On);
        assert_eq!(
            state.plug_vbus_mode,
            Offer::from_setting(&source(0.5))
                .unwrap()
                .unwrap()
                .vbus_mode()
        );
        state.scene_advance(5_000_000);
        let current = state.reading.current.to_f64();
        assert!((0.40..=0.45).contains(&current), "{current}");
        assert_eq!(state.plug_vbus, VbusState::On, "the guard never trips");
        let log: Vec<Kind> = state.pd_take_due().iter().map(|r| r.kind).collect();
        assert_eq!(log.first(), Some(&Kind::Vbus { on: false }), "{log:?}");
        assert_eq!(log.len(), 11, "{log:?}");
        assert_eq!(state.pd_next_us(), None);
    }

    #[test]
    fn a_new_offer_waits_for_the_recovery_and_off_stops() {
        let mut state = Scene::Phone.state();
        state.pd_set(source(0.5)).unwrap();
        state.scene_advance(400_000);
        drop(state.pd_take_due());
        state.pd_set(source(3.0)).unwrap();
        state.scene_advance(1_100_000);
        assert_eq!(state.pd_phase(), Phase::Unattached, "tSrcRecover first");
        state.scene_advance(300_000);
        assert!(matches!(
            state.pd_phase(),
            Phase::Contract {
                operating_10ma: 300,
                ..
            }
        ));
        state.pd_set(PdSource::Off).unwrap();
        assert_eq!(state.pd_phase(), Phase::Off);
        assert_eq!(state.plug_vbus_mode, VbusMode::ForceOff);
        assert!(!state.pd_holds_vbus());
    }

    #[test]
    fn a_receptacle_over_vsafe5v_keeps_vbus_off() {
        let mut state = Scene::Phone.state();
        state.scene.as_mut().unwrap().source_v = 9.0;
        state.scene_refresh();
        state.pd_set(source(0.5)).unwrap();
        state.scene_advance(400_000);
        assert_eq!(state.plug_vbus, VbusState::Off);
        assert_eq!(state.plug_vbus_mode, VbusMode::ForceOff);
        let held = Phase::Attached { cc2: false };
        assert_eq!(state.pd_phase(), held, "no contract without VBUS");
        let log: Vec<Kind> = state.pd_take_due().iter().map(|r| r.kind).collect();
        assert_eq!(log.last(), Some(&Kind::Attached { cc2: false }), "{log:?}");
        assert_eq!(state.pd_next_us(), None, "nothing to come");
        // the receptacle comes back to 5 V: the attach goes on from there
        state.scene.as_mut().unwrap().source_v = 5.0;
        state.scene_refresh();
        state.scene_advance(10_000);
        assert_eq!(state.plug_vbus, VbusState::On);
        assert_eq!(state.pd_phase(), held, "the capabilities take their time");
        state.scene_advance(400_000);
        assert!(
            matches!(state.pd_phase(), Phase::Contract { .. }),
            "{:?}",
            state.pd_phase()
        );
        let log: Vec<Kind> = state.pd_take_due().iter().map(|r| r.kind).collect();
        assert_eq!(log.first(), Some(&Kind::Vbus { on: true }), "{log:?}");
        assert_eq!(log.len(), 9, "{log:?}");
    }

    #[test]
    fn a_feeding_device_gets_no_offer_and_no_vbus() {
        let mut state = Scene::Phone.state();
        state.set_plug_supply(9_000);
        assert!(matches!(
            state.pd_set(source(0.5)),
            Err(PdSourceError::ReversePower)
        ));
        assert_eq!(state.pd_phase(), Phase::Off);
        // it starts to feed between the offer and the attach
        state.set_plug_supply(0);
        state.pd_set(source(0.5)).unwrap();
        state.set_plug_supply(9_000);
        state.scene_advance(400_000);
        assert_eq!(state.plug_vbus, VbusState::Off);
        assert_eq!(state.plug_vbus_mode, VbusMode::ForceOff);
        assert_eq!(state.pd_phase(), Phase::Attached { cc2: false }, "held");
    }

    /// The device feeds back during the contract until U601 opens: no contract without VBUS, not even once the
    /// device stops.
    #[test]
    fn a_cut_ends_the_contract() {
        let mut state = Scene::Phone.state();
        state.pd_set(source(0.5)).unwrap();
        state.scene_advance(400_000);
        assert!(
            matches!(state.pd_phase(), Phase::Contract { .. }),
            "{:?}",
            state.pd_phase()
        );
        drop(state.pd_take_due());
        state.set_plug_supply(9_000);
        state.scene_advance(100_000);
        assert_eq!(state.plug_vbus, VbusState::Fault, "U601's limit");
        assert_eq!(state.pd_phase(), Phase::Failed { cc2: false });
        let log: Vec<Kind> = state.pd_take_due().iter().map(|r| r.kind).collect();
        assert_eq!(log, [Kind::Vbus { on: false }]);
        state.set_plug_supply(0);
        state.scene_advance(1_000_000);
        assert_eq!(state.plug_vbus, VbusState::Fault, "latched");
        assert_eq!(state.pd_phase(), Phase::Failed { cc2: false });
    }

    #[test]
    fn an_offer_out_of_range_is_refused() {
        let mut state = Scene::Phone.state();
        assert!(state.pd_set(source(5.0)).is_err());
        assert_eq!(state.pd_phase(), Phase::Off);
    }

    #[test]
    fn phases_follow_the_clock() {
        let (n, _) = Negotiation::start(offer(3.0), 1_000_000);
        assert_eq!(n.phase(1_100_000), Phase::Unattached);
        assert_eq!(n.phase(1_160_000), Phase::Attached { cc2: false });
        assert!(matches!(
            n.phase(1_300_000),
            Phase::Contract {
                operating_10ma: 300,
                max_10ma: 300,
                ..
            }
        ));
        assert_eq!(n.current_max_a(1_160_000), 3.0, "Rp for 3 A");
        assert!((n.current_max_a(1_300_000) - 2.7).abs() < 1e-9);
    }
}
