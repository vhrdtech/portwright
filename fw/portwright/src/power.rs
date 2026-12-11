//! Plug VBUS (U601 AOZ1375), header VBUS_SW (Q102), plug data switch (U701) and the relay (U101): API-11, FW-8,
//! FW-14. The pins are the board's (`src/board.rs`): rev A drives all of them, rev B only PWR_EN (PB13) so far;
//! there the others are on the I2C expander (FW-96), and [`data_switch_driven`] / [`relay_driven`] say so.
//!
//! The modes, states and the guard are `portwright_board::power::Switch`, unit-tested on the host; this module owns the pins,
//! feeds the guard from every ADC update ([`on_adc`], called by the ADC task, ~15 ms) and runs one cycle at a time:
//! the off time of `plug.usb_cycle` (CLI-26) in [`power_task`], the edges of `plug.vbus_cycle` and `plug.vbus_pulse`
//! from TIM2 (FW-32). Changes the server didn't make itself (a trip, a fault, the end of a cycle) mark the
//! observed property changed through the observe signal (`crate::ww::OBSERVE`, WireWeaver SRV-25), which also wakes
//! the server task; the deferred answer of a cycle comes through [`wait_event`] and [`take_cycle_done`].
//!
//! Timed cycles: TIM2 counts microseconds, 32 bits, free running. Compare channel 1 is the off edge, channel 2 the
//! on edge; the TIM2 interrupt (P0, the highest) writes PWR_EN and the switch state and nothing else, so an edge is
//! a few microseconds late at most, which the answer of `vbus_pulse` reports. [`power_task`] logs, drives the LED and
//! hands the answer to the server. ES0548 rev 4 2.8.2 ("Consecutive compare event missed in specific conditions",
//! all revisions, no workaround) needs one channel's compare value moved by one count between two counter cycles in
//! a specific mode; here each channel is written once per cycle, with the edges at least
//! `portwright_board::power::PULSE_OFF_US_MIN` apart.
//!
//! Boot state is everything off: both switches `ForceOff`, data connected, relay open (hw_b153a.md §14), the same
//! as the pull-downs give a halted MCU.

use core::cell::RefCell;

use cnt::cnt;
use defmt::{info, warn};
use embassy_futures::select::{Either3, select3};
use embassy_stm32::gpio::{Input, Level, Output};
use embassy_stm32::interrupt;
use embassy_stm32::interrupt::{InterruptExt, Priority};
use embassy_stm32::pac::timer::TimGp32;
use embassy_stm32::pac::timer::regs::SrGp16;
use embassy_stm32::peripherals::TIM2;
use embassy_stm32::timer::low_level::Timer as HwTimer;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use portwright_api::{DataPath, GuardTrip, VbusMode, VbusState};
use portwright_board::power::{
    CycleError, DataSwitch, ModeError, Sample, Switch, Timed, usb_cycle_start,
};
use wire_weaver::ReplyTo;
use ww_si::Second;

use crate::{PwrResources, adc, board, led, swd};

/// TIM2's count rate: one count per microsecond.
const TIMER_HZ: u32 = 1_000_000;

/// Which VBUS switch.
#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
pub enum Which {
    Plug,
    Header,
}

struct Power {
    plug: Switch,
    header: Switch,
    /// The plug data switch: what DATA_CUT follows.
    data: DataSwitch,
    /// PWR_EN, U601 EN (R601 pull-down).
    plug_en: Output<'static>,
    /// ~PWR_FLT, U601 FLTB; `None` where the firmware has no pin for it (rev B: expander P4).
    plug_flt: Option<Input<'static>>,
    /// The header VBUS_SW enable; `None` where the firmware has no pin for it.
    header_en: Option<Output<'static>>,
    /// DATA_CUT, high = DUT data disconnected; `None` where the firmware has no pin for it.
    data_cut: Option<Output<'static>>,
    /// RELAY_EN, high = RL1-RL2 closed; `None` where the firmware has no pin for it.
    relay: Option<Output<'static>>,
    /// What the red LED shows of plug VBUS now ([`plug_led`]).
    red: led::Mode,
    /// TIM2, the clock of the timed cycles' edges.
    timer: HwTimer<'static, TIM2>,
    /// The timed cycle TIM2 runs.
    timed: Option<TimedRun>,
    /// A timed cycle that ended, for [`power_task`] to answer.
    timed_done: Option<TimedDone>,
}

