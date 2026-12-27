//! The PD source on the plug CC (`plug.pd`, API-30): usbpd's source policy engine on UCPD2 through [`phy`], the
//! UCPD driver of both ports, plug VBUS through `src/power.rs`, every message into the log ring the server sends as the root `pd_log`
//! (FW-58). What needs no hardware (the offer, the answer to a Request, the ring, the phases) is `portwright_board::pd`.
//!
//! The server sets the source ([`set`]): it claims the plug CC pins (`Holder::PdSource`, so an SWD session's CC drive
//! and `debug.ucpd_role` stay off them) and hands the offer to [`pd_task`]; `Off` goes the same way and the task gives
//! the pins back once UCPD2 is off. Per attach the task:
//!
//! 1. presents the offer's Rp on the plug's A5 and waits for it to read Rd (`Low` in source mode, RM0444 table 237;
//!    embassy's UCPD test waits for the same) for tCCDebounce. A5 only: B5 is the plug's VCONN contact (hw_b153a.md
//!    §5), so the other line's PHY stays off and no VCONN is given. A5 is UCPD2's CC2 (PD2);
//!    PD0, its CC1, is LED_RED (src/board.rs). The flip is the DUT's to see,
//!    in its receptacle;
//! 2. runs the policy engine, which starts by waiting for VBUS (`Driver::wait_for_vbus`): while the receptacle cannot
//!    carry the offer or the device feeds the plug, the attach is held, VBUS stays off and no capabilities go out. Then
//!    plug VBUS comes on in the guarded mode of the offer (`Offer::vbus_mode`). The engine runs until the sink
//!    detaches (the attached line leaves Rd for tPDDebounce) or the setting changes. When the guard cuts VBUS the
//!    engine stops and the phase is `Failed` until the sink detaches;
//! 3. turns VBUS off and holds it off for tSrcRecover before the next attach, as plug VBUS is not read to see
//!    vSafe0V (hw_b153a.md §3, FW-35).
//!
//! A hard reset (either way) turns VBUS off for tSrcRecover and on again (`DevicePolicyManager::hard_reset`). A
//! policy engine that gives up (no answer after nHardResetCount) leaves VBUS off until the next attach.
//!
//! The driver hands SOP messages to the policy engine. Portwright is no cable plug, so SOP' and SOP'' messages are
//! only logged, unanswered (no GoodCRC), and a received Cable Reset is only logged.
//!
//! Every offer is checked against the receptacle (`portwright_board::pd::safety`): at [`set`], and again before each
//! switch-on of plug VBUS.
//!
//! The task runs on an interrupt executor of its own, above the thread-mode tasks and below every interrupt ([start]):
//! the driver arms the RX DMA only in `receive`, so the GoodCRC of a message we sent is lost when `receive` comes
//! too late after the end of the TX. The FUSB302B's GoodCRC starts about 100 us after our EOP, and its first bytes
//! are in RXDR about 300 us later; on the thread-mode executor a turn of the server task (`pd_pump`) took longer than
//! that about once in 30 messages (FW-62). Its statics are all behind critical sections, as for any interrupt.
//!
//! The same task reads a charger on the plug as a sink ([`caps`], API-24), one of the two at a time.
//!
//! Not done: PD 3.0 collision avoidance (SinkTxOk / SinkTxNG by Rp, the source keeps one Rp), so a sink that starts
//! an AMS of its own may collide with one of ours; usbpd starts none after the contract.

use core::cell::{Cell, RefCell};

use cnt::cnt;
use defmt::{info, warn};
use embassy_executor::InterruptExecutor;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_stm32::interrupt;
use embassy_stm32::interrupt::{InterruptExt, Priority};
use embassy_stm32::pac::ucpd::vals::{Phyccsel, TypecVstateCc};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer, with_timeout};
use portable_atomic::{AtomicBool, AtomicU32, Ordering};
use portwright_api::{PdSource, VbusMode, VbusState};
use portwright_board::pd::safety::{Receptacle, Unsafe, check_plug};
use portwright_board::pd::{
    CC_DEBOUNCE_MS, Kind, Offer, OfferError, Phase, Port, Record, Ring, Route, SRC_RECOVER_MS,
    TxOutcome, route,
};
use portwright_board::pins::{Denied, Holder};
use usbpd::protocol_layer::message::data::request::PowerSource;
use usbpd::protocol_layer::message::data::source_capabilities::SourceCapabilities;
use usbpd::source::device_policy_manager::{
    CapabilityResponse, DevicePolicyManager, DrpDevicePolicyManager, SourceDpm,
};
use usbpd::source::policy_engine::Source;
use usbpd::timers::TimerType;
use usbpd::vdm::VdmDevicePolicyManager;
use usbpd_traits::{Driver, DriverRxError, DriverTxError, RxFrame, Sop};

