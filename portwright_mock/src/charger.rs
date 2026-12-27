//! A charger on the mock's plug and the board as its PD sink (`plug.pd.caps`, API-24). The board's side is the
//! firmware's own: `portwright_board::pd::sink` and `pd::session`. The charger's side is a small model of one, on the
//! scene clock: VBUS some time after it sees Rd, its capabilities after that, and an answer to each request.

use std::collections::VecDeque;

use portwright_api::{PdCapsError, RpCurrent, SwdSession, VbusState};
use portwright_board::pd::session::{self, LEAVE_US, RUN_US, Report, RpWatch, Session};
use portwright_board::pd::sink::{Action, End, Event, Message, Phase, Request, Sink};
use portwright_board::pd::{Kind, Port, Record, Sop, TxOutcome};
use portwright_board::pins::Holder;
use portwright_board::plug_sink::Role;
use ww_si::Second;

use super::MockState;
use super::pd_sink::{ACCEPT, GOOD_CRC, GOOD_CRC_US, PS_RDY, REQUEST, SOURCE_CAPABILITIES, header};

/// How often the exchange looks at VBUS and the CC line, as in the firmware (`fw/portwright/src/pd/caps.rs`).
const LOOK_US: u64 = 10_000;
/// From Rd to the charger's VBUS: tCCDebounce and a slow switch.
const VBUS_ON_US: u64 = 150_000;
/// From VBUS to Source_Capabilities.
const CAPS_US: u64 = 200_000;
/// From a Request to Accept, and to PS_RDY.
const ACCEPT_US: u64 = 1_300;
const PS_RDY_US: u64 = 30_000;
/// From Rd off to VBUS below 0.8 V, with the board's debounce after it.
const VBUS_OFF_US: u64 = 100_000;

/// A charger, with what it announces and offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Charger {
    /// The current its Rp announces.
    pub rp: RpCurrent,
    /// Its VBUS once it sees a sink, mV.
    pub vbus_mv: i32,
    /// Its Power Data Objects, at most 7; empty for a charger without PD.
    pub objects: Vec<u32>,
    /// It keeps its VBUS on after the sink is gone, as a supply that is no USB-C charger does.
    pub keeps_vbus: bool,
}

impl Charger {
    /// A 65 W charger with PD 3.x: four fixed voltages, PPS and AVS.
    pub fn wall_65w() -> Self {
        Charger {
            rp: RpCurrent::A3_0,
            vbus_mv: 5_120,
            objects: vec![
                // unconstrained power
                (1 << 27) | fixed(5_000, 3_000),
                fixed(9_000, 3_000),
                fixed(15_000, 3_000),
                fixed(20_000, 3_250),
                // PPS, 3.3 V to 21 V at 3 A, limited to the charger's power
                (0b1100 << 28) | (1 << 27) | (210 << 17) | (33 << 8) | 60,
                // AVS, 3 A up to 15 V and 3.25 A up to 20 V
                (0b1110 << 28) | (300 << 10) | 325,
            ],
            keeps_vbus: false,
        }
    }

    /// A charger with a USB-C port and no PD, 5 V at 1.5 A.
    pub fn without_pd() -> Self {
        Charger {
            rp: RpCurrent::A1_5,
            vbus_mv: 5_080,
            objects: Vec::new(),
            keeps_vbus: false,
        }
    }
}

/// A fixed supply's Power Data Object without flags.
fn fixed(mv: u32, ma: u32) -> u32 {
    ((mv / 50) << 10) | (ma / 10)
}

/// TYPEC_VSTATE of a sink on a charger with this Rp.
pub(crate) fn rp_vstate(rp: RpCurrent) -> u8 {
    match rp {
        RpCurrent::DefaultUsb => 1,
        RpCurrent::A1_5 => 2,
        RpCurrent::A3_0 => 3,
        _ => 0,
    }
}

/// The charger's side of one exchange.
struct ChargerPort<'a> {
    charger: Option<&'a Charger>,
    started_us: u64,
    /// Messages on their way to the board, in time order.
    to_board: VecDeque<(u64, Vec<u8>)>,
    message_id: u16,
}