/// A timed cycle (`plug.vbus_cycle`, `plug.vbus_pulse`) between its call and its on edge.
struct TimedRun {
    method: CycleMethod,
    token: u32,
    reply_to: Option<ReplyTo>,
    /// When the off edge was due, in TIM2 counts.
    off_at: u32,
    /// When PWR_EN went low, in TIM2 counts; `None` before the off edge.
    off_count: Option<u32>,
}

/// How a timed cycle ended, from the TIM2 interrupt to [`power_task`].
struct TimedDone {
    method: CycleMethod,
    reply_to: Option<ReplyTo>,
    result: Result<VbusState, ModeError>,
    /// How long PWR_EN stayed low, us; 0 when the cycle ended before its off edge.
    off_us: u32,
    /// How late the off edge came, us.
    late_us: u32,
    /// How late the on edge came, us: only counted, the answer has the off time it stretched.
    on_late_us: u32,
}

/// The red (power) LED for a plug VBUS state: on while VBUS is on, off while it is off, a fast blink after a fault
/// or a guard trip.
fn plug_led(state: VbusState) -> led::Mode {
    match state {
        VbusState::On => led::Mode::On,
        VbusState::Off => led::Mode::Off,
        _ => led::Mode::Blink {
            on_ms: bedrock_led::look::ALERT_BLINK_MS,
            off_ms: bedrock_led::look::ALERT_BLINK_MS,
        },
    }
}

impl Power {
    fn switch(&mut self, which: Which) -> &mut Switch {
        match which {
            Which::Plug => &mut self.plug,
            Which::Header => &mut self.header,
        }
    }

    /// Drives the enable pins from the switch states; called after every change.
    fn apply(&mut self) {
        self.apply_plug_en();
        if let Some(en) = &mut self.header_en {
            en.set_level(Level::from(self.header.enabled()));
        }
        if let Some(cut) = &mut self.data_cut {
            cut.set_level(Level::from(self.data.path() == DataPath::Cut));
        }
        let red = plug_led(self.plug.state());
        if red != self.red {
            led::set(led::Led::Power, red);
            self.red = red;
        }
    }

    /// PWR_EN alone from the plug switch: what the TIM2 interrupt does at an edge.
    fn apply_plug_en(&mut self) {
        self.plug_en.set_level(Level::from(self.plug.enabled()));
    }

    /// Busy while a USB cycle runs, or while the answer of the last timed cycle waits for [`power_task`]: a new
    /// cycle would overwrite it. A running timed cycle refuses through [`Switch::cycle_arm`].
    fn timed_free(&self) -> Result<(), CycleError> {
        if self.data.cycling() || self.timed_done.is_some() {
            return Err(CycleError::Busy);
        }
        Ok(())
    }

    fn tim(&self) -> TimGp32 {
        self.timer.regs_gp32()
    }

    /// Arms TIM2 for a timed cycle: the off edge `t.after_us` from now, the on edge `t.off_us` after it.
    fn arm(&mut self, t: Timed, run: TimedRun) {
        let r = self.tim();
        let now = r.cnt().read();
        let off_at = now.wrapping_add(t.after_us);
        r.ccr(0).write_value(off_at);
        r.ccr(1).write_value(off_at.wrapping_add(t.off_us));
        clear_cc(r, 0);
        clear_cc(r, 1);
        r.dier().modify(|w| {
            w.set_ccie(0, true);
            w.set_ccie(1, true);
        });
        // a match the counter already passed would come only after the wrap: the event from software instead
        if r.cnt().read().wrapping_sub(now) >= t.after_us {
            r.egr().write(|w| w.set_ccg(0, true));
        }
        self.timed = Some(TimedRun { off_at, ..run });
    }

    /// Ends the timed cycle now, without its edges, when a mode write ended it before them.
    fn end_timed_early(&mut self) {
        if self.plug.cycling() {
            return;
        }
        if let Some(run) = self.timed.take() {
            self.cancel(run);
        }
    }

    /// Answers `run` with the state as it is, its edges not run.
    fn cancel(&mut self, run: TimedRun) {
        disarm(self.tim());
        self.timed_done = Some(TimedDone {
            method: run.method,
            reply_to: run.reply_to,
            result: Ok(self.plug.state()),
            off_us: 0,
            late_us: 0,
            on_late_us: 0,
        });
        TIMED.signal(());
    }