use crate::{Irqs, PdResources, adc, pins, power};

pub mod caps;
pub mod phy;

use phy::{PdPhy, PdPort, Ucpd};

/// Records the ring holds until the server sends them: a contract is about 10, a hard-reset loop more.
const LOG_LEN: usize = 48;
/// tPDDebounce (10-20 ms): the attached line must stay off Rd this long for a detach.
const PD_DEBOUNCE_MS: u64 = 15;
/// VBUS on until the capabilities go out: U601's soft start (1 nF, a few ms) and the DUT's input capacitance,
/// well inside tVBUSON (275 ms). Plug VBUS is not read (FW-35).
const VBUS_SETTLE_MS: u64 = 50;
/// How often a held attach asks again whether VBUS may come on: a few ADC updates.
const VBUS_RETRY_MS: u64 = 50;
/// How often a running source looks whether the guard cut VBUS.
const VBUS_CUT_POLL_MS: u64 = 10;

/// Plug VBUS as this source last switched it, which is also what the log last told.
static VBUS_ON: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<CriticalSectionRawMutex, RefCell<Ring<Record, LOG_LEN>>> =
    Mutex::new(RefCell::new(Ring::new(Record::EMPTY)));
/// A new setting for the task, `None` for off.
static CONTROL: Signal<CriticalSectionRawMutex, Option<Offer>> = Signal::new();
/// The setting and where the source stands, for the server's reads.
static SHARED: Mutex<CriticalSectionRawMutex, Cell<(Option<Offer>, Phase)>> =
    Mutex::new(Cell::new((None, Phase::Off)));
/// SenderResponseTimer of the running offer, ms, for [PdTimer] (whose `after_millis` has no `self`).
static SENDER_RESPONSE_MS: AtomicU32 =
    AtomicU32::new(portwright_board::pd::SPEC_SENDER_RESPONSE_MS as u32);

/// Why [set] refused a setting.
pub enum SetError {
    Invalid(OfferError),
    InUse(Holder),
    /// The PD sink has the plug ([`caps`]).
    PdSink,
    /// The receptacle cannot carry the offer.
    Unsafe(Unsafe),
    /// No receptacle VBUS measurement yet.
    NoMeasurement,
    /// The board has no PD source in this firmware.
    Unsupported,
}

/// What the receptacle has for the plug, `None` before the first ADC readings.
fn receptacle() -> Option<Receptacle> {
    adc::latest().map(|r| Receptacle {
        vbus_mv: i32::from(r.input_voltage_mv),
        // the Rp on the receptacle is not read: the offer's own limit applies
        max_ma: None,
    })
}

/// `offer` may go on the plug now.
fn check(offer: &Offer) -> Result<(), SetError> {
    let receptacle = receptacle().ok_or(SetError::NoMeasurement)?;
    offer.check(receptacle).map_err(SetError::Unsafe)?;
    check_plug(adc::latest().is_some_and(|r| r.plug_above.is_some())).map_err(SetError::Unsafe)
}

/// Starts, changes or stops the source. Answers at once; the task follows.
pub fn set(source: &PdSource) -> Result<(), SetError> {
    let offer = Offer::from_setting(source).map_err(SetError::Invalid)?;
    if let Some(o) = &offer {
        // before the receptacle, which has nothing to offer then
        if power::plug_is_sink() {
            return Err(SetError::InUse(Holder::Ucpd2));
        }
        if power::pd_sink_holds() {
            return Err(SetError::PdSink);
        }
        check(o)?;
    }
    if offer.is_some() && !pins::holds(Holder::PdSource) {
        pins::claim(Holder::PdSource).map_err(|d| match d {
            Denied::InUse(by) => SetError::InUse(by),
            _ => SetError::Unsupported,
        })?;
    }
    control(offer);
    Ok(())
}

/// Stops the source, as [`set`] with `Off`. The task runs on an interrupt executor: for a caller in thread mode, VBUS is
/// off and the plug is free again when this returns.
pub fn stop() {
    control(None);
}