impl ChargerPort<'_> {
    fn vbus_mv(&self, now_us: u64) -> i32 {
        match self.charger {
            Some(charger) if now_us >= self.started_us + VBUS_ON_US => charger.vbus_mv,
            _ => 0,
        }
    }

    fn vstate(&self) -> u8 {
        self.charger.map_or(0, |charger| rp_vstate(charger.rp))
    }

    fn send(&mut self, at_us: u64, message_type: u16, objects: &[u32]) {
        let mut bytes = header(message_type, true, self.message_id, objects.len() as u16)
            .to_le_bytes()
            .to_vec();
        bytes.extend(objects.iter().flat_map(|object| object.to_le_bytes()));
        self.message_id += 1;
        self.to_board.push_back((at_us, bytes));
    }

    fn send_capabilities(&mut self, at_us: u64) {
        if let Some(charger) = self.charger
            && !charger.objects.is_empty()
        {
            self.send(at_us, SOURCE_CAPABILITIES, &charger.objects);
        }
    }

    /// Takes a message of the board.
    fn received(&mut self, now_us: u64, message: &Message) {
        let [low, high, objects @ ..] = message.as_bytes() else {
            return;
        };
        let received = u16::from_le_bytes([*low, *high]);
        let message_type = received & 0x1F;
        if message_type == GOOD_CRC && objects.is_empty() {
            return;
        }
        let good_crc = header(GOOD_CRC, true, received >> 9, 0);
        self.to_board
            .push_back((now_us + GOOD_CRC_US, good_crc.to_le_bytes().to_vec()));
        if message_type == REQUEST && !objects.is_empty() {
            self.send(now_us + ACCEPT_US, ACCEPT, &[]);
            self.send(now_us + PS_RDY_US, PS_RDY, &[]);
        }
    }
}

impl MockState {
    /// The charger leaves the plug, and its VBUS with it.
    pub fn unplug_charger(&mut self) {
        self.charger = None;
        self.set_plug_supply(0);
    }

    /// The PD sink has the plug: its switch stays open.
    pub(crate) fn pd_sink_holds(&self) -> bool {
        self.pd_sink.holds()
    }

    /// A reset while the PD sink has the plug: the hold stays until the charger's VBUS is gone.
    pub(crate) fn pd_sink_reset(&mut self) {
        if self.pd_sink_holds() {
            self.pd_sink = Session::after_reset(true, Role::Released);
            self.follow_supply();
        }
    }

    /// `plug.pd.caps`, as the firmware's `pd::caps` runs it. The scene clock is at its end afterwards.
    pub(crate) fn pd_caps(&mut self, wait: &Second) -> Result<Report, PdCapsError> {
        let wait_us = session::wait_us(wait)?;
        let mut session = self.pd_sink;
        session.start(session::Plug {
            switch_on: self.plug_vbus == VbusState::On,
            cycling: false,
            plug_mv: Some(self.vbus_plug_mv()),
            role: self.plug_sink.role(),
            swd: matches!(self.swd_session, SwdSession::Connected { .. }),
        })?;
        self.claim_cc().map_err(|by| PdCapsError::InUse { by })?;
        self.pd_sink = session;
        let started_us = self.scene.as_ref().map_or(0, |scene| scene.now_us);
        let mut exchange = Exchange::new(self.charger.as_ref(), started_us, wait_us);
        let end = exchange.run();
        let report = Report::new(&exchange.sink, exchange.rp.rp(), exchange.vbus_mv, end);
        let (ended_us, records) = (exchange.now_us, exchange.records);
        if let Some(scene) = &mut self.scene {
            scene.pd.log_records(records);
        }
        // the computer's supply never goes away in the mock, so the board does not come to live from the charger
        let _leave = self.pd_sink.rd_off();
        if let Some(charger) = self.charger.as_ref().filter(|charger| charger.keeps_vbus) {
            self.plug_supply_mv = charger.vbus_mv;
        }
        self.follow_supply();
        let leave_us = if self.pd_sink.holds() {
            LEAVE_US
        } else {
            VBUS_OFF_US
        };
        self.scene_advance(ended_us - started_us + leave_us);
        Ok(report)
    }