    /// The TIM2 interrupt: the off and on edges of the armed cycle, in that order, also when both are due at once.
    fn on_timer(&mut self) {
        let r = self.tim();
        let sr = r.sr().read();
        let dier = r.dier().read();
        let off_due = sr.ccif(0) && dier.ccie(0);
        let on_due = sr.ccif(1) && dier.ccie(1);
        if off_due {
            clear_cc(r, 0);
            r.dier().modify(|w| w.set_ccie(0, false));
        }
        if on_due {
            clear_cc(r, 1);
            r.dier().modify(|w| w.set_ccie(1, false));
        }
        let Some(mut run) = self.timed.take() else {
            if off_due || on_due {
                cnt!(vbus_timer_spurious: u32, warn);
            }
            return;
        };
        if off_due {
            if !self.plug.cycle_off(run.token) {
                // a mode write ended the cycle (set_mode cancels it, so this is a late race at most)
                self.cancel(run);
                return;
            }
            self.apply_plug_en();
            run.off_count = Some(r.cnt().read());
            TIMED.signal(());
        }
        if !on_due {
            self.timed = Some(run);
            return;
        }
        let result = self.plug.cycle_end(run.token, sample());
        self.apply_plug_en();
        let on_count = r.cnt().read();
        let on_late_us = on_count.wrapping_sub(r.ccr(1).read());
        let (off_us, late_us) = match run.off_count {
            Some(off) => (on_count.wrapping_sub(off), off.wrapping_sub(run.off_at)),
            None => (0, 0),
        };
        self.timed_done = Some(TimedDone {
            method: run.method,
            reply_to: run.reply_to,
            result,
            off_us,
            late_us,
            on_late_us,
        });
        TIMED.signal(());
    }
}

/// Clears compare flag `ch` and no other: SR's flags are cleared by writing 0, a 1 leaves a flag as it is.
fn clear_cc(r: TimGp32, ch: usize) {
    r.sr().write_value(SrGp16(!(1 << (ch + 1))));
}

/// Both compare interrupts off.
fn disarm(r: TimGp32) {
    r.dier().modify(|w| {
        w.set_ccie(0, false);
        w.set_ccie(1, false);
    });
}

#[interrupt]
fn TIM2() {
    with(Power::on_timer);
}

static POWER: Mutex<CriticalSectionRawMutex, RefCell<Option<Power>>> =
    Mutex::new(RefCell::new(None));
/// A cycle ended: its deferred answer is in [`CYCLE_DONE`].
static EVENT: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// A started cycle for [`power_task`].
static CYCLE: Signal<CriticalSectionRawMutex, CycleRequest> = Signal::new();
/// Finished cycles for the server to answer.
static CYCLE_DONE: Channel<CriticalSectionRawMutex, CycleDone, 2> = Channel::new();
/// An edge of a timed cycle passed, or the cycle ended ([`Power::timed_done`]).
static TIMED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// A started `plug.usb_cycle` for [`power_task`]: data, and plug VBUS with `with_vbus`, with the tokens that end
/// them.
#[derive(Clone, Copy)]
struct CycleRequest {
    off_ms: u32,
    data: u32,
    vbus: Option<u32>,
    reply_to: Option<ReplyTo>,
    started: Instant,
}

/// Which method a finished cycle answers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CycleMethod {
    VbusCycle,
    UsbCycle,
    VbusPulse,
}

impl CycleMethod {
    fn name(self) -> defmt::Str {
        match self {
            CycleMethod::VbusCycle => defmt::intern!("VBUS cycle"),
            CycleMethod::UsbCycle => defmt::intern!("USB cycle"),
            CycleMethod::VbusPulse => defmt::intern!("VBUS pulse"),
        }
    }
}

/// The deferred answer of a `plug.vbus_cycle`, `plug.usb_cycle` or `plug.vbus_pulse`.
pub struct CycleDone {
    pub method: CycleMethod,
    /// From `cx.reply_to()`, `None` when the host expects no answer.
    pub reply_to: Option<ReplyTo>,
    pub result: Result<VbusState, ModeError>,
    /// The edges of a timed cycle as TIM2 saw them: how long PWR_EN was low and how late the off edge came, us.
    pub off_us: u32,
    pub late_us: u32,
}