/// Hands the setting to the task.
fn control(offer: Option<Offer>) {
    SHARED.lock(|s| s.set((offer, s.get().1)));
    CONTROL.signal(offer);
    crate::ww::OBSERVE.mark_changed_plug_pd_source();
}

/// The setting, as `plug.pd.source` reads.
pub fn setting() -> PdSource {
    SHARED
        .lock(|s| s.get().0)
        .map_or(PdSource::Off, |o| o.setting())
}

/// Where the source stands.
pub fn phase() -> Phase {
    SHARED.lock(|s| s.get().1)
}

/// The source holds plug VBUS: `plug.vbus_mode` and `vbus_cycle` are refused meanwhile.
pub fn holds_vbus() -> bool {
    pins::holds(Holder::PdSource)
}

/// The oldest record not sent yet, with how many were dropped before it.
pub fn take_record() -> Option<(Record, u32)> {
    LOG.lock(|l| l.borrow_mut().pop())
}

fn set_phase(phase: Phase) {
    let changed = SHARED.lock(|s| {
        let (offer, old) = s.get();
        s.set((offer, phase));
        old != phase
    });
    if changed {
        info!("pd: {}", phase);
        crate::ww::OBSERVE.mark_changed_plug_pd_state();
    }
}

fn log(record: Record) {
    LOG.lock(|l| l.borrow_mut().push(record));
    // the server sends it in its next turn
    crate::ww::OBSERVE.wake();
}

fn now_us() -> u64 {
    Instant::now().as_micros()
}

fn log_event(port: Port, kind: Kind) {
    log(Record::event(now_us(), port, kind));
}

/// usbpd's SOP as the log's.
fn sop(sop: Sop) -> portwright_board::pd::Sop {
    use portwright_board::pd::Sop as S;
    match sop {
        Sop::Sop => S::Sop,
        Sop::SopPrime => S::SopPrime,
        Sop::SopDoublePrime => S::SopDoublePrime,
        Sop::SopPrimeDebug => S::SopPrimeDebug,
        Sop::SopDoublePrimeDebug => S::SopDoublePrimeDebug,
    }
}

/// Plug VBUS on in the offer's guarded mode. `false`: it stays off, as the receptacle sagged or was never there, its
/// VBUS is over vSafe5V's maximum, or the device feeds the plug.
fn vbus_on(offer: &Offer) -> bool {
    if check(offer).is_err() || power::set_plug_mode(offer.vbus_mode()).is_err() {
        return false;
    }
    vbus_changed(true);
    true
}

/// Plug VBUS off; also clears a trip.
fn vbus_off() {
    // the guard never refuses this one
    let _ = power::set_plug_mode(VbusMode::ForceOff);
    vbus_changed(false);
}

/// Tells the server, and the log when it is new to it.
fn vbus_changed(on: bool) {
    crate::ww::OBSERVE.mark_changed_plug_vbus_mode();
    crate::ww::OBSERVE.mark_changed_plug_vbus();
    if VBUS_ON.load(Ordering::Relaxed) != on {
        VBUS_ON.store(on, Ordering::Relaxed);
        log_event(Port::Plug, Kind::Vbus { on });
    }
}

/// The source switched plug VBUS on and something else switched it off since: the guard, or the board's supply moved
/// to the plug.
fn vbus_is_cut() -> bool {
    VBUS_ON.load(Ordering::Relaxed) && power::state(power::Which::Plug) != VbusState::On
}

/// Holds the policy engine for good once VBUS is cut, before a mode write of its own clears the trip: `run_attach` ends
/// it at its next look.
async fn stop_if_cut() {
    if vbus_is_cut() {
        core::future::pending::<()>().await;
    }
}

/// Until [`vbus_is_cut`].
async fn vbus_cut() {
    while !vbus_is_cut() {
        Timer::after_millis(VBUS_CUT_POLL_MS).await;
    }
}

static EXECUTOR: InterruptExecutor = InterruptExecutor::new();

/// TIM7's vector, otherwise unused, for [EXECUTOR].
#[interrupt]
unsafe fn TIM7_LPTIM2() {
    // Safety: the vector of this executor, which `start` started
    unsafe { EXECUTOR.on_interrupt() }
}

