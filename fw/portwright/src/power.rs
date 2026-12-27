//! Plug VBUS (U601 AOZ1375), header VBUS_SW, the plug's data switch and the relay: API-11, FW-8, FW-14. PWR_EN (PB13) is
//! driven here. The other three and ~FLT, U601's fault output, are on the I/O expander: [`outputs`] is what they shall
//! do, and the task of `src/expander.rs` writes it (FW-96). While the expander does not answer nothing on it is
//! switched on, and [`expander_lost`] switches off what was; plug VBUS and its guard go on without it.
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
//! PWR_EN is a timer output that a comparator pulls low on an over-current without software (`src/pwr_cut.rs`,
//! FW-76). Its break interrupt latches `Tripped(HardwareOverCurrent)` here; only a mode write switches on again.
//!
//! A press of the button (API-13) goes through the same functions as the calls: [`press`].
//!
//! Boot state is everything off: both switches `ForceOff`, data connected, relay open, the same as the board's pulls
//! give an MCU and an expander in reset. A core halted by a debugger is not that state: TIM1 takes PWR_EN low
//! (`src/pwr_cut.rs`, FW-113), but the expander keeps header VBUS, the relay and the data cut as they are. After the halt
//! [`check_halt`] latches plug VBUS off with `Fault`, at the next ADC update or overrun.
//!
//! A cycle ends on a measurement made after its off edge ([`Switch::cycle_ready`]), so a device that began to supply
//! VBUS in the off time is seen: an off time shorter than two ADC updates (~28 ms) is stretched to them. A pulse keeps
//! its exact time and is checked against the last update.
//!
//! `plug.vbus_off_after` (API-89): [`power_task`] waits for the end of the countdown, then ends the PD source and switches the
//! plug off ([`time_up`]). The rules are in `portwright_board::off_after`.

use core::cell::RefCell;
use core::mem::MaybeUninit;

use crate::ww::ReplyTo;
use cnt::cnt;
use defmt::{info, warn};
use embassy_futures::select::{Either4, select, select4};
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
use portwright_api::{DataPath, GuardTrip, PdCapsError, PowerError, VbusMode, VbusState};
use portwright_board::off_after::OffAfter;
use portwright_board::pd::session::{self, After, Change, Session};
use portwright_board::pins::{Denied, Holder};
use portwright_board::plug_sink::{Levels, PlugSink, Role};
use portwright_board::power::{
    CycleError, DataSwitch, ModeError, Sample, Switch, Timed, usb_cycle_start,
};
use portwright_board::shortcut::{self, Action, Plug, Refused, Step};
use ww_si::{Millis, Second};

use crate::expander::{self, ExpanderDown};
use crate::pwr_cut::{CutPeripherals, PwrEn};
use crate::{PwrResources, adc, board, button, led, pd, pins, plug_sink, sbu_path, ucpd};

/// TIM2's count rate: one count per microsecond.
pub const TIMER_HZ: u32 = 1_000_000;

/// How long [`power_task`] waits before it looks again for the ADC update that ends a USB cycle.
const USB_END_RETRY_MS: u32 = 5;

/// Which VBUS switch.
#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
pub enum Which {
    Plug,
    Header,
}

/// What the expander's outputs of this module shall do; all `false` is off.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub struct PowerOutputs {
    pub relay: bool,
    pub header_vbus: bool,
    pub data_cut: bool,
}

/// Why a VBUS mode was refused or a cycle failed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PowerRefused {
    Mode(ModeError),
    /// The I/O expander does not answer.
    Expander,
}

impl From<ModeError> for PowerRefused {
    fn from(e: ModeError) -> Self {
        Self::Mode(e)
    }
}

impl From<ExpanderDown> for PowerRefused {
    fn from(ExpanderDown: ExpanderDown) -> Self {
        Self::Expander
    }
}

/// Why `plug.usb_cycle` did not start.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum UsbCycleRefused {
    Cycle(CycleError),
    /// The I/O expander does not answer.
    Expander,
}

impl From<CycleError> for UsbCycleRefused {
    fn from(e: CycleError) -> Self {
        Self::Cycle(e)
    }
}

impl From<ExpanderDown> for UsbCycleRefused {
    fn from(ExpanderDown: ExpanderDown) -> Self {
        Self::Expander
    }
}