/// Takes the pins and sets the boot state: all off, data connected, relay open. Starts TIM2 counting
/// microseconds for the timed cycles.
pub fn init(r: PwrResources, b: board::PwrBoardResources) {
    let timer = HwTimer::new(r.tim2);
    let clock_hz = timer.get_clock_frequency().0;
    // an exact microsecond: TIM2's clock is a whole number of MHz (64 MHz, APB undivided)
    defmt::assert!(
        clock_hz.is_multiple_of(TIMER_HZ),
        "TIM2 clock not a whole number of MHz"
    );
    let regs = timer.regs_gp32();
    regs.psc()
        .write_value(defmt::unwrap!(u16::try_from(clock_hz / TIMER_HZ - 1)));
    regs.arr().write_value(u32::MAX);
    // the prescaler loads at an update event; its flag is not used
    regs.egr().write(|w| w.set_ug(true));
    regs.sr().write_value(SrGp16(0));
    timer.start();
    let pins = board::pwr_pins(b);
    let power = Power {
        plug: Switch::new(true),
        // VBUS_SW comes off the receptacle before the shunt: its current isn't measured
        header: Switch::new(false),
        data: DataSwitch::new(),
        plug_en: pins.plug_en,
        plug_flt: pins.plug_flt,
        header_en: pins.header_en,
        data_cut: pins.data_cut,
        relay: pins.relay,
        red: led::Mode::Off,
        timer,
        timed: None,
        timed_done: None,
    };
    POWER.lock(|p| p.replace(Some(power)));
    interrupt::TIM2.set_priority(Priority::P0);
    // SAFETY: the handler only takes POWER through its critical section, which init filled just now
    unsafe { interrupt::TIM2.enable() };
}

fn with<R>(f: impl FnOnce(&mut Power) -> R) -> R {
    POWER.lock(|p| {
        let mut p = p.borrow_mut();
        // init() runs before the tasks that call in here are spawned
        let p = defmt::unwrap!(p.as_mut());
        f(p)
    })
}

/// The guard's view of the newest ADC update: the worst voltage and current of it.
fn sample() -> Option<Sample> {
    adc::latest().map(|r| Sample {
        vbus_mv: r.peak_input_voltage_mv as i32,
        current_ma: r.peak_input_current_ma as i32,
    })
}

/// Sets the mode of a switch, through the guard. The pin follows at once.
pub fn set_mode(which: Which, mode: VbusMode) -> Result<(), ModeError> {
    let s = sample();
    let res = with(|p| {
        let res = p.switch(which).set_mode(mode, s);
        p.apply();
        p.end_timed_early();
        res
    });
    match res {
        Ok(()) => info!("{} VBUS mode set, {}", which, state_name(state(which))),
        Err(e) => warn!("{} VBUS mode refused: {}", which, error_name(e)),
    }
    res
}

/// Whether the firmware drives the header VBUS_SW switch on this board.
pub fn header_switch_driven() -> bool {
    with(|p| p.header_en.is_some())
}

/// Whether the firmware drives the plug data switch on this board: `plug.data` Cut and `plug.usb_cycle` need it.
pub fn data_switch_driven() -> bool {
    with(|p| p.data_cut.is_some())
}

/// Whether the firmware drives the header relay on this board.
pub fn relay_driven() -> bool {
    with(|p| p.relay.is_some())
}

pub fn mode(which: Which) -> VbusMode {
    with(|p| p.switch(which).mode().clone())
}

pub fn state(which: Which) -> VbusState {
    with(|p| p.switch(which).state())
}

/// One ADC update (from the ADC task): runs the guard and watches U601 FLTB.
pub fn on_adc() {
    let s = sample();
    let changed = with(|p| {
        let fault = p.plug_flt.as_ref().is_some_and(|f| f.is_low());
        let plug = p.plug.on_sample(s, fault);
        let header = p.header.on_sample(s, false);
        if plug || header {
            p.apply();
        }
        (
            plug.then_some(p.plug.state()),
            header.then_some(p.header.state()),
        )
    });
    if let (Some(st), _) | (_, Some(st)) = changed {
        match st {
            VbusState::Fault => {
                cnt!(plug_vbus_faults: u32, warn);
            }
            _ => {
                cnt!(vbus_trips: u32, warn);
            }
        }
    }
    if let Some(st) = changed.0 {
        log_cut("plug VBUS cut", st, s);
        crate::ww::OBSERVE.mark_changed_plug_vbus();
    }
    if let Some(st) = changed.1 {
        log_cut("header VBUS_SW cut", st, s);
        crate::ww::OBSERVE.mark_changed_header_vbus_sw();
    }
}