/// Starts [pd_task] on its own executor: P1, so USB, UCPD, DMA and the time driver (P0, embassy's default on this
/// firmware) still come first, and the thread-mode tasks can't hold it up.
pub fn start(r: PdResources) {
    interrupt::TIM7_LPTIM2.set_priority(Priority::P1);
    EXECUTOR
        .start(interrupt::TIM7_LPTIM2)
        .spawn(defmt::unwrap!(pd_task(r)));
}

/// UCPD2 and its DMA channels, taken by [pd_task].
#[embassy_executor::task]
async fn pd_task(r: PdResources) {
    let mut plug = PdPort::new(r.ucpd2, r.rx_dma, r.tx_dma, Irqs);
    let mut offer: Option<Offer> = None;
    loop {
        let Some(o) = offer else {
            set_phase(Phase::Off);
            pins::release(Holder::PdSource);
            match select(CONTROL.wait(), caps::wait()).await {
                Either::First(new) => offer = new,
                Either::Second(ask) => caps::run(&mut plug, ask).await,
            }
            continue;
        };
        SENDER_RESPONSE_MS.store(o.sender_response_ms as u32, Ordering::Relaxed);
        if o.sender_response_ms != portwright_board::pd::SPEC_SENDER_RESPONSE_MS {
            warn!(
                "pd: SenderResponseTimer {} ms, out of spec (test knob)",
                o.sender_response_ms
            );
        }
        // VBUS off whatever drove it before: an attach starts from vSafe0V
        VBUS_ON.store(
            power::state(power::Which::Plug) == VbusState::On,
            Ordering::Relaxed,
        );
        vbus_off();
        match select(run_attach(&mut plug, &o), CONTROL.wait()).await {
            Either::First(()) => {}
            Either::Second(new) => offer = new,
        }
        // after any attach or setting change: off, and off long enough for vSafe0V (UCPD2 already off, its CC
        // open: the sink sees a detach)
        vbus_off();
        if offer.is_some() {
            match select(Timer::after_millis(SRC_RECOVER_MS), CONTROL.wait()).await {
                Either::First(()) => {}
                Either::Second(new) => offer = new,
            }
        }
    }
}

/// One attach: Rp, wait for a sink, the policy engine with VBUS until the detach.
async fn run_attach(port: &mut PdPort<'_>, offer: &Offer) {
    let p = port.port();
    // the CC pins are claimed (`set`), so nothing else drives them
    pins::set_analog(portwright_board::pins::holder_pins(Holder::PdSource));
    let (ucpd, rx, tx) = port.on();
    // A5 only: B5 is the plug's VCONN contact (a sink's Rd on its other receptacle pin would otherwise read as a
    // debug accessory). A5 is UCPD2's CC2 (src/board.rs).
    ucpd.source(offer.rp(), true);
    set_phase(Phase::Unattached);
    wait_attached(&ucpd).await;
    // the plug's CC is always its CC1 (A5)
    let cc2 = false;
    log_event(p, Kind::Attached { cc2 });
    set_phase(Phase::Attached { cc2 });
    let pd_phy = ucpd.pd(rx, tx, Phyccsel::Cc2);
    let driver = UcpdDriver {
        phy: pd_phy,
        offer: *offer,
    };
    let dpm = Dpm {
        offer: *offer,
        cc2,
        request: None,
    };
    let mut source: Source<_, PdTimer, _, _> =
        Source::new_observed(driver, dpm, false, LogTap { port: p });
    match select3(source.run(), vbus_cut(), wait_detached(&ucpd)).await {
        Either3::First(Ok(_)) => {
            // a role swap: usbpd answers swaps with Reject here (the DPM's defaults), so this doesn't come
            cnt!(pd_unexpected_exit: u32, warn);
            set_phase(Phase::Failed { cc2 });
        }
        Either3::First(Err(_)) => {
            // no answer after the hard resets, or a protocol error: VBUS off until the sink detaches
            cnt!(pd_engine_failed: u32, warn);
            set_phase(Phase::Failed { cc2 });
            vbus_off();
            wait_detached(&ucpd).await;
        }
        Either3::Second(()) => {
            // the contract went with VBUS; the mode stays, so `plug.vbus` shows the trip until the sink detaches
            cnt!(pd_vbus_cut: u32, warn);
            vbus_changed(false);
            set_phase(Phase::Failed { cc2 });
            wait_detached(&ucpd).await;
        }
        Either3::Third(()) => {}
    }
    log_event(p, Kind::Detached);
}