    /// Takes the plug's CC pins, or says who has them.
    fn claim_cc(&mut self) -> Result<(), portwright_api::Holder> {
        // `debug.ucpd_role` claims the same: a second claim of it would go through
        if self.claims.holds_any(Holder::Ucpd2) {
            return Err(portwright_api::Holder::Ucpd2);
        }
        // every function that takes the CC pins has a name in the API's enum
        let named = |by: Holder| by.named().unwrap_or(portwright_api::Holder::Ucpd2);
        self.claims_now().claim(Holder::Ucpd2).map_err(named)?;
        self.claims.claim(Holder::Ucpd2).map_err(named)
    }
}

/// One exchange, from Rd on to Rd off.
struct Exchange<'a> {
    port: ChargerPort<'a>,
    sink: Sink,
    rp: RpWatch,
    vbus_mv: i32,
    now_us: u64,
    records: Vec<Record>,
}

impl<'a> Exchange<'a> {
    fn new(charger: Option<&'a Charger>, now_us: u64, wait_us: u64) -> Self {
        let mut port = ChargerPort {
            charger,
            started_us: now_us,
            to_board: VecDeque::new(),
            message_id: 0,
        };
        port.send_capabilities(now_us + VBUS_ON_US + CAPS_US);
        Exchange {
            port,
            sink: Sink::new(Request::SMALLEST, now_us, wait_us, RUN_US),
            rp: RpWatch::default(),
            vbus_mv: 0,
            now_us,
            records: Vec::new(),
        }
    }

    /// Until the contract (`None`) or the end.
    fn run(&mut self) -> Option<End> {
        let sop = Sop::Sop;
        let outcome = TxOutcome::Sent;
        let mut action = self.sink.start();
        let end = loop {
            action = match action {
                Action::End(end) => break Some(end),
                Action::Listen { .. } if self.sink.phase() == Phase::Ready => break None,
                Action::Listen { until_us } => self.listen(until_us),
                Action::Send(message) => {
                    self.now_us += GOOD_CRC_US;
                    self.log(Kind::Tx { sop, outcome }, message.as_bytes());
                    self.port.received(self.now_us, &message);
                    self.sink.step(self.now_us, Event::Sent(outcome))
                }
                Action::HardReset => {
                    self.log(Kind::HardResetTx, &[]);
                    self.port.message_id = 0;
                    self.port.to_board.clear();
                    self.port.send_capabilities(self.now_us + CAPS_US);
                    self.sink.step(self.now_us, Event::Sent(outcome))
                }
            };
        };
        if self.sink.phase() != Phase::Attach {
            self.log(Kind::Detached, &[]);
        }
        end
    }

    /// To the next message, look or end of a wait, whichever is first.
    fn listen(&mut self, until_us: u64) -> Action {
        let look_us = until_us.min(self.now_us + LOOK_US);
        if let Some((at_us, bytes)) = self.port.to_board.pop_front_if(|(at, _)| *at <= look_us) {
            self.now_us = self.now_us.max(at_us);
            self.log(Kind::Rx { sop: Sop::Sop }, &bytes);
            return self.sink.step(self.now_us, Event::Received(&bytes));
        }
        self.now_us = self.now_us.max(look_us);
        if self.sink.offers().is_empty() {
            self.rp.look(self.port.vstate());
        }
        let mv = self.port.vbus_mv(self.now_us);
        self.vbus_mv = self.vbus_mv.max(mv);
        let waited = self.sink.phase() == Phase::Attach;
        let next = self.sink.step(self.now_us, Event::Vbus { mv });
        if waited && self.sink.phase() != Phase::Attach {
            self.log(Kind::Attached { cc2: false }, &[]);
        }
        if !matches!(next, Action::Listen { .. }) {
            return next;
        }
        self.sink.step(self.now_us, Event::Timer)
    }

    fn log(&mut self, kind: Kind, bytes: &[u8]) {
        self.records
            .push(Record::message(self.now_us, Port::Plug, kind, bytes));
    }
}