/// Starts a timed cycle, `plug.vbus_cycle` (`release_sbu`: SBU to Hi-Z first) or `plug.vbus_pulse`: arms TIM2,
/// whose interrupt switches plug VBUS off after `t.after_us` and back on `t.off_us` later; [`power_task`] then hands
/// the answer for `reply_to` to the server ([`take_cycle_done`]).
pub async fn start_timed(
    method: CycleMethod,
    t: Timed,
    release_sbu: bool,
    reply_to: Option<ReplyTo>,
) -> Result<(), CycleError> {
    if release_sbu {
        // checked on a copy first: a refused cycle leaves SBU as it is
        with(|p| {
            p.timed_free()?;
            p.plug.clone().cycle_arm().map(|_| ())
        })?;
        // before VBUS goes: nothing on SBU may back-power the DUT while it is off
        swd::release().await;
    }
    with(|p| {
        p.timed_free()?;
        let token = p.plug.cycle_arm()?;
        p.arm(
            t,
            TimedRun {
                method,
                token,
                reply_to,
                off_at: 0,
                off_count: None,
            },
        );
        Ok(())
    })
    // no log line here: the logger holds a critical section for the ~250 us of a line, and with after = 0 that
    // would hold the on edge of a short pulse back (measured on B153A: 20 to 250 us pulses came out 262 us)
}

/// Starts `plug.usb_cycle` (CLI-26): with `with_vbus` SBU to Hi-Z first, then data cut and plug VBUS off;
/// [`power_task`] switches VBUS back on and connects data after `off` and hands the answer for `reply_to` to the
/// server ([`take_cycle_done`]).
pub async fn start_usb_cycle(
    off: &Second,
    with_vbus: bool,
    reply_to: Option<ReplyTo>,
) -> Result<(), CycleError> {
    if with_vbus {
        // checked on copies first: a refused cycle leaves SBU as it is
        with(|p| usb_cycle_start(&mut p.data.clone(), &mut p.plug.clone(), off, true))?;
        // before VBUS goes: nothing on SBU may back-power the DUT while it is off
        swd::release().await;
    }
    let started = with(|p| {
        let res = usb_cycle_start(&mut p.data, &mut p.plug, off, with_vbus);
        p.apply();
        res
    })?;
    info!(
        "plug USB cycle: data{} off for {} ms",
        if with_vbus { " and VBUS" } else { "" },
        started.off_ms
    );
    CYCLE.signal(CycleRequest {
        off_ms: started.off_ms,
        data: started.data,
        vbus: started.vbus,
        reply_to,
        started: Instant::now(),
    });
    Ok(())
}

/// Runs the off time of `plug.usb_cycle` and reports the edges of timed cycles from the TIM2 interrupt. A new USB
/// cycle (after a mode or data write ended the old one) replaces a running one, which is then answered with the
/// state as it is.
#[embassy_executor::task]
pub async fn power_task() {
    let mut usb: Option<CycleRequest> = None;
    loop {
        let until = usb.map(|r| r.started + Duration::from_millis(r.off_ms as u64));
        let off_time = async {
            match until {
                Some(t) => Timer::at(t).await,
                None => core::future::pending().await,
            }
        };
        match select3(off_time, CYCLE.wait(), TIMED.wait()).await {
            Either3::First(()) => {
                if let Some(req) = usb.take() {
                    finish_usb(req);
                }
            }
            Either3::Second(new) => {
                if let Some(req) = usb.take() {
                    finish_usb(req);
                }
                usb = Some(new);
            }
            Either3::Third(()) => timed_edge(),
        }
    }
}

/// After an edge of a timed cycle: the LED and the observed state follow, and a finished cycle is logged and
/// answered.
fn timed_edge() {
    let done = with(|p| {
        p.apply();
        p.timed_done.take()
    });
    crate::ww::OBSERVE.mark_changed_plug_vbus();
    let Some(done) = done else {
        return;
    };
    if done.late_us > LATE_US_WARN || done.on_late_us > LATE_US_WARN {
        cnt!(vbus_timer_late_edges: u32, warn);
    }
    info!(
        "plug {} done: off {} us, {} us late: {}",
        done.method.name(),
        done.off_us,
        done.late_us,
        match done.result {
            Ok(st) => state_name(st),
            Err(e) => error_name(e),
        }
    );
    answer(CycleDone {
        method: done.method,
        reply_to: done.reply_to,
        result: done.result,
        off_us: done.off_us,
        late_us: done.late_us,
    });
}