/// A sink's Rd on the plug's A5: `Low` in source mode (RM0444 table 237).
fn rd(ucpd: &Ucpd<'_>) -> bool {
    let (_, cc2) = ucpd.vstate();
    cc2 == TypecVstateCc::Low
}

/// Rd on A5 for tCCDebounce.
async fn wait_attached(ucpd: &Ucpd<'_>) {
    loop {
        if !rd(ucpd) {
            ucpd.wait_for_vstate_change().await;
            continue;
        }
        // stable for tCCDebounce, or start over
        if with_timeout(
            Duration::from_millis(CC_DEBOUNCE_MS),
            ucpd.wait_for_vstate_change(),
        )
        .await
        .is_err()
        {
            return;
        }
    }
}

/// CC1 off Rd for tPDDebounce.
async fn wait_detached(ucpd: &Ucpd<'_>) {
    loop {
        if rd(ucpd) {
            ucpd.wait_for_vstate_change().await;
            continue;
        }
        if with_timeout(
            Duration::from_millis(PD_DEBOUNCE_MS),
            ucpd.wait_for_vstate_change(),
        )
        .await
        .is_err()
            && !rd(ucpd)
        {
            return;
        }
    }
}

/// usbpd's timers on embassy-time, the 30 ms ones with the offer's knob (`Offer::timer_ms`).
struct PdTimer;

impl usbpd::timers::Timer for PdTimer {
    async fn after_millis(milliseconds: u64) {
        Timer::after_millis(milliseconds).await
    }

    fn timeout_ms(timer_type: TimerType) -> u64 {
        match timer_type {
            TimerType::SenderResponse => u64::from(SENDER_RESPONSE_MS.load(Ordering::Relaxed)),
            other => other.default_ms(),
        }
    }
}

/// [`PdPhy`] for usbpd: SOP messages to the policy engine, the others into the log only; [LogTap] logs what
/// passes through to the engine.
struct UcpdDriver<'d> {
    phy: PdPhy<'d>,
    offer: Offer,
}

impl Driver for UcpdDriver<'_> {
    async fn wait_for_vbus(&mut self) {
        // PE_SRC_Transition_to_default -> PE_SRC_Startup only at vSafe5V (USB PD 3.2 8.3.3.2.9): plug VBUS
        // is not read (FW-35), so every switch-on gets the settle time. VBUS is off at the attach and after a hard
        // reset (`Dpm::hard_reset`); without the settle the capabilities went out 3 ms after the switch-on, before
        // U601's soft start was through (FW-60).
        stop_if_cut().await;
        if VBUS_ON.load(Ordering::Relaxed) {
            return;
        }
        if !vbus_on(&self.offer) {
            // held: the check runs again until it passes, the sink detaches or the setting changes
            cnt!(pd_vbus_refused: u32, warn);
            loop {
                Timer::after_millis(VBUS_RETRY_MS).await;
                if vbus_on(&self.offer) {
                    break;
                }
            }
        }
        Timer::after_millis(VBUS_SETTLE_MS).await;
    }

    async fn receive(&mut self, buffer: &mut [u8]) -> Result<RxFrame, DriverRxError> {
        loop {
            let (s, len) = match self.phy.receive(buffer).await {
                Ok(frame) => frame,
                Err(phy::RxError::Crc) => {
                    cnt!(pd_rx_crc: u32);
                    return Err(DriverRxError::Discarded);
                }
                Err(phy::RxError::Overrun) => {
                    cnt!(pd_rx_overrun: u32);
                    return Err(DriverRxError::Discarded);
                }
                Err(phy::RxError::OrderedSet) => {
                    cnt!(pd_rx_ordered_set: u32);
                    return Err(DriverRxError::Discarded);
                }
                Err(phy::RxError::HardReset) => return Err(DriverRxError::HardReset),
                Err(phy::RxError::CableReset) => return Err(DriverRxError::CableReset),
            };
            match route(s) {
                Route::Engine => {
                    return Ok(RxFrame { sop: Sop::Sop, len });
                }
                Route::Cable => {
                    // to a cable plug, which Portwright is not: logged, no GoodCRC
                    cnt!(pd_rx_cable: u32);
                    if let Some(frame) = buffer.get(..len) {
                        log(Record::message(
                            now_us(),
                            self.phy.port(),
                            Kind::Rx { sop: s },
                            frame,
                        ));
                    }
                }
            }
        }
    }

    async fn transmit(&mut self, s: Sop, data: &[u8]) -> Result<(), DriverTxError> {
        self.phy.transmit(sop(s), data).await.map_err(tx_error)
    }

    async fn transmit_hard_reset(&mut self) -> Result<(), DriverTxError> {
        self.phy.transmit_hard_reset().await.map_err(tx_error)
    }
}