struct Power {
    plug: Switch,
    /// The mode of `plug` a press of the button ended, for the next press; void after any other mode write.
    put_away: Option<VbusMode>,
    /// `plug.vbus_off_after`: when `plug` goes off by itself, us since the start.
    off_after: OffAfter,
    /// Whether the board runs from the plug: `plug` stays off then.
    sink: PlugSink,
    /// The reading of a charger on the plug (`src/pd/caps.rs`): `plug` stays off then, until the charger's VBUS is gone.
    pd_sink: Session,
    header: Switch,
    /// The plug data switch: what DATA_CUT follows.
    data: DataSwitch,
    /// PWR_EN, U601 EN (R601 pull-down).
    plug_en: PwrEn,
    /// RL1-RL2 closed.
    relay: bool,
    /// The I/O expander stopped answering during the running USB cycle; [`finish_usb`] takes it.
    usb_cycle_lost: bool,
    /// What [`expander::changed`] was last called for.
    signalled: PowerOutputs,
    /// What the red LED shows of plug VBUS now ([`plug_led`]).
    red: led::Mode,
    /// TIM2, the clock of the timed cycles' edges.
    timer: HwTimer<'static, TIM2>,
    /// The timed cycle TIM2 runs.
    timed: Option<TimedRun>,
    /// A timed cycle that ended, for [`power_task`] to answer.
    timed_done: Option<TimedDone>,
    /// The comparator cut plug VBUS, for [`power_task`] to log.
    hw_cut: bool,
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
    /// The on edge passed before the ADC update it needs: [`Power::end_deferred`] ends the cycle.
    on_due: bool,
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

/// The red (power) LED for a plug VBUS state: on while VBUS is on, off while it is off or its time ran out, a fast blink after a fault
/// or a guard trip.
fn plug_led(state: VbusState) -> led::Mode {
    match state {
        VbusState::On => led::Mode::On,
        VbusState::Off | VbusState::TimeUp => led::Mode::Off,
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
        let outputs = self.outputs();
        if outputs != self.signalled {
            self.signalled = outputs;
            expander::changed();
        }
        let red = plug_led(self.plug.state());
        if red != self.red {
            led::set(led::Led::Power, red);
            self.red = red;
        }
    }

    fn outputs(&self) -> PowerOutputs {
        PowerOutputs {
            relay: self.relay,
            header_vbus: self.header.enabled(),
            data_cut: self.data.path() == DataPath::Cut,
        }
    }

    /// PWR_EN alone from the plug switch: what the TIM2 interrupt does at an edge.
    fn apply_plug_en(&mut self) {
        self.plug_en.set(self.plug.enabled());
    }

    /// Busy while a USB cycle runs, or while the answer of the last timed cycle waits for [`power_task`]: a new
    /// cycle would overwrite it. A running timed cycle refuses through [`Switch::cycle_arm`].
    fn timed_free(&self) -> Result<(), CycleError> {
        if self.data.cycling() || self.timed_done.is_some() {
            return Err(CycleError::Busy);
        }
        Ok(())
    }

    /// Starts a timed cycle, unless one runs or the switch refuses it.
    fn start_timed(
        &mut self,
        method: CycleMethod,
        t: Timed,
        reply_to: Option<ReplyTo>,
    ) -> Result<(), CycleError> {
        self.timed_free()?;
        let token = self.plug.cycle_arm()?;
        self.arm(
            t,
            TimedRun {
                method,
                token,
                reply_to,
                off_at: 0,
                off_count: None,
                on_due: false,
            },
        );
        Ok(())
    }

    fn tim(&self) -> TimGp32 {
        self.timer.regs_gp32()
    }

    /// TIM2's count, the clock of the switches' trip delay too.
    fn now_us(&self) -> u32 {
        self.tim().cnt().read()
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

    /// Ends the timed cycle now, without its edges, when a mode write or a latched trip ended it before them.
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
        if self.end_ready(run.method, run.token) {
            self.finish_timed(run);
        } else {
            run.on_due = true;
            self.timed = Some(run);
        }
    }

    /// Whether the guard can decide now if the cycle started with `token` may switch on again. A cycle that something
    /// else ended has nothing to wait for.
    fn end_ready(&self, method: CycleMethod, token: u32) -> bool {
        if !self.plug.cycling() {
            return true;
        }
        sample().is_some() && (method == CycleMethod::VbusPulse || self.plug.cycle_ready(token))
    }

    /// Ends a timed cycle whose on edge waited for the ADC; called after every update.
    fn end_deferred(&mut self) {
        let Some(run) = self.timed.take() else {
            return;
        };
        if run.on_due && self.end_ready(run.method, run.token) {
            self.finish_timed(run);
        } else {
            self.timed = Some(run);
        }
    }

    /// The on edge: VBUS on again if the guard allows it, and the answer for [`power_task`].
    fn finish_timed(&mut self, run: TimedRun) {
        let r = self.tim();
        let result = self.plug.cycle_end(run.token, sample(), r.cnt().read());
        self.apply_plug_en();
        let on_count = r.cnt().read();
        // one that waited for the ADC is late on purpose
        let on_late_us = if run.on_due {
            0
        } else {
            on_count.wrapping_sub(r.ccr(1).read())
        };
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

impl Power {
    /// TIM1's break interrupt: PWR_EN is low already, the state follows.
    fn on_break(&mut self) {
        if !self.plug_en.take_break() || !self.plug.hardware_cut() {
            cnt!(vbus_break_spurious: u32, warn);
            return;
        }
        self.end_timed_early();
        self.hw_cut = true;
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

#[interrupt]
fn TIM1_BRK_UP_TRG_COM() {
    with(Power::on_break);
}

static POWER: Mutex<CriticalSectionRawMutex, RefCell<Option<Power>>> =
    Mutex::new(RefCell::new(None));
/// A cycle ended: its deferred answer is in [`CYCLE_DONE`].
static EVENT: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// A started cycle for [`power_task`].
static CYCLE: Signal<CriticalSectionRawMutex, CycleRequest> = Signal::new();
/// Finished cycles for the server to answer.
static CYCLE_DONE: Channel<CriticalSectionRawMutex, CycleDone, 2> = Channel::new();
/// An edge of a timed cycle passed, the cycle ended ([`Power::timed_done`]) or the comparator cut VBUS
/// ([`Power::hw_cut`]).
static TIMED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// `plug.vbus_off_after` was set, renewed or ended, for [`power_task`].
static OFF_AFTER: Signal<CriticalSectionRawMutex, ()> = Signal::new();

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
    /// No method: a press of the button, told on `inputs.events`.
    Button,
}

impl CycleMethod {
    fn name(self) -> defmt::Str {
        match self {
            CycleMethod::VbusCycle => defmt::intern!("VBUS cycle"),
            CycleMethod::UsbCycle => defmt::intern!("USB cycle"),
            CycleMethod::VbusPulse => defmt::intern!("VBUS pulse"),
            CycleMethod::Button => defmt::intern!("VBUS cycle of the button"),
        }
    }
}

/// The deferred answer of a `plug.vbus_cycle`, `plug.usb_cycle` or `plug.vbus_pulse`.
pub struct CycleDone {
    pub method: CycleMethod,
    /// From `cx.reply_to()`, `None` when the host expects no answer.
    pub reply_to: Option<ReplyTo>,
    pub result: Result<VbusState, PowerRefused>,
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
    let role = plug_sink::boot_role();
    let pd_sink = Session::after_reset(charger_before_reset(), role);
    let mut plug = Switch::new(true).block_reverse();
    if role == Role::Sink {
        // the pins only: Rd is there since the reset
        plug_sink::set_cc(role);
        plug.set_dut_supplies(true);
    }
    if pd_sink.holds() && pins::claim(Holder::Ucpd2).is_err() {
        // nothing has claimed a pin yet
        cnt!(pd_sink_claim_failed: u32, warn);
    }
    let mut power = Power {
        plug,
        put_away: None,
        off_after: OffAfter::new(),
        sink: PlugSink::new(role),
        pd_sink,
        // VBUS_SW comes off the receptacle before the shunt: its current isn't measured
        header: Switch::new(false).cut_on_new_level(),
        data: DataSwitch::new(),
        plug_en: PwrEn::new(
            b.plug_en,
            CutPeripherals {
                tim1: r.tim1,
                comp3: r.comp3,
                dac1: r.dac1,
            },
        ),
        relay: false,
        usb_cycle_lost: false,
        signalled: PowerOutputs::default(),
        red: led::Mode::Off,
        timer,
        timed: None,
        timed_done: None,
        hw_cut: false,
    };
    power.sync_pd_sink();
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
        plug_mv: r.peak_vbus_plug_mv as i32,
        above_rating: r.above_rating,
        plug_above: r.plug_above,
    })
}

/// A write of `plug.vbus_mode` by the computer or the button: refused while the PD source has plug VBUS. `ForceOff` ends
/// `plug.vbus_off_after`.
pub fn write_plug_mode(mode: VbusMode) -> Result<(), Refused> {
    if pd::holds_vbus() {
        return Err(Refused::PdHoldsVbus);
    }
    let is_off = mode == VbusMode::ForceOff;
    set_plug_mode(mode)?;
    if is_off && with(|p| p.off_after.clear()) {
        off_after_changed();
    }
    // a refused write changes nothing; one that went through may have re-armed a tripped switch
    crate::ww::OBSERVE.mark_changed_plug_vbus_mode();
    crate::ww::OBSERVE.mark_changed_plug_vbus();
    Ok(())
}

/// The time left of `plug.vbus_off_after`.
pub fn plug_off_after() -> Option<Millis<u32>> {
    let now_us = Instant::now().as_micros();
    with(|p| p.off_after.left(now_us))
}

/// Sets, renews or ends `plug.vbus_off_after`.
pub fn set_plug_off_after(after: Option<Millis<u32>>) -> Result<(), PowerError> {
    let now_us = Instant::now().as_micros();
    with(|p| p.off_after.set(after, now_us))?;
    match after {
        Some(after) => info!("plug goes off in {} ms", after.value),
        None => info!("plug has no time limit"),
    }
    off_after_changed();
    Ok(())
}

fn off_after_changed() {
    OFF_AFTER.signal(());
    crate::ww::OBSERVE.mark_changed_plug_vbus_off_after();
}

/// `plug.vbus_off_after` ran out: the PD source ends, then the plug's switch goes off, and a cycle that runs does not bring
/// it back. Nothing here awaits, so no write of a host comes in between.
fn time_up() {
    if pd::holds_vbus() {
        pd::stop();
    }
    with(|p| {
        p.plug.time_up();
        p.put_away = None;
        p.apply();
        p.end_timed_early();
    });
    info!("plug off, its time ran out");
    crate::ww::OBSERVE.mark_changed_plug_vbus_off_after();
    crate::ww::OBSERVE.mark_changed_plug_vbus_mode();
    crate::ww::OBSERVE.mark_changed_plug_vbus();
}

/// Sets the mode of the plug's switch, through the guard. PWR_EN follows at once.
pub fn set_plug_mode(mode: VbusMode) -> Result<(), ModeError> {
    set_mode(Which::Plug, mode)
}

/// Sets the mode of the header's VBUS_SW, through the guard. The expander's task switches it; a mode that switches it on
/// is refused while the expander does not answer.
pub fn set_header_mode(mode: VbusMode) -> Result<(), PowerRefused> {
    if mode != VbusMode::ForceOff {
        expander::check_up()?;
    }
    Ok(set_mode(Which::Header, mode)?)
}

fn set_mode(which: Which, mode: VbusMode) -> Result<(), ModeError> {
    let s = sample();
    let res = with(|p| {
        let now_us = p.now_us();
        let res = p.switch(which).set_mode(mode, s, now_us);
        if which == Which::Plug && res.is_ok() {
            p.put_away = None;
        }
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

/// What the expander's outputs shall do now.
pub fn outputs() -> PowerOutputs {
    with(|p| p.outputs())
}

/// The I/O expander stopped answering and its outputs are off: header VBUS_SW `Fault`, relay open, data connected. A
/// running `plug.usb_cycle` answers with the error at its end; plug VBUS comes back then as ever.
pub fn expander_lost() {
    let was_on = with(|p| {
        p.usb_cycle_lost |= p.data.cycling();
        p.data.set(DataPath::Connected);
        p.relay = false;
        let was_on = p.header.cut_by_fault();
        p.apply();
        was_on
    });
    if was_on {
        cnt!(header_vbus_faults: u32, warn);
        log_cut("header VBUS_SW cut", VbusState::Fault, sample());
    }
    crate::ww::OBSERVE.mark_changed_header_vbus_sw();
    crate::ww::OBSERVE.mark_changed_header_relay();
    crate::ww::OBSERVE.mark_changed_plug_data();
}

pub fn mode(which: Which) -> VbusMode {
    with(|p| p.switch(which).mode().clone())
}

pub fn state(which: Which) -> VbusState {
    with(|p| p.switch(which).state())
}

/// The board runs from the plug (`src/plug_sink.rs`): nothing switches plug VBUS on, nothing else gets the plug's CC.
pub fn plug_is_sink() -> bool {
    with(|p| p.sink.role() == Role::Sink)
}

/// Whether the board gives the plug VBUS now, from the receptacle.
pub fn gives_plug_vbus() -> bool {
    with(|p| p.sink.gives_vbus(p.plug.enabled()))
}

/// [`CHARGER`] while a charger may give the plug VBUS because of an Rd of this board.
const CHARGER_ON_PLUG: u32 = 0x5202_0A5D;

/// Tells the next boot that a charger's VBUS may still be on the plug. RAM that a reset keeps and a power cycle does not.
#[unsafe(link_section = ".uninit.CHARGER")]
static mut CHARGER: MaybeUninit<u32> = MaybeUninit::uninit();

/// Whether the reset took an Rd off the plug that a charger answered with VBUS.
fn charger_before_reset() -> bool {
    // SAFETY: only `init` reads the word, before `sync_pd_sink` first writes it; any bit pattern is a u32, and a
    // volatile read of RAM a reset kept is what this wants
    unsafe { (&raw const CHARGER).cast::<u32>().read_volatile() == CHARGER_ON_PLUG }
}

impl Power {
    /// The switch and the word for the next boot follow the PD sink. Before Rd goes on, after it went off.
    fn sync_pd_sink(&mut self) {
        let holds = self.pd_sink.holds();
        self.plug.set_pd_sink(holds);
        let word = if holds || self.sink.role() == Role::Sink {
            CHARGER_ON_PLUG
        } else {
            0
        };
        // SAFETY: every caller has POWER or, in `init`, the only `Power` there is
        unsafe { (&raw mut CHARGER).cast::<u32>().write_volatile(word) };
    }
}

/// Takes the plug for a reading of the charger on it (`plug.pd.caps`): from here on its switch stays open and its CC pins
/// are held, until the charger's VBUS is gone.
pub fn start_pd_sink() -> Result<(), PdCapsError> {
    let swd = crate::swd::session().is_some();
    let plug_mv = adc::latest().map(|r| i32::from(r.vbus_plug_mv));
    with(|p| {
        let mut session = p.pd_sink;
        session.start(session::Plug {
            switch_on: p.plug.enabled(),
            cycling: p.plug.cycling(),
            plug_mv,
            role: p.sink.role(),
            swd,
        })?;
        // `debug.ucpd_role` claims the same: a second claim of it would go through
        if pins::holds(Holder::Ucpd2) {
            return Err(PdCapsError::InUse {
                by: portwright_api::Holder::Ucpd2,
            });
        }
        // every function that takes the CC pins has a name in the API's enum
        pins::claim(Holder::Ucpd2).map_err(|d| PdCapsError::InUse {
            by: match d {
                Denied::InUse(by) => by.named(),
                _ => None,
            }
            .unwrap_or(portwright_api::Holder::Ucpd2),
        })?;
        p.pd_sink = session;
        p.sync_pd_sink();
        Ok(())
    })
}

/// The plug is held for a charger.
pub fn pd_sink_holds() -> bool {
    with(|p| p.pd_sink.holds())
}

/// The exchange with the charger has to end now, with [`end_pd_sink`]: the board lives from the charger.
pub fn pd_sink_takes_over() -> bool {
    with(|p| p.pd_sink.takes_over())
}

/// Ends the exchange with the charger. `off` takes Rd off the plug; when the board lives from the charger by now, Rd is
/// back within the same critical section, a few microseconds later, and the plug's own rule has it.
pub fn end_pd_sink(off: impl FnOnce()) {
    with(|p| {
        off();
        if p.pd_sink.rd_off() == After::TakeOver {
            p.plug.set_dut_supplies(true);
            if plug_sink::set_cc(Role::Sink) {
                p.sink.set_role(Role::Sink);
            }
        }
        p.sync_pd_sink();
    });
}

/// The plug's own Rp follows its VBUS (FW-74).
pub fn follow_plug_cc() {
    ucpd::follow_vbus(gives_plug_vbus());
}

/// Follows who supplies the board: takes Rd to the plug or off it, and with it the plug switch. One critical section: the
/// PD task runs above this one.
fn follow_supply() {
    let Some(r) = adc::latest() else {
        return;
    };
    let plug_mv = i32::from(r.vbus_plug_mv);
    with(|p| {
        let wanted = p.sink.update(Levels {
            receptacle_mv: i32::from(r.input_voltage_mv),
            plug_mv,
            plug_switch_on: p.plug.enabled(),
        });
        if p.pd_sink.update(plug_mv, wanted) == Change::Over {
            pins::release(Holder::Ucpd2);
            p.sync_pd_sink();
        }
        // the exchange with a charger has the CC: it sees `takes_over`, and `end_pd_sink` does the rest
        if p.pd_sink.shows_rd() {
            return;
        }
        let Some(role) = wanted else {
            return;
        };
        // refused while the PD source or an SWD session has the CC pins: asked again with the next update
        if plug_sink::set_cc(role) {
            p.sink.set_role(role);
        }
        p.plug.set_dut_supplies(p.sink.role() == Role::Sink);
        p.sync_pd_sink();
    });
}

/// One ADC update (from the ADC task): follows the supply, runs the guard and watches U601 FLTB and the plug's CC.
pub fn on_adc() {
    check_halt();
    follow_supply();
    let s = sample();
    let fault = expander::fault();
    let changed = with(|p| {
        let now_us = p.now_us();
        let plug = p.plug.on_sample(s, fault, now_us);
        let header = p.header.on_sample(s, false, now_us);
        if plug || header {
            p.apply();
            p.end_timed_early();
        }
        p.end_deferred();
        (
            plug.then_some(p.plug.state()),
            header.then_some(p.header.state()),
        )
    });
    follow_plug_cc();
    ucpd::watch_plug_cc();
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

/// After a debugger halted the core (FW-113): the guard did not run and TIM1 may have given PWR_EN back, so plug VBUS
/// goes off with `Fault` until the next mode write. Called by the ADC task, at every update and after an overrun.
pub fn check_halt() {
    let was_on = with(|p| {
        let running_us = p.tim().cnt().read() as u16;
        if !p.plug_en.halted(running_us) || !p.plug.cut_by_fault() {
            return false;
        }
        p.apply();
        p.end_timed_early();
        true
    });
    if was_on {
        cnt!(plug_vbus_halts: u32, warn);
        log_cut("plug VBUS cut after a halt", VbusState::Fault, sample());
        crate::ww::OBSERVE.mark_changed_plug_vbus();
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
        sbu_path::release_all().await;
    }
    with(|p| p.start_timed(method, t, reply_to))
    // no log line here: the logger holds a critical section for the ~250 us of a line, and with after = 0 that
    // would hold the on edge of a short pulse back (measured on B153A: 20 to 250 us pulses came out 262 us)
}

/// Does what a press of the button does with `action` set, through the functions of the matching calls. `Ok(false)`:
/// a cycle started, [`timed_edge`] tells its end.
pub fn press(action: Action) -> Result<bool, Refused> {
    let pd_holds = pd::holds_vbus();
    let step = with(|p| {
        let step = shortcut::press(
            action,
            &Plug {
                mode: p.plug.mode(),
                vbus: p.plug.state(),
                data: p.data.path(),
                put_away: p.put_away.as_ref(),
                cycling: p.plug.cycling() || p.timed_free().is_err(),
                pd_holds,
            },
        )?;
        // with the lock still held: a trip in between would be re-armed by the cycle
        if let Step::Cycle(t) = &step {
            p.start_timed(CycleMethod::Button, *t, None)?;
        }
        Ok::<_, Refused>(step)
    })?;
    let (new, put_away) = match step {
        Step::Cycle(_) => return Ok(false),
        Step::Data(path) => {
            return match set_data(path) {
                Ok(()) => Ok(true),
                Err(ExpanderDown) => Err(Refused::ExpanderDown),
            };
        }
        Step::PutAway => (VbusMode::ForceOff, Some(mode(Which::Plug))),
        Step::BringBack(on) => (on, None),
    };
    write_plug_mode(new)?;
    with(|p| p.put_away = put_away);
    Ok(true)
}

/// Starts `plug.usb_cycle` (CLI-26): with `with_vbus` SBU to Hi-Z first, then data cut and plug VBUS off;
/// [`power_task`] switches VBUS back on and connects data after `off` and hands the answer for `reply_to` to the
/// server ([`take_cycle_done`]).
pub async fn start_usb_cycle(
    off: &Second,
    with_vbus: bool,
    reply_to: Option<ReplyTo>,
) -> Result<(), UsbCycleRefused> {
    expander::check_up()?;
    if with_vbus {
        // checked on copies first: a refused cycle leaves SBU as it is
        with(|p| usb_cycle_start(&mut p.data.clone(), &mut p.plug.clone(), off, true))?;
        // before VBUS goes: nothing on SBU may back-power the DUT while it is off
        sbu_path::release_all().await;
        // the expander can stop answering during the release
        expander::check_up()?;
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

/// Runs the off time of `plug.usb_cycle` and the countdown of `plug.vbus_off_after`, and reports the edges of timed cycles
/// from the TIM2 interrupt. A new USB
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
        let end = with(|p| p.off_after.end_us()).map_or(Instant::MAX, Instant::from_micros);
        let countdown = Timer::at(end);
        match select4(
            off_time,
            CYCLE.wait(),
            TIMED.wait(),
            select(countdown, OFF_AFTER.wait()),
        )
        .await
        {
            Either4::First(()) => {
                let Some(req) = usb.take() else {
                    continue;
                };
                let ready = req
                    .vbus
                    .is_none_or(|token| with(|p| p.end_ready(CycleMethod::UsbCycle, token)));
                if ready {
                    finish_usb(req);
                } else {
                    let elapsed_ms = req.started.elapsed().as_millis() as u32;
                    usb = Some(CycleRequest {
                        off_ms: elapsed_ms + USB_END_RETRY_MS,
                        ..req
                    });
                }
            }
            Either4::Second(new) => {
                if let Some(req) = usb.take() {
                    finish_usb(req);
                }
                usb = Some(new);
            }
            Either4::Third(()) => timed_edge(),
            Either4::Fourth(_) => {
                if with(|p| p.off_after.take_due(Instant::now().as_micros())) {
                    time_up();
                }
            }
        }
    }
}

/// After an edge of a timed cycle or a cut by the comparator: the LED and the observed state follow, a cut is logged,
/// and a finished cycle is logged and answered.
fn timed_edge() {
    let (done, cut) = with(|p| {
        p.apply();
        let cut = core::mem::take(&mut p.hw_cut).then(|| p.plug.state());
        (p.timed_done.take(), cut)
    });
    crate::ww::OBSERVE.mark_changed_plug_vbus();
    if let Some(st) = cut {
        cnt!(vbus_hw_cuts: u32, warn);
        log_cut("plug VBUS cut in hardware", st, sample());
    }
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
    if done.method == CycleMethod::Button {
        button::acted(
            Action::CycleVbus,
            done.result.map(|_| ()).map_err(Refused::Mode),
        );
        return;
    }
    answer(CycleDone {
        method: done.method,
        reply_to: done.reply_to,
        result: done.result.map_err(PowerRefused::Mode),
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
            Some(token) => p.plug.cycle_end(token, s, p.now_us()),
            None => Ok(p.plug.state()),
        };
        p.data.cycle_end(req.data);
        p.apply();
        if core::mem::take(&mut p.usb_cycle_lost) {
            return Err(PowerRefused::Expander);
        }
        Ok(res?)
    });
    // the current just before switching back on shows VBUS really was off (~0 mA)
    info!(
        "plug USB cycle done after {} ms ({} mA while off): {}",
        req.started.elapsed().as_millis() as u32,
        s.map_or(0, |s| s.current_ma),
        match result {
            Ok(st) => state_name(st),
            Err(e) => refused_name(e),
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

/// Cuts or connects the plug's data; a cut is refused while the expander does not answer.
pub fn set_data(path: DataPath) -> Result<(), ExpanderDown> {
    if path == DataPath::Cut {
        expander::check_up()?;
    }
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
    crate::ww::OBSERVE.mark_changed_plug_data();
    Ok(())
}

pub fn data() -> DataPath {
    with(|p| p.data.path())
}

/// Opens or closes the relay; closing is refused while the expander does not answer.
pub fn set_relay(closed: bool) -> Result<(), ExpanderDown> {
    if closed {
        expander::check_up()?;
    }
    info!("relay {}", if closed { "closed" } else { "open" });
    with(|p| {
        p.relay = closed;
        p.apply();
    });
    Ok(())
}

pub fn relay() -> bool {
    with(|p| p.relay)
}

// Names for the log, interned by defmt so the text stays out of the image; `Debug2Format` would pull in
// `core::fmt` and every `Debug` impl (~20 KiB here).
fn state_name(st: VbusState) -> defmt::Str {
    match st {
        VbusState::Off => defmt::intern!("Off"),
        VbusState::On => defmt::intern!("On"),
        VbusState::Fault => defmt::intern!("Fault"),
        VbusState::TimeUp => defmt::intern!("TimeUp"),
        VbusState::Tripped(GuardTrip::OverVoltage) => defmt::intern!("Tripped(OverVoltage)"),
        VbusState::Tripped(GuardTrip::OverCurrent) => defmt::intern!("Tripped(OverCurrent)"),
        VbusState::Tripped(GuardTrip::OverPower) => defmt::intern!("Tripped(OverPower)"),
        VbusState::Tripped(GuardTrip::VbusAboveRating) => {
            defmt::intern!("Tripped(VbusAboveRating)")
        }
        VbusState::Tripped(GuardTrip::HardwareOverCurrent) => {
            defmt::intern!("Tripped(HardwareOverCurrent)")
        }
        VbusState::Tripped(GuardTrip::VbusChanged) => defmt::intern!("Tripped(VbusChanged)"),
        VbusState::Tripped(GuardTrip::ReversePower) => defmt::intern!("Tripped(ReversePower)"),
        #[allow(unreachable_patterns)] // future variants
        _ => defmt::intern!("?"),
    }
}

fn refused_name(e: PowerRefused) -> defmt::Str {
    match e {
        PowerRefused::Mode(e) => error_name(e),
        PowerRefused::Expander => defmt::intern!("the I/O expander does not answer"),
    }
}

/// Why a press did nothing, for the log.
pub fn press_refused_name(e: Refused) -> defmt::Str {
    match e {
        Refused::Mode(e) => error_name(e),
        Refused::Cycle(CycleError::Busy) => defmt::intern!("a cycle is running"),
        Refused::Cycle(CycleError::PdSink) => error_name(ModeError::PdSink),
        // its times are fixed, so only the switch's state is left
        Refused::Cycle(_) => defmt::intern!("ForceOff or the DUT supplies"),
        Refused::PdHoldsVbus => defmt::intern!("the PD source has plug VBUS"),
        Refused::Latched => defmt::intern!("plug VBUS latched off"),
        Refused::ExpanderDown => refused_name(PowerRefused::Expander),
    }
}

fn error_name(e: ModeError) -> defmt::Str {
    match e {
        ModeError::Invalid => defmt::intern!("invalid limits"),
        ModeError::VoltageAbove => defmt::intern!("max_voltage above the highest limit"),
        ModeError::CurrentAbove => defmt::intern!("max_current above the rating"),
        ModeError::TripDelayAbove => defmt::intern!("trip_delay too long"),
        ModeError::OverVoltage { .. } => defmt::intern!("VBUS over max_voltage"),
        ModeError::NoMeasurement => defmt::intern!("no measurement yet"),
        ModeError::CurrentNotMeasured => defmt::intern!("Auto without a current measurement"),
        ModeError::DutSupplies => defmt::intern!("the device on the plug supplies VBUS"),
        ModeError::PdSink => defmt::intern!("the PD sink has the plug"),
        ModeError::ReversePower { .. } => defmt::intern!("plug VBUS above the receptacle's"),
    }
}

fn log_cut(what: &str, st: VbusState, s: Option<Sample>) {
    let s = s.unwrap_or(Sample {
        vbus_mv: 0,
        current_ma: 0,
        plug_mv: 0,
        above_rating: false,
        plug_above: None,
    });
    // the run that tripped the guard: the peaks can come from different times
    let (vbus_mv, plug_mv) = s
        .plug_above
        .map_or((s.vbus_mv, s.plug_mv), |a| (a.vbus_mv, a.plug_mv));
    warn!(
        "{}: {} at {} mV (plug {} mV), {} mA",
        what,
        state_name(st),
        vbus_mv,
        plug_mv,
        s.current_ma
    );
}