/// An edge later than this, us, is counted (`vbus_timer_late_edges`): a P0 interrupt or a critical section (a defmt
/// line holds one for ~250 us) held TIM2's interrupt up that long. On B153A the off edge comes 8 to 9 us late and the
/// on edge, after the guard's check, about 22 us, so PWR_EN stays low about 13 us longer than asked.
const LATE_US_WARN: u32 = 50;

fn answer(done: CycleDone) {
    if CYCLE_DONE.try_send(done).is_err() {
        cnt!(vbus_cycle_answers_dropped: u32, warn);
    }
    EVENT.signal(());
}

fn finish_usb(req: CycleRequest) {
    let s = sample();
    let result = with(|p| {
        // VBUS first, as a plug's longer power pins mate before its data pins
        let res = match req.vbus {
            Some(token) => p.plug.cycle_end(token, s),
            None => Ok(p.plug.state()),
        };
        p.data.cycle_end(req.data);
        p.apply();
        res
    });
    // the current just before switching back on shows VBUS really was off (~0 mA)
    info!(
        "plug USB cycle done after {} ms ({} mA while off): {}",
        req.started.elapsed().as_millis() as u32,
        s.map_or(0, |s| s.current_ma),
        match result {
            Ok(st) => state_name(st),
            Err(e) => error_name(e),
        }
    );
    crate::ww::OBSERVE.mark_changed_plug_vbus();
    crate::ww::OBSERVE.mark_changed_plug_data();
    answer(CycleDone {
        method: CycleMethod::UsbCycle,
        reply_to: req.reply_to,
        result,
        off_us: 0,
        late_us: 0,
    });
}

/// Waits until something changed outside a handler.
pub async fn wait_event() {
    EVENT.wait().await
}

/// A finished cycle to answer, if any.
pub fn take_cycle_done() -> Option<CycleDone> {
    CYCLE_DONE.try_receive().ok()
}

pub fn set_data(path: DataPath) {
    info!(
        "plug data {}",
        if path == DataPath::Cut {
            "cut"
        } else {
            "connected"
        }
    );
    with(|p| {
        p.data.set(path);
        p.apply();
    });
}

pub fn data() -> DataPath {
    with(|p| p.data.path())
}

pub fn set_relay(closed: bool) {
    info!("relay {}", if closed { "closed" } else { "open" });
    with(|p| {
        if let Some(relay) = &mut p.relay {
            relay.set_level(Level::from(closed));
        }
    });
}

pub fn relay() -> bool {
    with(|p| p.relay.as_ref().is_some_and(|r| r.is_set_high()))
}

// Names for the log, interned by defmt so the text stays out of the image; `Debug2Format` would pull in
// `core::fmt` and every `Debug` impl (~20 KiB here).
fn state_name(st: VbusState) -> defmt::Str {
    match st {
        VbusState::Off => defmt::intern!("Off"),
        VbusState::On => defmt::intern!("On"),
        VbusState::Fault => defmt::intern!("Fault"),
        VbusState::Tripped(GuardTrip::OverVoltage) => defmt::intern!("Tripped(OverVoltage)"),
        VbusState::Tripped(GuardTrip::OverCurrent) => defmt::intern!("Tripped(OverCurrent)"),
        VbusState::Tripped(GuardTrip::OverPower) => defmt::intern!("Tripped(OverPower)"),
        #[allow(unreachable_patterns)] // future variants
        _ => defmt::intern!("?"),
    }
}

fn error_name(e: ModeError) -> defmt::Str {
    match e {
        ModeError::Invalid => defmt::intern!("invalid limits"),
        ModeError::VoltageAbove => defmt::intern!("max_voltage above the highest limit"),
        ModeError::CurrentAbove => defmt::intern!("max_current above the rating"),
        ModeError::OverVoltage { .. } => defmt::intern!("VBUS over max_voltage"),
        ModeError::NoMeasurement => defmt::intern!("no measurement yet"),
        ModeError::CurrentNotMeasured => defmt::intern!("Auto without a current measurement"),
    }
}

fn log_cut(what: &str, st: VbusState, s: Option<Sample>) {
    let s = s.unwrap_or(Sample {
        vbus_mv: 0,
        current_ma: 0,
    });
    warn!(
        "{}: {} at {} mV, {} mA",
        what,
        state_name(st),
        s.vbus_mv,
        s.current_ma
    );
}