fn tx_error(e: phy::TxError) -> DriverTxError {
    match e {
        phy::TxError::Discarded => DriverTxError::Discarded,
        phy::TxError::HardReset => DriverTxError::HardReset,
    }
}

/// usbpd's observer: every message, discarded receive and hard reset into the log. It runs inline, before the
/// GoodCRC, so it only writes the log ring.
/// The port whose messages it logs.
struct LogTap {
    port: Port,
}

impl usbpd::observe::Observer for LogTap {
    fn observe(&mut self, observation: usbpd::observe::Observation<'_>) {
        use usbpd::observe::Observation as O;
        match observation {
            O::Received { sop: s, frame } => log(Record::message(
                now_us(),
                self.port,
                Kind::Rx { sop: sop(s) },
                frame,
            )),
            O::Transmitted {
                sop: s,
                frame,
                result,
            } => {
                let outcome = match result {
                    Ok(()) => TxOutcome::Sent,
                    Err(DriverTxError::HardReset) => TxOutcome::HardReset,
                    Err(DriverTxError::Discarded | DriverTxError::Detached) => TxOutcome::Discarded,
                };
                log(Record::message(
                    now_us(),
                    self.port,
                    Kind::Tx {
                        sop: sop(s),
                        outcome,
                    },
                    frame,
                ));
            }
            O::ReceiveDiscarded => log_event(self.port, Kind::RxDiscarded),
            O::HardResetReceived => log_event(self.port, Kind::HardResetRx),
            O::HardResetSent => log_event(self.port, Kind::HardResetTx),
            O::CableResetReceived => log_event(self.port, Kind::CableResetRx),
            O::NotAcknowledged { .. } | O::Detached => {}
        }
    }
}

/// The device policy manager: offers the one PDO, accepts what fits it, follows the contract in the phase.
struct Dpm {
    offer: Offer,
    cc2: bool,
    /// The Request accepted last, until its `transition_power`.
    request: Option<(u8, u16, u16)>,
}

impl SourceDpm for Dpm {}
impl VdmDevicePolicyManager for Dpm {}
impl DrpDevicePolicyManager for Dpm {}

impl DevicePolicyManager for Dpm {
    fn source_capabilities(&mut self) -> SourceCapabilities {
        SourceCapabilities::new_vsafe5v_only(self.offer.max_10ma())
    }

    async fn evaluate_request(&mut self, request: &PowerSource) -> CapabilityResponse {
        if let PowerSource::FixedVariableSupply(rdo) = request
            && self
                .offer
                .accepts(rdo.object_position(), rdo.raw_operating_current())
        {
            self.request = Some((
                rdo.object_position(),
                rdo.raw_operating_current(),
                rdo.raw_max_operating_current(),
            ));
            CapabilityResponse::Accept
        } else {
            cnt!(pd_requests_rejected: u32);
            CapabilityResponse::Reject
        }
    }

    async fn transition_power(&mut self, _power_level: &PowerSource) -> Result<(), ()> {
        // 5 V is all there is, VBUS is there already: nothing to switch
        set_phase(match self.request.take() {
            Some((object_position, operating_10ma, max_10ma)) => Phase::Contract {
                cc2: self.cc2,
                object_position,
                operating_10ma,
                max_10ma,
            },
            // from PE_SRC_Disabled: the capabilities went unanswered nCapsCount times, a sink without PD
            None => Phase::NoPd { cc2: self.cc2 },
        });
        Ok(())
    }

    async fn hard_reset(&mut self) -> Result<(), ()> {
        stop_if_cut().await;
        // vSafe0V for tSrcRecover, then vSafe5V (wait_for_vbus in PE_SRC_Startup turns it on again)
        set_phase(Phase::Attached { cc2: self.cc2 });
        vbus_off();
        Timer::after_millis(SRC_RECOVER_MS).await;
        Ok(())
    }
}
