//! VBUS switch modes and the firmware-side guard of the portwright firmware (`fw/portwright/src/power.rs`, API-11).
//!
//! A [`DataSwitch`] is the plug's data switch with the off time of a USB cycle (CLI-26), [`usb_cycle_start`]
//! starts one on both switches.
//!
//! A [`Switch`] is one VBUS switch (plug U601, header VBUS_SW): the [`VbusMode`] a host set, the [`VbusState`] the
//! firmware reports, and the guard that cuts it when the receptacle VBUS, the current or the power goes over the
//! mode's limits, when the plug would feed the receptacle, or when the switch reports a fault (U601 FLTB). The firmware
//! drives the enable pin from [`Switch::enabled`] after every call and feeds it one [`Sample`] per ADC update.
//!
//! No embassy and no GPIO in here, so the rules are unit-tested on the host, as [`crate::hub`] and `portwright_dap` do.

use crate::trip_delay::{self, SwitchOn};
use portwright_api::{Cause, DataPath, GuardTrip, PowerError, VbusMode, VbusState};
use ww_si::ww_numeric::NumericValue;
use ww_si::{Prefix, Second, Volt};

/// FLTB low in this many samples in a row is a fault (one ADC update is ~15 ms): a glitch during soft start or an
/// ESD hit is not.
pub const FAULT_SAMPLES: u8 = 2;

/// Longest `vbus_cycle` off time, ms: a longer one is an `InvalidArgument` (most likely a unit mistake).
pub const MAX_CYCLE_OFF_MS: u32 = 60_000;

/// Shortest `vbus_pulse` off time, us: the interrupt latency of the edges is a few microseconds.
pub const PULSE_OFF_US_MIN: u32 = 10;

/// Longest `vbus_pulse` off time, us: a longer dropout is a `vbus_cycle`.
pub const PULSE_OFF_US_MAX: u32 = 1_000_000;

/// Longest `after` of `vbus_cycle` and `vbus_pulse`, us.
pub const AFTER_US_MAX: u32 = 60_000_000;

/// One measurement the guard checks: the worst values of one ADC update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Sample {
    /// Receptacle VBUS (`+V1`, PA3), mV.
    pub vbus_mv: i32,
    /// Current through the shunt, mA, + = computer -> DUT. The guard checks its magnitude.
    pub current_ma: i32,
    /// Plug VBUS (PA5), mV.
    pub plug_mv: i32,
    /// Either VBUS stayed above [`RATING_MV`] for [`VBUS_HOLD_US`] ([`HoldWatch`]).
    pub above_rating: bool,
    /// Plug VBUS stayed above the receptacle's by more than the margin for [`VBUS_HOLD_US`]
    /// (`crate::vbus_guard`): both voltages at that time.
    pub plug_above: Option<PlugAbove>,
}

/// Both sides of the plug's switch in one ADC sequence, while plug VBUS was above the receptacle's. The peaks of a
/// [`Sample`] can come from different times and need not differ by the margin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct PlugAbove {
    pub plug_mv: i32,
    pub vbus_mv: i32,
}

/// VBUS on either side above this is too much for the board, whatever the mode allows, mV: U601 operates up to 23 V
/// and its own over-voltage protection acts at 24 V (notes_b153b.md N19).
pub const RATING_MV: i32 = 22_000;

/// How long VBUS stays above [`RATING_MV`], or the plug's above the receptacle's, before the switches go off, us: a
/// slow or misbehaving source does, the ringing of a hot plug does not (microseconds, for the TVS).
///
/// It also covers a switch-on, which could show the receptacle's dip beside a plug that is still charged: U601 is
/// through it after 1.6 ms of delay and 0.4 ms of rise (AOZ1375DI Rev. 2.1 p. 4, 20 V and 68 uF with 1 nF at its
/// soft-start pin), its current limiter after 1 ms (tOCP, p. 4). The base sequence is 714 us, so five in a row are
/// needed.
pub const VBUS_HOLD_US: u32 = 3_000;

/// The ADC code, in 1/16 of a 12 bit step, a divider gives for `input_mv` at its top: a compare per sequence is
/// cheaper than a conversion.
pub const fn divider_code_x16(input_mv: u32, vdda_mv: u32, top_ohm: u32, bottom_ohm: u32) -> u32 {
    // input_mv x bottom_ohm stays far below 32 bits for the VBUS dividers (26 V, 2 kOhm)
    let pin_mv = input_mv * bottom_ohm / (top_ohm + bottom_ohm);
    let vdda_mv = if vdda_mv == 0 { 1 } else { vdda_mv };
    pin_mv * 4095 * 16 / vdda_mv
}

/// Divider in front of PA3 (receptacle VBUS) and of PA5 (plug VBUS), x7.17: up to 23.67 V at a supply of 3.3 V.
pub const VBUS_TOP_OHM: u32 = 10_000;
/// See [`VBUS_TOP_OHM`].
pub const VBUS_BOTTOM_OHM: u32 = 1_620;

/// The nominal VBUS in mV of a reading behind that divider, in 1/16 of a 12 bit code, at the supply `vdda_mv` (up to
/// 5 V). Scaled back from the 1/16 mV pin voltage to keep resolution.
pub const fn divider_input_mv(code_x16: u32, vdda_mv: u32) -> u16 {
    let pin_x16 = vdda_mv * code_x16 / 4095;
    let div = 16 * VBUS_BOTTOM_OHM;
    ((pin_x16 * (VBUS_TOP_OHM + VBUS_BOTTOM_OHM) + div / 2) / div) as u16
}

/// On which side of a limit one ADC sequence saw VBUS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side<T> {
    Below,
    /// Above it only with one of the two supply voltages the reading can have been made at (`crate::vbus_guard`).
    Unclear,
    /// Above it, with what was sampled.
    Above(T),
}

/// Counts how long VBUS has been where it must not be (above [`RATING_MV`], or the plug's above the
/// receptacle's), over the sequences of one ADC update and on into the next.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HoldWatch {
    run_us: u32,
}

impl HoldWatch {
    pub const fn new() -> Self {
        HoldWatch { run_us: 0 }
    }

    /// The next sequence, which takes `sequence_us`. Returns what it sampled when VBUS is above the limit and the run
    /// has lasted [`VBUS_HOLD_US`]. An unclear sequence counts into the run, so a moving supply does not start the
    /// time of a real over-voltage over, but it never ends the run with a cut by itself.
    pub fn see<T>(&mut self, side: Side<T>, sequence_us: u32) -> Option<T> {
        self.run_us = match side {
            Side::Below => 0,
            Side::Unclear | Side::Above(_) => self.run_us.saturating_add(sequence_us),
        };
        match side {
            Side::Above(sampled) if self.run_us >= VBUS_HOLD_US => Some(sampled),
            _ => None,
        }
    }
}

/// How far the two counters of [`HaltWatch`] may drift apart before that is a halt, us: they run from one clock, so
/// only their prescalers' phases and the time between the two reads count.
pub const HALT_US: u16 = 20;

/// Sees afterwards that a debugger halted the core (FW-113): of two microsecond counters one stops in a halt and one
/// runs on. A halt within [`HALT_US`] of a multiple of 65.536 ms is missed, and so is every halt while the debugger
/// stops both counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HaltWatch {
    /// The running counter minus the stopping one at the last look; `None` before the first.
    offset: Option<u16>,
}

impl HaltWatch {
    pub const fn new() -> Self {
        HaltWatch { offset: None }
    }

    /// Both counters, read one right after the other: whether the core was halted since the last call.
    pub fn update(&mut self, running: u16, stopping: u16) -> bool {
        let offset = running.wrapping_sub(stopping);
        let Some(last) = self.offset.replace(offset) else {
            return false;
        };
        let moved = offset.wrapping_sub(last);
        moved.min(moved.wrapping_neg()) > HALT_US
    }
}

/// How far plug VBUS may be above the receptacle's before the plug's switch goes off or stays off: the range and
/// default of `device.settings.plug_vbus_reverse_margin`, mV (FW-112).
///
/// One ADC measures both sides, so its error cancels and the mismatch of the two dividers is left. Resistors of 10 k
/// and 1.62 k, taken as 1 %, make it 3.5 % at most: 0.18 V at 5 V and 0.77 V at [`RATING_MV`], which the range
/// starts above. The switch adds under 0.12 V at the 6.2 A its limiter allows toward the computer (18.2 mOhm,
/// AOZ1375DI Rev. 2.1 p. 3), so back-feed through a closed switch never reaches the margin.
pub const REVERSE_MARGIN_MIN_MV: i32 = 800;
/// See [`REVERSE_MARGIN_MIN_MV`].
pub const REVERSE_MARGIN_MAX_MV: i32 = 5_000;
/// See [`REVERSE_MARGIN_MIN_MV`].
pub const REVERSE_MARGIN_DEFAULT_MV: i32 = 1_000;

/// `device.settings.plug_vbus_reverse_margin` in mV, `None` outside its range or not a number we read.
pub fn reverse_margin_mv(v: &Volt) -> Option<i32> {
    milli(v.prefix, &v.value)
        .filter(|mv| (REVERSE_MARGIN_MIN_MV..=REVERSE_MARGIN_MAX_MV).contains(mv))
}

/// The answer to a reverse margin outside its range.
pub fn reverse_margin_error() -> PowerError {
    PowerError::ReverseMarginRange {
        min: volt(REVERSE_MARGIN_MIN_MV),
        max: volt(REVERSE_MARGIN_MAX_MV),
    }
}

/// Whether power would flow from the plug into the receptacle: `plug` is above `receptacle` by more than `margin`. All
/// three in one unit, mV or the codes of [`divider_code_x16`].
pub const fn plug_above_receptacle(plug: u32, receptacle: u32, margin: u32) -> bool {
    plug > receptacle.saturating_add(margin)
}

impl Sample {
    /// |V x I| in mW, without 64-bit maths: V up to ~26 V and I up to ~7 A keep it in `i32`.
    pub fn power_mw(&self) -> i32 {
        (self
            .vbus_mv
            .saturating_mul(self.current_ma.saturating_abs())
            / 1000)
            .saturating_abs()
    }
}

/// The limits of a guarded mode, in mV / mA / mW.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_mv: i32,
    pub max_ma: Option<i32>,
    pub max_mw: Option<i32>,
    /// How long after a switch-on `max_ma` and `max_mw` are not judged, us.
    pub trip_delay_us: u32,
}

impl Limits {
    /// The limits of `mode`, `None` for `ForceOff`. A limit that isn't a positive number we can read, or a mode
    /// from a newer host, is [`ModeError::Invalid`].
    pub fn from_mode(mode: &VbusMode) -> Result<Option<Limits>, ModeError> {
        let positive = |v: Option<i32>| v.filter(|v| *v > 0).ok_or(ModeError::Invalid);
        let max_mv = |v: &Volt| {
            let mv = positive(milli(v.prefix, &v.value))?;
            if mv > MAX_LIMIT_MV {
                Err(ModeError::VoltageAbove)
            } else {
                Ok(mv)
            }
        };
        match mode {
            VbusMode::ForceOff => Ok(None),
            VbusMode::ForceOn { max_voltage } => Ok(Some(Limits {
                max_mv: max_mv(max_voltage)?,
                max_ma: None,
                max_mw: None,
                trip_delay_us: 0,
            })),
            VbusMode::Auto {
                max_voltage,
                max_current,
                max_power,
                trip_delay,
            } => {
                // the current is checked first, as the mock does
                let max_ma = positive(milli(max_current.prefix, &max_current.value))?;
                if max_ma > MAX_CURRENT_MA {
                    return Err(ModeError::CurrentAbove);
                }
                Ok(Some(Limits {
                    max_mv: max_mv(max_voltage)?,
                    max_ma: Some(max_ma),
                    max_mw: Some(positive(milli(max_power.prefix, &max_power.value))?),
                    trip_delay_us: trip_delay::delay_us(trip_delay.value)
                        .ok_or(ModeError::TripDelayAbove)?,
                }))
            }
            #[allow(unreachable_patterns)] // future variants in the borrowed type
            _ => Err(ModeError::Invalid),
        }
    }

    /// The first limit `s` is over: voltage, then current, then power.
    pub fn check(&self, s: Sample) -> Option<GuardTrip> {
        if s.vbus_mv > self.max_mv {
            Some(GuardTrip::OverVoltage)
        } else if self
            .max_ma
            .is_some_and(|max| s.current_ma.saturating_abs() > max)
        {
            Some(GuardTrip::OverCurrent)
        } else if self.max_mw.is_some_and(|max| s.power_mw() > max) {
            Some(GuardTrip::OverPower)
        } else {
            None
        }
    }

    /// The limits an ADC update is judged by that began `on_us` after the switch-on: the voltage alone before
    /// [`Limits::trip_delay_us`] is over. The power waits with the current, as hosts set `max_power` to `max_voltage`
    /// x `max_current`.
    pub fn after_on(self, on_us: u32) -> Self {
        if on_us >= self.trip_delay_us {
            return self;
        }
        Limits {
            max_ma: None,
            max_mw: None,
            ..self
        }
    }
}

/// The highest `max_voltage` a mode takes: what a USB-C source gives (PD EPR stops at 48 V, the dongle at 21 V).
pub const MAX_LIMIT_MV: i32 = 21_000;

/// The highest `max_current` of an `Auto` mode in mA: the dongle's 3 A rating with a margin (FW-90). Plug VBUS switch
/// U601 limits only device-to-computer current in hardware (about 6.2 A), so the guard keeps this one. The mock uses
/// the same constant.
pub const MAX_CURRENT_MA: i32 = 3_300;

/// The hardware cut's range and default, mA: the current from the computer to the device at which the comparator opens
/// U601 (`fw/portwright/src/pwr_cut.rs`, FW-76). The range starts above [`MAX_CURRENT_MA`], so the guard acts first on
/// a slow rise, and ends below the current sense's 6.6 A full scale. The default lets a device with 10 uF be plugged
/// into live VBUS at 20 V.
pub const CUT_CURRENT_MIN_MA: i32 = 3_600;
/// See [`CUT_CURRENT_MIN_MA`].
pub const CUT_CURRENT_MAX_MA: i32 = 6_000;
/// See [`CUT_CURRENT_MIN_MA`].
pub const CUT_CURRENT_DEFAULT_MA: i32 = 5_000;

/// `device.settings.plug_vbus_cut_current` in mA, `None` outside its range or not a number we read.
pub fn cut_current_ma(a: &ww_si::Ampere) -> Option<i32> {
    milli(a.prefix, &a.value).filter(|ma| (CUT_CURRENT_MIN_MA..=CUT_CURRENT_MAX_MA).contains(ma))
}

/// The answer to a cut current outside its range.
pub fn cut_current_error() -> portwright_api::PowerError {
    let ma = |v| ww_si::Ampere::new(Prefix::Milli, NumericValue::I32(v));
    portwright_api::PowerError::CutCurrentRange {
        min: ma(CUT_CURRENT_MIN_MA),
        max: ma(CUT_CURRENT_MAX_MA),
    }
}

/// The DAC code (12 bit) of the comparator's threshold: the current sense output is VDDA / 2 at 0 A and falls 1 mV per
/// 4 mA to the device (5 mOhm x 50). Ratiometric at 0 A; the slope takes VDDA as 3.3 V, so a supply 3 % off moves the
/// threshold by 3 %. A current outside the range takes the nearest one in it.
pub const fn cut_threshold_code(ma: i32) -> u16 {
    let ma = if ma < CUT_CURRENT_MIN_MA {
        CUT_CURRENT_MIN_MA
    } else if ma > CUT_CURRENT_MAX_MA {
        CUT_CURRENT_MAX_MA
    } else {
        ma
    };
    // 558..=930 codes below half scale: fits u16
    (2048 - ma * 4096 / (4 * 3300)) as u16
}

/// Why a mode (or the end of a cycle) didn't switch on. Voltages are `u16`: a refusal waits in the queue of
/// `inputs.events` too ([`crate::shortcut::Refused`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeError {
    /// A limit isn't a positive number in a unit we read, or the mode is unknown.
    Invalid,
    /// `max_voltage` is above [`MAX_LIMIT_MV`].
    VoltageAbove,
    /// An `Auto` `max_current` is above [`MAX_CURRENT_MA`].
    CurrentAbove,
    /// An `Auto` `trip_delay` is above [`trip_delay::MAX_TRIP_DELAY_MS`].
    TripDelayAbove,
    /// VBUS is already over the mode's `max_voltage`.
    OverVoltage { measured_mv: u16 },
    /// No measurement yet (ADC starting or switching channels): a guarded mode can't be checked.
    NoMeasurement,
    /// `Auto` on a switch whose current isn't measured (the header's VBUS_SW bypasses the shunt).
    CurrentNotMeasured,
    /// The board runs from the plug as a sink ([`Switch::set_dut_supplies`]).
    DutSupplies,
    /// The PD sink on the plug has a charger's VBUS there, or waits for it ([`Switch::set_pd_sink`]).
    PdSink,
    /// Plug VBUS is above the receptacle's ([`Switch::block_reverse`]).
    ReversePower { plug_mv: u16, vbus_mv: u16 },
}

/// Why a cycle didn't start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CycleError {
    /// The mode is `ForceOff`: there is nothing to return to.
    WrongState,
    /// Another cycle is running.
    Busy,
    /// The off time is out of its range.
    Invalid,
    /// `after` is out of its range, 0 to [`AFTER_US_MAX`].
    InvalidAfter,
    /// As [`ModeError::DutSupplies`].
    DutSupplies,
    /// As [`ModeError::PdSink`].
    PdSink,
}

/// How the API answers a refused mode or cycle.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The item's own error.
    Power(PowerError),
    /// `CommonError::Refused` with this cause.
    Refused(Cause),
}

impl From<ModeError> for Refusal {
    fn from(e: ModeError) -> Self {
        Self::Power(match e {
            ModeError::Invalid | ModeError::TripDelayAbove => PowerError::InvalidMode,
            ModeError::VoltageAbove => PowerError::VoltageAbove {
                max: volt(MAX_LIMIT_MV),
            },
            ModeError::CurrentAbove => PowerError::CurrentAbove {
                max: ww_si::Ampere::new(Prefix::Milli, NumericValue::I32(MAX_CURRENT_MA)),
            },
            ModeError::OverVoltage { measured_mv } => PowerError::OverVoltage {
                measured: volt(measured_mv.into()),
            },
            ModeError::NoMeasurement => PowerError::NoMeasurement,
            ModeError::CurrentNotMeasured => PowerError::CurrentNotMeasured,
            ModeError::DutSupplies => return Self::Refused(Cause::PlugVbus),
            ModeError::PdSink => return Self::Refused(Cause::PdSink),
            ModeError::ReversePower { plug_mv, vbus_mv } => PowerError::ReversePower {
                plug: volt(plug_mv.into()),
                receptacle: volt(vbus_mv.into()),
            },
        })
    }
}

/// The off times `vbus_cycle` and `usb_cycle` take, in µs.
pub const CYCLE_OFF_RANGE_US: (u32, u32) = (0, MAX_CYCLE_OFF_MS * 1000);
/// The off times `vbus_pulse` takes, in µs.
pub const PULSE_OFF_RANGE_US: (u32, u32) = (PULSE_OFF_US_MIN, PULSE_OFF_US_MAX);

/// A cycle that didn't start as the method's error; `off_range_us` is the off times the method takes
/// ([`CYCLE_OFF_RANGE_US`] or [`PULSE_OFF_RANGE_US`]).
pub fn cycle_error(e: CycleError, off_range_us: (u32, u32)) -> Refusal {
    Refusal::Power(match e {
        CycleError::WrongState => PowerError::ForceOff,
        CycleError::Busy => PowerError::CycleRunning,
        CycleError::Invalid => PowerError::OffRange {
            min: ww_si::Micros::new(off_range_us.0),
            max: ww_si::Micros::new(off_range_us.1),
        },
        CycleError::InvalidAfter => PowerError::AfterRange {
            max: ww_si::Micros::new(AFTER_US_MAX),
        },
        CycleError::DutSupplies => return Refusal::Refused(Cause::PlugVbus),
        CycleError::PdSink => return Refusal::Refused(Cause::PdSink),
    })
}

/// When the edges of a timed cycle (`vbus_cycle`, `vbus_pulse`) come: off `after_us` from the call, on again
/// `off_us` later. Both together stay far below the 32-bit microsecond timer's wrap (71 min).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timed {
    pub after_us: u32,
    pub off_us: u32,
}

impl Timed {
    /// The edges of `vbus_cycle`: an off time up to [`MAX_CYCLE_OFF_MS`] at millisecond resolution, `after` up to
    /// [`AFTER_US_MAX`].
    pub fn cycle(off: &Second, after: Option<&Second>) -> Result<Self, CycleError> {
        Ok(Timed {
            after_us: after_us(after)?,
            off_us: cycle_off_ms(off)? * 1000,
        })
    }

    /// The edges of `vbus_pulse`: an off time from [`PULSE_OFF_US_MIN`] to [`PULSE_OFF_US_MAX`], `after` up to
    /// [`AFTER_US_MAX`].
    pub fn pulse(off: &Second, after: Option<&Second>) -> Result<Self, CycleError> {
        let off_us = micro(off.prefix, &off.value)
            .filter(|us| (PULSE_OFF_US_MIN..=PULSE_OFF_US_MAX).contains(us))
            .ok_or(CycleError::Invalid)?;
        Ok(Timed {
            after_us: after_us(after)?,
            off_us,
        })
    }
}

/// The delay of a timed cycle's off edge: none, or a non-negative time up to [`AFTER_US_MAX`].
fn after_us(after: Option<&Second>) -> Result<u32, CycleError> {
    match after {
        None => Ok(0),
        Some(a) => micro(a.prefix, &a.value)
            .filter(|us| *us <= AFTER_US_MAX)
            .ok_or(CycleError::InvalidAfter),
    }
}

/// ADC updates after the off edge of a cycle before its end may switch on: the first can hold sequences from before
/// the edge, the second is measured with the switch off from its first sequence on. An update is longer than
/// [`VBUS_HOLD_US`], so a device that supplies VBUS shows in it.
const CYCLE_UPDATES: u8 = 2;

/// One VBUS switch: mode, state, guard.
#[derive(Clone, Debug)]
pub struct Switch {
    mode: VbusMode,
    limits: Option<Limits>,
    state: VbusState,
    /// The time since the last switch-on, for [`Limits::trip_delay_us`].
    switch_on: SwitchOn,
    fault_samples: u8,
    cycling: bool,
    /// ADC updates since the off edge of the last cycle ([`Switch::cycle_ready`]).
    off_updates: u8,
    /// Bumped by every mode write: a cycle that ends after one doesn't override it.
    generation: u32,
    /// Whether [`Sample::current_ma`] is this switch's current; `Auto` is refused when it isn't.
    current_measured: bool,
    /// Whether a new level of the receptacle VBUS cuts the switch ([`Switch::cut_on_new_level`]).
    watch_level: bool,
    /// Receptacle VBUS when the mode switched on, mV.
    on_level_mv: i32,
    /// Whether a plug VBUS above the receptacle's cuts the switch ([`Switch::block_reverse`]).
    watch_reverse: bool,
    /// The device on the plug supplies the board ([`Switch::set_dut_supplies`]).
    dut_supplies: bool,
    /// The PD sink on the plug holds the switch open ([`Switch::set_pd_sink`]).
    pd_sink: bool,
}

/// Receptacle VBUS this far from its level at switch-on is another PD contract, mV: fixed PDOs are at least 3 V apart
/// (9 V and 12 V), and a 5 V port stays within 4.0 to 5.5 V under load.
pub const NEW_LEVEL_MV: i32 = 2_000;

impl Switch {
    /// `ForceOff` and off, the boot state (hw_b153a.md §14). `current_measured`: whether the samples' current is
    /// this switch's (plug: yes, header: no).
    pub const fn new(current_measured: bool) -> Self {
        Switch {
            mode: VbusMode::ForceOff,
            limits: None,
            state: VbusState::Off,
            switch_on: SwitchOn::at(0),
            fault_samples: 0,
            cycling: false,
            off_updates: 0,
            generation: 0,
            current_measured,
            watch_level: false,
            on_level_mv: 0,
            watch_reverse: false,
            dut_supplies: false,
            pd_sink: false,
        }
    }

    /// Also cuts the switch when the receptacle VBUS moves more than [`NEW_LEVEL_MV`] from its level at switch-on
    /// (FW-77): a new PD contract must not reach what is wired to the header, even within `max_voltage`.
    pub const fn cut_on_new_level(mut self) -> Self {
        self.watch_level = true;
        self
    }

    /// Also refuses to switch on, and cuts the switch, while plug VBUS is above the receptacle's (FW-112): U601 blocks
    /// that direction only while it is off. For the plug's switch; the header's takes VBUS before U601.
    pub const fn block_reverse(mut self) -> Self {
        self.watch_reverse = true;
        self
    }

    pub fn mode(&self) -> &VbusMode {
        &self.mode
    }

    pub fn state(&self) -> VbusState {
        self.state
    }

    /// Whether the enable pin is to be high.
    pub fn enabled(&self) -> bool {
        self.state == VbusState::On
    }

    pub fn cycling(&self) -> bool {
        self.cycling
    }

    /// Whether the board is a sink on this switch's connector ([`crate::plug_sink::Role::Sink`]). While it is, nothing
    /// switches on: not a mode write, a cycle or the end of one. `ForceOff` is still taken.
    pub fn set_dut_supplies(&mut self, dut_supplies: bool) {
        self.dut_supplies = dut_supplies;
    }

    /// Whether the PD sink on the plug holds the switch open ([`crate::pd::session`]): nothing switches on, as with
    /// [`Switch::set_dut_supplies`].
    pub fn set_pd_sink(&mut self, pd_sink: bool) {
        self.pd_sink = pd_sink;
    }

    /// Sets `mode`. A guarded mode switches on when `sample` is under its `max_voltage`, else nothing changes.
    /// Any write re-arms a tripped or faulted switch (the enable pin went low when it tripped, so U601 sees the
    /// EN toggle it needs to leave its latch) and ends a running cycle. `now_us` is a free-running counter, the same
    /// one for every call; a write while the switch is on does not start the trip delay again.
    pub fn set_mode(
        &mut self,
        mode: VbusMode,
        sample: Option<Sample>,
        now_us: u32,
    ) -> Result<(), ModeError> {
        let limits = Limits::from_mode(&mode)?;
        if !self.current_measured && matches!(mode, VbusMode::Auto { .. }) {
            return Err(ModeError::CurrentNotMeasured);
        }
        if let Some(limits) = limits {
            if self.dut_supplies {
                return Err(ModeError::DutSupplies);
            }
            if self.pd_sink {
                return Err(ModeError::PdSink);
            }
            let s = sample.ok_or(ModeError::NoMeasurement)?;
            if s.above_rating {
                return Err(ModeError::OverVoltage {
                    measured_mv: mv_u16(s.vbus_mv.max(s.plug_mv)),
                });
            }
            if self.watch_reverse
                && let Some(PlugAbove { plug_mv, vbus_mv }) = s.plug_above
            {
                return Err(ModeError::ReversePower {
                    plug_mv: mv_u16(plug_mv),
                    vbus_mv: mv_u16(vbus_mv),
                });
            }
            if s.vbus_mv > limits.max_mv {
                return Err(ModeError::OverVoltage {
                    measured_mv: mv_u16(s.vbus_mv),
                });
            }
            self.on_level_mv = s.vbus_mv;
        }
        if !self.enabled() {
            self.switch_on = SwitchOn::at(now_us);
        }
        self.mode = mode;
        self.limits = limits;
        self.state = if limits.is_some() {
            VbusState::On
        } else {
            VbusState::Off
        };
        self.fault_samples = 0;
        self.cycling = false;
        self.generation = self.generation.wrapping_add(1);
        Ok(())
    }

    /// One ADC update: `sample` (`None` while the ADC restarts) and the switch's fault input (`true` = FLTB low;
    /// always `false` for a switch without one) at `now_us` ([`Switch::set_mode`]). Returns whether the state changed.
    pub fn on_sample(&mut self, sample: Option<Sample>, fault: bool, now_us: u32) -> bool {
        if self.state != VbusState::On {
            self.fault_samples = 0;
            if sample.is_some() {
                self.off_updates = self.off_updates.saturating_add(1);
            }
            return false;
        }
        let on_us = self.switch_on.update(now_us);
        if fault {
            self.fault_samples = self.fault_samples.saturating_add(1);
            if self.fault_samples >= FAULT_SAMPLES {
                self.state = VbusState::Fault;
                return true;
            }
        } else {
            self.fault_samples = 0;
        }
        if sample.is_some_and(|s| s.above_rating) {
            self.latch(VbusState::Tripped(GuardTrip::VbusAboveRating));
            return true;
        }
        if self.watch_reverse && sample.is_some_and(|s| s.plug_above.is_some()) {
            self.latch(VbusState::Tripped(GuardTrip::ReversePower));
            return true;
        }
        if let (Some(limits), Some(s)) = (self.limits, sample)
            && let Some(trip) = limits.after_on(on_us).check(s)
        {
            self.state = VbusState::Tripped(trip);
            return true;
        }
        if self.watch_level
            && sample.is_some_and(|s| (s.vbus_mv - self.on_level_mv).abs() > NEW_LEVEL_MV)
        {
            self.latch(VbusState::Tripped(GuardTrip::VbusChanged));
            return true;
        }
        false
    }

    /// Off with a fault at once, until the next mode write: the firmware lost its hold on the enable pin, or a
    /// debugger halted the core. Ends a waiting cycle too. Returns whether the switch was on; a tripped or
    /// switched-off one keeps its state.
    pub fn cut_by_fault(&mut self) -> bool {
        let was_on = self.enabled();
        if was_on {
            self.latch(VbusState::Fault);
        }
        was_on
    }

    /// The comparator opened the switch (FW-76): latched as `Tripped(HardwareOverCurrent)`. `false` when the switch was
    /// not on; nothing changes then.
    pub fn hardware_cut(&mut self) -> bool {
        if self.state != VbusState::On {
            return false;
        }
        self.latch(VbusState::Tripped(GuardTrip::HardwareOverCurrent));
        true
    }

    /// The time of `plug.vbus_off_after` ran out (API-89): `ForceOff` as a mode write sets it, which ends a cycle too, with
    /// the state `TimeUp`. A fault or a trip keeps its state, as it says why the switch is off already.
    pub fn time_up(&mut self) {
        self.mode = VbusMode::ForceOff;
        self.limits = None;
        self.latch(match self.state {
            latched @ (VbusState::Fault | VbusState::Tripped(_)) => latched,
            _ => VbusState::TimeUp,
        });
    }

    /// Off as `state` until the next mode write: ends a waiting cycle too, so its end does not switch VBUS on again.
    fn latch(&mut self, state: VbusState) {
        self.state = state;
        self.fault_samples = 0;
        self.cycling = false;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Starts a cycle: off now, back to the mode with [`Switch::cycle_end`] after `off`. Returns the off time in
    /// ms and a token for `cycle_end`.
    pub fn cycle_start(&mut self, off: &Second) -> Result<(u32, u32), CycleError> {
        let off_ms = cycle_off_ms(off)?;
        let token = self.cycle_arm()?;
        self.cycle_off(token);
        Ok((off_ms, token))
    }

    /// Arms a timed cycle: the switch counts as cycling from now on (another cycle is `Busy`, a mode write ends it)
    /// and stays as it is until [`Switch::cycle_off`]. Returns the token for `cycle_off` and `cycle_end`.
    pub fn cycle_arm(&mut self) -> Result<u32, CycleError> {
        if self.dut_supplies {
            return Err(CycleError::DutSupplies);
        }
        if self.pd_sink {
            return Err(CycleError::PdSink);
        }
        if self.cycling {
            return Err(CycleError::Busy);
        }
        if self.limits.is_none() {
            return Err(CycleError::WrongState);
        }
        self.cycling = true;
        Ok(self.generation)
    }

    /// The off edge of the cycle armed with `token`: off, also from a trip or a fault, which the end of the cycle
    /// then re-arms. `false` when a mode write ended the cycle meanwhile; nothing changes then.
    pub fn cycle_off(&mut self, token: u32) -> bool {
        if token != self.generation || !self.cycling {
            return false;
        }
        self.state = VbusState::Off;
        self.fault_samples = 0;
        self.off_updates = 0;
        true
    }

    /// Whether the guard has seen the switch off long enough to end the cycle started with `token`: a device that
    /// began to supply VBUS in the off time shows only in an update measured after the off edge. Also `true` when a
    /// mode write ended the cycle: there is nothing to wait for.
    pub fn cycle_ready(&self, token: u32) -> bool {
        token != self.generation || !self.cycling || self.off_updates >= CYCLE_UPDATES
    }

    /// Ends the cycle started with `token`: back to the mode, through the guard as a mode write is. When the mode
    /// was written meanwhile, that write stands and the state is returned as it is. Over voltage leaves the switch
    /// `Tripped(OverVoltage)`, or `Tripped(VbusAboveRating)` above what the board stands; a plug VBUS above the
    /// receptacle's leaves it `Tripped(ReversePower)`. The trip delay starts at `now_us`.
    pub fn cycle_end(
        &mut self,
        token: u32,
        sample: Option<Sample>,
        now_us: u32,
    ) -> Result<VbusState, ModeError> {
        if token != self.generation || !self.cycling {
            return Ok(self.state);
        }
        self.cycling = false;
        match self.set_mode(self.mode.clone(), sample, now_us) {
            Ok(()) => Ok(self.state),
            Err(e) => {
                let trip = match e {
                    ModeError::OverVoltage { .. } if sample.is_some_and(|s| s.above_rating) => {
                        Some(GuardTrip::VbusAboveRating)
                    }
                    ModeError::OverVoltage { .. } => Some(GuardTrip::OverVoltage),
                    ModeError::ReversePower { .. } => Some(GuardTrip::ReversePower),
                    _ => None,
                };
                if let Some(trip) = trip {
                    self.state = VbusState::Tripped(trip);
                }
                Err(e)
            }
        }
    }
}

/// A cycle's off time in ms: a non-negative time up to [`MAX_CYCLE_OFF_MS`].
pub fn cycle_off_ms(off: &Second) -> Result<u32, CycleError> {
    milli(off.prefix, &off.value)
        .and_then(|ms| u32::try_from(ms).ok())
        .filter(|ms| *ms <= MAX_CYCLE_OFF_MS)
        .ok_or(CycleError::Invalid)
}

/// The plug's data switch: the path a host set, and the off time of a USB cycle. The firmware drives
/// DATA_CUT from [`DataSwitch::path`] after every call.
#[derive(Clone, Debug)]
pub struct DataSwitch {
    path: DataPath,
    cycling: bool,
    /// Bumped by every write and cycle start: a cycle that ends after a write leaves the write standing.
    generation: u32,
}

impl Default for DataSwitch {
    fn default() -> Self {
        Self::new()
    }
}

impl DataSwitch {
    /// Connected, the boot state (R702 pulls DATA_CUT low).
    pub const fn new() -> Self {
        DataSwitch {
            path: DataPath::Connected,
            cycling: false,
            generation: 0,
        }
    }

    pub fn path(&self) -> DataPath {
        self.path
    }

    pub fn cycling(&self) -> bool {
        self.cycling
    }

    /// A host write: it stands, and ends the data part of a running cycle.
    pub fn set(&mut self, path: DataPath) {
        self.path = path;
        self.cycling = false;
        self.generation = self.generation.wrapping_add(1);
    }

    /// Cuts data for a cycle; returns the token for [`DataSwitch::cycle_end`].
    fn cycle_start(&mut self) -> u32 {
        self.set(DataPath::Cut);
        self.cycling = true;
        self.generation
    }

    /// Ends the cycle started with `token`: data connected, unless a write came meanwhile.
    pub fn cycle_end(&mut self, token: u32) -> DataPath {
        if self.cycling && token == self.generation {
            self.path = DataPath::Connected;
            self.cycling = false;
        }
        self.path
    }
}

/// What [`usb_cycle_start`] started: the off time and the tokens that end it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsbCycle {
    pub off_ms: u32,
    /// For [`DataSwitch::cycle_end`].
    pub data: u32,
    /// For [`Switch::cycle_end`] when plug VBUS went off too.
    pub vbus: Option<u32>,
}

/// Starts `plug.usb_cycle`: data cut and, with `with_vbus`, plug VBUS off. Refused while either switch cycles, so
/// only one cycle runs at a time; nothing changes when it is refused.
pub fn usb_cycle_start(
    data: &mut DataSwitch,
    plug: &mut Switch,
    off: &Second,
    with_vbus: bool,
) -> Result<UsbCycle, CycleError> {
    let off_ms = cycle_off_ms(off)?;
    if data.cycling() || plug.cycling() {
        return Err(CycleError::Busy);
    }
    let vbus = if with_vbus {
        Some(plug.cycle_start(off)?.1)
    } else {
        None
    };
    Ok(UsbCycle {
        off_ms,
        data: data.cycle_start(),
        vbus,
    })
}

/// `value` x 10^prefix in thousandths of the unit (mV, mA, mW, ms), integer maths only; `None` for a number type
/// or prefix it doesn't read, or when it doesn't fit in `i32`.
pub fn milli(prefix: Prefix, value: &NumericValue) -> Option<i32> {
    let v: i32 = match *value {
        NumericValue::U8(v) => v as i32,
        NumericValue::U16(v) => v as i32,
        NumericValue::U32(v) => i32::try_from(v).ok()?,
        NumericValue::I32(v) => v,
        #[allow(unreachable_patterns)] // more number types on the host
        _ => return None,
    };
    match prefix {
        Prefix::Kilo => v.checked_mul(1_000_000),
        Prefix::Unit => v.checked_mul(1000),
        Prefix::Deci => v.checked_mul(100),
        Prefix::Centi => v.checked_mul(10),
        Prefix::Milli => Some(v),
        Prefix::Micro => Some(v / 1000),
        _ => None,
    }
}

/// `value` x 10^prefix in microseconds, integer maths only; `None` for a negative value, a number type or prefix it
/// doesn't read, or when it doesn't fit in `u32` (71 min).
pub fn micro(prefix: Prefix, value: &NumericValue) -> Option<u32> {
    let v: u32 = match *value {
        NumericValue::U8(v) => v.into(),
        NumericValue::U16(v) => v.into(),
        NumericValue::U32(v) => v,
        NumericValue::I32(v) => u32::try_from(v).ok()?,
        #[allow(unreachable_patterns)] // more number types on the host
        _ => return None,
    };
    match prefix {
        Prefix::Unit => v.checked_mul(1_000_000),
        Prefix::Deci => v.checked_mul(100_000),
        Prefix::Centi => v.checked_mul(10_000),
        Prefix::Milli => v.checked_mul(1000),
        Prefix::Micro => Some(v),
        _ => None,
    }
}

/// `us` as a [`Second`] in microseconds, for answers.
pub fn second_us(us: u32) -> Second {
    Second::new(Prefix::Micro, NumericValue::U32(us))
}

/// `mv` as a [`Volt`] in mV, for answers.
pub const fn volt(mv: i32) -> Volt {
    Volt::from_parts(Prefix::Milli, NumericValue::I32(mv))
}

/// A measured voltage as [`ModeError`] keeps it: the ADC reads 0 to about 26 V.
pub fn mv_u16(mv: i32) -> u16 {
    mv.clamp(0, i32::from(u16::MAX)) as u16
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pd::session::{Plug, Session};
    use crate::plug_sink::Role;
    use portwright_api::PdCapsError;
    use ww_si::{Ampere, Watt};

    fn force_on(mv: i32) -> VbusMode {
        VbusMode::ForceOn {
            max_voltage: volt(mv),
        }
    }

    fn auto(mv: i32, ma: i32, mw: i32) -> VbusMode {
        VbusMode::Auto {
            max_voltage: volt(mv),
            max_current: Ampere::new(Prefix::Milli, NumericValue::I32(ma)),
            max_power: Watt::new(Prefix::Milli, NumericValue::I32(mw)),
            trip_delay: ww_si::Millis::new(0),
        }
    }

    fn s(mv: i32, ma: i32) -> Option<Sample> {
        Some(Sample {
            vbus_mv: mv,
            current_ma: ma,
            plug_mv: mv,
            above_rating: false,
            plug_above: None,
        })
    }

    /// The device on the plug held VBUS above the receptacle's.
    fn reverse(mv: i32, plug_mv: i32) -> Option<Sample> {
        Some(Sample {
            vbus_mv: mv,
            current_ma: 0,
            plug_mv,
            above_rating: false,
            plug_above: Some(PlugAbove {
                plug_mv,
                vbus_mv: mv,
            }),
        })
    }

    /// Either VBUS held above the rating.
    fn above_rating(mv: i32, plug_mv: i32) -> Option<Sample> {
        Some(Sample {
            vbus_mv: mv,
            current_ma: 0,
            plug_mv,
            above_rating: true,
            plug_above: None,
        })
    }

    #[test]
    fn rating_in_adc_codes() {
        // 22 V through 10K / 1K62 is 3.067 V
        assert_eq!(divider_code_x16(22_000, 3_300, 10_000, 1_620), 60_893);
        // a lower VDDA: the pin is past full scale, no code is above it
        assert!(divider_code_x16(22_000, 3_000, 10_000, 1_620) > 65_520);
        assert!(divider_code_x16(22_000, 0, 10_000, 1_620) > 65_520);
    }

    /// Feeds the sequences of one update, above the limit or below. Returns the number of the newest one that cuts.
    fn held(w: &mut HoldWatch, above: &[bool], us: u32) -> Option<usize> {
        let sides = above.iter().enumerate().map(|(i, above)| match above {
            true => Side::Above(i),
            false => Side::Below,
        });
        sides.filter_map(|side| w.see(side, us)).last()
    }

    #[test]
    fn hold_watch_needs_a_run() {
        let mut w = HoldWatch::new();
        let mut update = |above: &[bool], us| held(&mut w, above, us);
        // 4 sequences of 714 us are 2.9 ms, the 5th passes 3 ms
        assert_eq!(update(&[true; 4], 714), None, "2.9 ms");
        assert_eq!(
            update(&[true, false], 714),
            Some(0),
            "on from the last update"
        );
        assert_eq!(update(&[true; 4], 714), None, "the gap started it over");
        assert_eq!(
            update(&[false, true, true, false], 714),
            None,
            "a short run"
        );
        // a longer sequence needs fewer of them, and the newest one of the run counts
        assert_eq!(
            update(&[true, true, true, true, false], 1082),
            Some(3),
            "the last one above"
        );
    }

    #[test]
    fn hold_watch_counts_an_unclear_sequence_but_does_not_cut_on_it() {
        let mut w = HoldWatch::new();
        for _ in 0..10 {
            assert_eq!(w.see(Side::<()>::Unclear, 714), None, "never by itself");
        }
        assert_eq!(w.see(Side::Above(()), 714), Some(()), "the run went on");
        assert_eq!(w.see(Side::<()>::Below, 714), None);
        for _ in 0..4 {
            assert_eq!(w.see(Side::Above(()), 714), None, "2.9 ms at most");
        }
        assert_eq!(w.see(Side::Above(()), 714), Some(()));
    }

    #[test]
    fn halt_watch_sees_the_stopped_counter() {
        let mut w = HaltWatch::new();
        assert!(!w.update(40_000, 100), "the first look has no reference");
        assert!(!w.update(54_000, 14_100), "both ran 14 ms");
        assert!(!w.update(2_465, 28_100), "the wrap, 1 us of phase");
        assert!(!w.update(2_465, 28_101), "and back");
        assert!(w.update(17_465, 42_100), "1 ms more on the running one");
        assert!(!w.update(31_465, 56_100), "told once");
        // a halt of 65 ms: the counters are 536 us apart the other way round
        assert!(w.update(30_929, 56_100), "a long halt");
        assert!(
            !w.update(30_929, 56_100),
            "a multiple of 65.536 ms does not show"
        );
    }

    #[test]
    fn above_the_rating_cuts_any_switch() {
        for measured in [true, false] {
            let mut sw = Switch::new(measured);
            sw.set_mode(force_on(21_000), s(20_000, 0), 0).unwrap();
            assert!(sw.on_sample(above_rating(20_000, 22_500), false, 0));
            assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::VbusAboveRating));
            // latched, and a mode write is refused while it lasts, also with the receptacle under the limit
            assert!(!sw.on_sample(s(20_000, 0), false, 0));
            assert_eq!(
                sw.set_mode(force_on(21_000), above_rating(20_000, 22_500), 0),
                Err(ModeError::OverVoltage {
                    measured_mv: 22_500,
                })
            );
            assert!(!sw.enabled());
            sw.set_mode(force_on(21_000), s(20_000, 0), 0).unwrap();
            assert!(sw.enabled());
        }
    }

    #[test]
    fn above_the_rating_ends_a_waiting_cycle() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(21_000), s(20_000, 0), 0).unwrap();
        let token = sw.cycle_arm().unwrap();
        assert!(sw.on_sample(above_rating(22_500, 22_500), false, 0));
        assert!(!sw.cycle_off(token));
        let tripped = VbusState::Tripped(GuardTrip::VbusAboveRating);
        assert_eq!(sw.cycle_end(token, s(5000, 0), 0), Ok(tripped));
        assert!(!sw.enabled(), "nothing switches it on again");
    }

    #[test]
    fn above_the_rating_at_the_end_of_a_cycle() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(21_000), s(20_000, 0), 0).unwrap();
        let (_, token) = sw.cycle_start(&us(1000)).unwrap();
        assert!(sw.cycle_end(token, above_rating(5000, 22_500), 0).is_err());
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::VbusAboveRating));
    }

    #[test]
    fn reverse_margin_range() {
        // two dividers of 1 % resistors at the rating: 0.99 x 1.62 k over 1.01 x 10 k against the opposite corner
        let (low, high) = (0.99 * 1.62 / 10.1, 1.01 * 1.62 / 9.9);
        let (low, high): (f64, f64) = (low / (1.0 + low), high / (1.0 + high));
        let mismatch_mv = f64::from(RATING_MV) * (high / low - 1.0);
        assert!(
            mismatch_mv < f64::from(REVERSE_MARGIN_MIN_MV),
            "{mismatch_mv} mV"
        );
        for mv in [800, 1_000, 5_000] {
            assert_eq!(reverse_margin_mv(&volt(mv)), Some(mv));
        }
        for mv in [799, 5_001, 0, -1_000] {
            assert_eq!(reverse_margin_mv(&volt(mv)), None, "{mv} mV");
        }
    }

    #[test]
    fn plug_above_the_receptacle_in_adc_codes() {
        let code = |mv| divider_code_x16(mv, 3_300, 10_000, 1_620);
        let above =
            |plug, receptacle| plug_above_receptacle(code(plug), code(receptacle), code(1_000));
        assert!(!above(5_000, 5_000));
        assert!(!above(5_900, 5_000), "within the margin");
        assert!(above(6_100, 5_000));
        assert!(above(9_000, 5_000), "a 9 V source on the plug");
        assert!(above(5_000, 0), "no computer");
        assert!(!above(5_000, 20_000), "the usual direction");
        assert!(!plug_above_receptacle(u32::MAX, 1, u32::MAX), "saturates");
    }

    #[test]
    fn reverse_power_ignores_a_switch_on() {
        // 2 ms of U601's turn-on with the receptacle dipping under a charged plug: three base sequences
        let mut w = HoldWatch::new();
        let dip = [false, true, true, true, false, false];
        assert_eq!(held(&mut w, &dip, 714), None, "under 3 ms");
    }

    #[test]
    fn reverse_power_names_the_voltages_of_the_run() {
        let mut sw = Switch::new(true).block_reverse();
        // the plug's peak came after the receptacle's: 3.2 V apart in the run, 4 V between the peaks
        let sample = Sample {
            vbus_mv: 5_800,
            current_ma: 0,
            plug_mv: 9_000,
            above_rating: false,
            plug_above: Some(PlugAbove {
                plug_mv: 8_200,
                vbus_mv: 5_000,
            }),
        };
        assert_eq!(
            sw.set_mode(force_on(21_000), Some(sample), 0),
            Err(ModeError::ReversePower {
                plug_mv: 8_200,
                vbus_mv: 5_000,
            }),
            "not the peaks"
        );
    }

    #[test]
    fn a_cycle_ends_on_updates_after_its_off_edge() {
        let mut sw = Switch::new(true).block_reverse();
        sw.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        let token = sw.cycle_arm().unwrap();
        sw.on_sample(s(5_000, 0), false, 0);
        sw.on_sample(s(5_000, 0), false, 0);
        assert!(!sw.cycle_ready(token), "those were before the off edge");
        assert!(sw.cycle_off(token), "the off edge");
        sw.on_sample(s(5_000, 0), false, 0);
        assert!(!sw.cycle_ready(token), "this one spans the edge");
        sw.on_sample(None, false, 0);
        assert!(!sw.cycle_ready(token), "the ADC restarted: no update");
        sw.on_sample(reverse(5_000, 9_000), false, 0);
        assert!(sw.cycle_ready(token), "a whole update with the switch off");
        assert!(
            sw.cycle_end(token, reverse(5_000, 9_000), 0).is_err(),
            "the supply that came in the off time"
        );
        // the next cycle counts anew, and one that a mode write ended waits for nothing
        let token = sw.cycle_arm().unwrap();
        assert!(sw.cycle_off(token), "from the trip");
        assert!(!sw.cycle_ready(token), "counts from 0");
        sw.set_mode(VbusMode::ForceOff, None, 0).unwrap();
        assert!(sw.cycle_ready(token), "over");
    }

    #[test]
    fn a_fault_cut_ends_a_waiting_cycle() {
        let mut sw = Switch::new(true);
        assert!(!sw.cut_by_fault(), "off already");
        assert_eq!(sw.state(), VbusState::Off);
        sw.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        let token = sw.cycle_arm().unwrap();
        assert!(sw.cut_by_fault(), "was on");
        assert_eq!(sw.state(), VbusState::Fault);
        assert!(!sw.cycle_off(token), "the waiting cycle is over");
        assert_eq!(sw.cycle_end(token, s(5_000, 0), 0), Ok(VbusState::Fault));
        sw.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        assert!(sw.enabled(), "a mode write re-arms it");
    }

    #[test]
    fn reverse_power_refuses_a_mode_write() {
        let mut sw = Switch::new(true).block_reverse();
        let refused = Err(ModeError::ReversePower {
            plug_mv: 9_000,
            vbus_mv: 5_000,
        });
        for mode in [force_on(5_500), force_on(21_000), auto(5_500, 1_000, 5_000)] {
            assert_eq!(sw.set_mode(mode, reverse(5_000, 9_000), 0), refused);
        }
        assert_eq!(sw.mode(), &VbusMode::ForceOff, "nothing changed");
        assert_eq!(sw.state(), VbusState::Off);
        assert_eq!(
            sw.set_mode(VbusMode::ForceOff, reverse(5_000, 9_000), 0),
            Ok(()),
            "off is always taken"
        );
        sw.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        assert!(sw.enabled(), "the source is gone");
    }

    #[test]
    fn reverse_power_answer_names_both_voltages() {
        let e = ModeError::ReversePower {
            plug_mv: 9_000,
            vbus_mv: 5_000,
        };
        assert_eq!(
            Refusal::from(e),
            Refusal::Power(PowerError::ReversePower {
                plug: volt(9_000),
                receptacle: volt(5_000),
            })
        );
    }

    #[test]
    fn reverse_power_cuts_and_latches() {
        for mode in [force_on(21_000), auto(21_000, 3_000, 60_000)] {
            let mut sw = Switch::new(true).block_reverse();
            sw.set_mode(mode.clone(), s(5_000, 0), 0).unwrap();
            let token = sw.cycle_arm().unwrap();
            assert!(sw.on_sample(reverse(5_000, 9_000), false, 0));
            let cut = VbusState::Tripped(GuardTrip::ReversePower);
            assert_eq!(sw.state(), cut);
            assert!(!sw.enabled());
            assert!(!sw.cycle_off(token), "the waiting cycle is over");
            assert_eq!(sw.cycle_end(token, s(5_000, 0), 0), Ok(cut));
            assert!(!sw.on_sample(s(5_000, 0), false, 0), "latched");
            assert!(!sw.enabled());
            sw.set_mode(mode, s(5_000, 0), 0).unwrap();
            assert!(sw.enabled(), "a mode write switches on again");
        }
    }

    #[test]
    fn reverse_power_at_the_end_of_a_cycle() {
        // vbus_cycle and vbus_pulse
        let mut sw = Switch::new(true).block_reverse();
        sw.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        let token = sw.cycle_arm().unwrap();
        assert!(sw.cycle_off(token));
        assert!(
            !sw.on_sample(reverse(5_000, 9_000), false, 0),
            "off already"
        );
        assert_eq!(
            sw.cycle_end(token, reverse(5_000, 9_000), 0),
            Err(ModeError::ReversePower {
                plug_mv: 9_000,
                vbus_mv: 5_000,
            })
        );
        let cut = VbusState::Tripped(GuardTrip::ReversePower);
        assert_eq!(sw.state(), cut);
        // usb_cycle with VBUS: data connects again, VBUS stays off
        let mut data = DataSwitch::new();
        sw.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        let c = usb_cycle_start(&mut data, &mut sw, &ms(10), true).unwrap();
        let token = c.vbus.expect("VBUS cycles too");
        assert!(sw.cycle_end(token, reverse(5_000, 9_000), 0).is_err());
        assert_eq!(sw.state(), cut);
        assert_eq!(data.cycle_end(c.data), DataPath::Connected);
    }

    #[test]
    fn reverse_power_beside_the_other_guards() {
        let both = Sample {
            above_rating: true,
            ..reverse(5_000, 22_500).unwrap()
        };
        let mut sw = Switch::new(true).block_reverse();
        // a board that runs from the plug says so first (FW-102)
        sw.set_dut_supplies(true);
        assert_eq!(
            sw.set_mode(force_on(5_500), reverse(0, 5_000), 0),
            Err(ModeError::DutSupplies)
        );
        sw.set_dut_supplies(false);
        // too much for the board comes before the direction (FW-98)
        assert_eq!(
            sw.set_mode(force_on(5_500), Some(both), 0),
            Err(ModeError::OverVoltage {
                measured_mv: 22_500,
            })
        );
        sw.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        assert!(sw.on_sample(Some(both), false, 0));
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::VbusAboveRating));
        // the comparator's cut stays the reason (FW-76)
        sw.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        assert!(sw.hardware_cut());
        assert!(!sw.on_sample(reverse(5_000, 9_000), false, 0));
        assert_eq!(
            sw.state(),
            VbusState::Tripped(GuardTrip::HardwareOverCurrent)
        );
        assert!(
            sw.set_mode(force_on(5_500), reverse(5_000, 9_000), 0)
                .is_err(),
            "the next write is checked"
        );
        // the direction comes before the mode's limits
        sw.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        assert!(sw.on_sample(reverse(5_800, 9_000), false, 0));
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::ReversePower));
    }

    #[test]
    fn reverse_power_leaves_the_header_alone() {
        // VBUS_SW comes off the receptacle before U601; its own cut on a new level stays (FW-77)
        let mut header = Switch::new(false).cut_on_new_level();
        header
            .set_mode(force_on(21_000), reverse(5_000, 9_000), 0)
            .unwrap();
        assert!(!header.on_sample(reverse(5_000, 9_000), false, 0));
        assert!(header.enabled());
        assert!(header.on_sample(reverse(9_000, 12_000), false, 0));
        assert_eq!(header.state(), VbusState::Tripped(GuardTrip::VbusChanged));
    }

    #[test]
    fn cut_threshold_in_dac_codes() {
        // 5 A pulls the sense output 1.25 V below 1.65 V: 0.4 V
        assert_eq!(cut_threshold_code(5_000), 497);
        assert_eq!(cut_threshold_code(CUT_CURRENT_MIN_MA), 931);
        assert_eq!(cut_threshold_code(CUT_CURRENT_MAX_MA), 187);
        assert_eq!(cut_threshold_code(0), 931, "clamped to the range");
        assert_eq!(cut_threshold_code(i32::MAX), 187, "clamped to the range");
    }

    #[test]
    fn cut_current_range_is_above_the_guard() {
        const { assert!(CUT_CURRENT_MIN_MA > MAX_CURRENT_MA) };
        assert_eq!(cut_current_ma(&Ampere::milli(3_600)), Some(3_600));
        assert_eq!(cut_current_ma(&Ampere::milli(6_000)), Some(6_000));
        for ma in [3_599, 6_001, 0, -5_000] {
            assert_eq!(cut_current_ma(&Ampere::milli(ma)), None, "{ma} mA");
        }
    }

    #[test]
    fn hardware_cut_latches_until_a_mode_write() {
        let mut sw = Switch::new(true);
        assert!(!sw.hardware_cut(), "off: nothing to cut");
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        let token = sw.cycle_arm().unwrap();
        assert!(sw.hardware_cut());
        let cut = VbusState::Tripped(GuardTrip::HardwareOverCurrent);
        assert_eq!(sw.state(), cut);
        assert!(!sw.enabled());
        assert!(!sw.on_sample(s(5000, 0), false, 0));
        assert!(!sw.cycle_off(token), "the waiting cycle is over");
        assert_eq!(sw.cycle_end(token, s(5000, 0), 0), Ok(cut));
        assert!(!sw.enabled(), "a cycle's end does not switch on again");
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert!(sw.enabled());
    }

    #[test]
    fn a_new_vbus_level_cuts_the_header_only() {
        let mut header = Switch::new(false).cut_on_new_level();
        let mut plug = Switch::new(true);
        for sw in [&mut header, &mut plug] {
            sw.set_mode(force_on(21_000), s(9_000, 0), 0).unwrap();
            assert!(!sw.on_sample(s(8_300, 0), false, 0), "droop under load");
            assert!(!sw.on_sample(None, false, 0), "no sample, no level");
        }
        // 9 V to 12 V, the closest two fixed PDOs
        assert!(header.on_sample(s(12_000, 0), false, 0));
        assert_eq!(header.state(), VbusState::Tripped(GuardTrip::VbusChanged));
        assert!(!plug.on_sample(s(12_000, 0), false, 0));
        // the next mode write takes the new level, and a fall cuts too
        header.set_mode(force_on(21_000), s(12_000, 0), 0).unwrap();
        assert!(!header.on_sample(s(12_100, 0), false, 0));
        assert!(header.on_sample(s(5_000, 0), false, 0));
        // above the limit the limit is the reason
        header.set_mode(force_on(5_500), s(5_000, 0), 0).unwrap();
        assert!(header.on_sample(s(9_000, 0), false, 0));
        assert_eq!(header.state(), VbusState::Tripped(GuardTrip::OverVoltage));
    }

    #[test]
    fn milli_units() {
        assert_eq!(milli(Prefix::Unit, &NumericValue::U8(5)), Some(5000));
        assert_eq!(milli(Prefix::Milli, &NumericValue::I32(5500)), Some(5500));
        assert_eq!(
            milli(Prefix::Micro, &NumericValue::U32(1_500_000)),
            Some(1500)
        );
        assert_eq!(milli(Prefix::Deci, &NumericValue::U16(55)), Some(5500));
        assert_eq!(milli(Prefix::Mega, &NumericValue::U8(1)), None);
        assert_eq!(milli(Prefix::Unit, &NumericValue::U32(u32::MAX)), None);
        assert_eq!(milli(Prefix::Kilo, &NumericValue::I32(10_000)), None);
    }

    #[test]
    fn boots_off() {
        let sw = Switch::new(true);
        assert_eq!(sw.state(), VbusState::Off);
        assert!(!sw.enabled());
        assert_eq!(sw.mode(), &VbusMode::ForceOff);
    }

    #[test]
    fn time_up_switches_off_for_good() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5100, 0), 0).unwrap();
        sw.time_up();
        assert_eq!((sw.state(), sw.enabled()), (VbusState::TimeUp, false));
        assert_eq!(sw.mode(), &VbusMode::ForceOff);
        assert_eq!(sw.cycle_arm(), Err(CycleError::WrongState));
        sw.set_mode(force_on(5500), s(5100, 0), 0).unwrap();
        assert!(sw.enabled(), "a mode write switches on again");
    }

    #[test]
    fn time_up_ends_a_cycle_before_and_in_its_off_time() {
        for is_off in [false, true] {
            let mut sw = Switch::new(true);
            sw.set_mode(force_on(5500), s(5100, 0), 0).unwrap();
            let token = sw.cycle_arm().unwrap();
            if is_off {
                assert!(sw.cycle_off(token));
            }
            sw.time_up();
            assert!(!sw.cycling());
            assert!(!sw.cycle_off(token));
            assert_eq!(sw.cycle_end(token, s(5000, 0), 0), Ok(VbusState::TimeUp));
            assert!(!sw.enabled());
        }
    }

    #[test]
    fn time_up_keeps_the_reason_of_a_trip() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5100, 0), 0).unwrap();
        assert!(sw.hardware_cut());
        sw.time_up();
        let cut = VbusState::Tripped(GuardTrip::HardwareOverCurrent);
        assert_eq!((sw.state(), sw.mode()), (cut, &VbusMode::ForceOff));
    }

    #[test]
    fn force_on_under_the_limit() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5100, 0), 0).unwrap();
        assert!(sw.enabled());
        // current isn't guarded in ForceOn
        assert!(!sw.on_sample(s(5100, 6000), false, 0));
        assert!(sw.enabled());
    }

    #[test]
    fn refused_over_the_limit_changes_nothing() {
        let mut sw = Switch::new(true);
        assert_eq!(
            sw.set_mode(force_on(4000), s(5100, 0), 0),
            Err(ModeError::OverVoltage { measured_mv: 5100 })
        );
        assert_eq!(sw.state(), VbusState::Off);
        assert_eq!(sw.mode(), &VbusMode::ForceOff);
        assert_eq!(
            sw.set_mode(force_on(5500), None, 0),
            Err(ModeError::NoMeasurement)
        );
        // ForceOff needs no measurement
        sw.set_mode(VbusMode::ForceOff, None, 0).unwrap();
    }

    #[test]
    fn invalid_limits() {
        let mut sw = Switch::new(true);
        assert_eq!(
            sw.set_mode(force_on(0), s(5000, 0), 0),
            Err(ModeError::Invalid)
        );
        assert_eq!(
            sw.set_mode(auto(5500, -1, 1000), s(5000, 0), 0),
            Err(ModeError::Invalid)
        );
        let mega = VbusMode::ForceOn {
            max_voltage: Volt::new(Prefix::Mega, NumericValue::U8(1)),
        };
        assert_eq!(sw.set_mode(mega, s(5000, 0), 0), Err(ModeError::Invalid));
    }

    #[test]
    fn current_above_the_rating() {
        let mut sw = Switch::new(true);
        assert_eq!(sw.set_mode(auto(5500, 3300, 20_000), s(5000, 0), 0), Ok(()));
        assert_eq!(
            sw.set_mode(auto(5500, 3301, 20_000), s(5000, 0), 0),
            Err(ModeError::CurrentAbove)
        );
        // the current wins over a voltage above the limit, as in the mock
        assert_eq!(
            Limits::from_mode(&auto(30_000, 5000, 20_000)),
            Err(ModeError::CurrentAbove)
        );
        // ForceOn has no current limit
        assert_eq!(sw.set_mode(force_on(5500), s(5000, 0), 0), Ok(()));
        // the answer names the limit
        assert_eq!(
            Refusal::from(ModeError::CurrentAbove),
            Refusal::Power(PowerError::CurrentAbove {
                max: ww_si::Ampere::new(Prefix::Milli, NumericValue::I32(3300))
            })
        );
    }

    #[test]
    fn nothing_switches_on_while_the_dut_supplies() {
        let mut sw = Switch::new(true);
        let mut data = DataSwitch::new();
        sw.set_dut_supplies(true);
        // also without a measurement: the reason is the DUT
        assert_eq!(
            sw.set_mode(force_on(5500), None, 0),
            Err(ModeError::DutSupplies)
        );
        assert_eq!(
            sw.set_mode(auto(5500, 1000, 5000), s(5000, 0), 0),
            Err(ModeError::DutSupplies)
        );
        assert_eq!(sw.cycle_arm(), Err(CycleError::DutSupplies));
        assert_eq!(sw.cycle_start(&ms(100)), Err(CycleError::DutSupplies));
        assert_eq!(
            usb_cycle_start(&mut data, &mut sw, &ms(100), true),
            Err(CycleError::DutSupplies)
        );
        assert_eq!(data.path(), DataPath::Connected);
        assert!(!sw.enabled());
        assert_eq!(sw.set_mode(VbusMode::ForceOff, None, 0), Ok(()));
        // the answers name plug VBUS
        assert_eq!(
            Refusal::from(ModeError::DutSupplies),
            Refusal::Refused(Cause::PlugVbus)
        );
        assert_eq!(
            cycle_error(CycleError::DutSupplies, (0, 1)),
            Refusal::Refused(Cause::PlugVbus)
        );
        sw.set_dut_supplies(false);
        assert_eq!(sw.set_mode(force_on(5500), s(5000, 0), 0), Ok(()));
        assert!(sw.enabled());
    }

    #[test]
    fn nothing_switches_on_while_the_pd_sink_has_the_plug() {
        let mut sw = Switch::new(true);
        let mut data = DataSwitch::new();
        sw.set_pd_sink(true);
        // also without a measurement: the reason is the PD sink
        for sample in [None, s(5000, 0)] {
            assert_eq!(
                sw.set_mode(force_on(5500), sample, 0),
                Err(ModeError::PdSink)
            );
            assert_eq!(
                sw.set_mode(auto(5500, 1000, 5000), sample, 0),
                Err(ModeError::PdSink)
            );
        }
        // the cycle, the pulse and the button's cycle all arm here
        assert_eq!(sw.cycle_arm(), Err(CycleError::PdSink));
        assert_eq!(sw.cycle_start(&ms(100)), Err(CycleError::PdSink));
        assert!(!sw.enabled());
        assert_eq!(sw.set_mode(VbusMode::ForceOff, None, 0), Ok(()));
        // data alone may be cycled, with VBUS not
        assert_eq!(
            usb_cycle_start(&mut data, &mut sw, &ms(100), true),
            Err(CycleError::PdSink)
        );
        assert_eq!(data.path(), DataPath::Connected);
        assert!(usb_cycle_start(&mut data, &mut sw, &ms(100), false).is_ok());
        assert_eq!(
            Refusal::from(ModeError::PdSink),
            Refusal::Refused(Cause::PdSink)
        );
        assert_eq!(
            cycle_error(CycleError::PdSink, (0, 1)),
            Refusal::Refused(Cause::PdSink)
        );
        sw.set_pd_sink(false);
        assert_eq!(sw.set_mode(force_on(5500), s(5000, 0), 0), Ok(()));
    }

    #[test]
    fn a_trip_delay_does_not_let_the_plug_meet_the_pd_sink() {
        let mut delayed = auto(5500, 1000, 5000);
        if let VbusMode::Auto { trip_delay, .. } = &mut delayed {
            *trip_delay = ww_si::Millis::new(1000);
        }
        // the delay runs: the switch counts as on, so no reading of a charger starts
        let mut sw = Switch::new(true);
        sw.set_mode(delayed.clone(), s(5000, 0), 0).unwrap();
        assert!(!sw.on_sample(s(5000, 3000), false, 100_000), "not judged");
        assert_eq!(
            Session::after_reset(false, Role::Released).start(Plug {
                switch_on: sw.enabled(),
                cycling: sw.cycling(),
                plug_mv: Some(5000),
                role: Role::Released,
                swd: false,
            }),
            Err(PdCapsError::PlugVbusOn)
        );
        // the PD sink has the plug: no delayed mode, no cycle back into it, and no update switches on
        sw.set_mode(VbusMode::ForceOff, None, 200_000).unwrap();
        sw.set_pd_sink(true);
        assert_eq!(
            sw.set_mode(delayed, s(5000, 0), 300_000),
            Err(ModeError::PdSink)
        );
        assert_eq!(sw.cycle_arm(), Err(CycleError::PdSink));
        assert!(!sw.on_sample(s(5000, 0), false, 1_300_000));
        assert!(!sw.enabled());
    }

    #[test]
    fn a_cycle_does_not_end_on_into_a_supplying_dut() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        let (_, token) = sw.cycle_start(&ms(100)).unwrap();
        sw.set_dut_supplies(true);
        assert_eq!(
            sw.cycle_end(token, s(5000, 0), 0),
            Err(ModeError::DutSupplies)
        );
        assert!(!sw.enabled());
    }

    #[test]
    fn limit_above_what_a_source_gives() {
        let mut sw = Switch::new(true);
        assert_eq!(sw.set_mode(force_on(21_000), s(5000, 0), 0), Ok(()));
        assert_eq!(
            sw.set_mode(force_on(30_000), s(5000, 0), 0),
            Err(ModeError::VoltageAbove)
        );
    }

    #[test]
    fn trips_on_a_later_rise() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert!(sw.on_sample(s(9000, 0), false, 0));
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::OverVoltage));
        assert!(!sw.enabled());
        // latched: VBUS coming back down doesn't switch it on again
        assert!(!sw.on_sample(s(5000, 0), false, 0));
        assert!(!sw.enabled());
        // a write re-arms it
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert!(sw.enabled());
    }

    #[test]
    fn auto_trips_on_current_and_power() {
        let mut sw = Switch::new(true);
        sw.set_mode(auto(5500, 500, 10_000), s(5000, 0), 0).unwrap();
        assert!(!sw.on_sample(s(5000, 400), false, 0));
        // the magnitude: the DUT feeding the computer trips too
        assert!(sw.on_sample(s(5000, -600), false, 0));
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::OverCurrent));

        sw.set_mode(auto(5500, 3000, 2000), s(5000, 0), 0).unwrap();
        assert!(!sw.on_sample(s(5000, 399), false, 0));
        assert!(sw.on_sample(s(5000, 401), false, 0));
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::OverPower));
    }

    #[test]
    fn auto_needs_a_measured_current() {
        let mut sw = Switch::new(false);
        assert_eq!(
            sw.set_mode(auto(5500, 500, 2500), s(5000, 0), 0),
            Err(ModeError::CurrentNotMeasured)
        );
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert!(sw.enabled());
    }

    #[test]
    fn missing_samples_dont_trip() {
        let mut sw = Switch::new(true);
        sw.set_mode(auto(5500, 100, 100), s(5000, 0), 0).unwrap();
        assert!(!sw.on_sample(None, false, 0));
        assert!(sw.enabled());
    }

    #[test]
    fn fault_is_debounced() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert!(!sw.on_sample(s(5000, 0), true, 0));
        assert!(!sw.on_sample(s(5000, 0), false, 0));
        assert!(!sw.on_sample(s(5000, 0), true, 0));
        assert!(sw.on_sample(s(5000, 0), true, 0));
        assert_eq!(sw.state(), VbusState::Fault);
        assert!(!sw.enabled());
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert!(sw.enabled());
    }

    #[test]
    fn cycle_returns_to_the_mode() {
        let mut sw = Switch::new(true);
        assert_eq!(
            sw.cycle_start(&Second::new(Prefix::Milli, NumericValue::U16(500))),
            Err(CycleError::WrongState)
        );
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        let (ms, token) = sw
            .cycle_start(&Second::new(Prefix::Milli, NumericValue::U16(500)))
            .unwrap();
        assert_eq!(ms, 500);
        assert!(!sw.enabled());
        assert_eq!(
            sw.cycle_start(&Second::new(Prefix::Unit, NumericValue::U8(1))),
            Err(CycleError::Busy)
        );
        // the guard doesn't act on an off switch
        assert!(!sw.on_sample(s(9000, 0), true, 0));
        assert_eq!(sw.cycle_end(token, s(5000, 0), 0), Ok(VbusState::On));
        assert!(sw.enabled());
    }

    fn us(v: u32) -> Second {
        Second::new(Prefix::Micro, NumericValue::U32(v))
    }

    #[test]
    fn armed_cycle_stays_on_until_its_off_edge() {
        let mut sw = Switch::new(true);
        assert_eq!(sw.cycle_arm(), Err(CycleError::WrongState));
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        let token = sw.cycle_arm().unwrap();
        assert!(sw.enabled(), "armed, before the off edge");
        assert!(sw.cycling());
        assert_eq!(sw.cycle_arm(), Err(CycleError::Busy));
        // the guard still watches the switch while it waits
        assert!(sw.on_sample(s(6000, 0), false, 0));
        assert!(sw.cycle_off(token));
        assert!(!sw.enabled());
        assert_eq!(sw.cycle_end(token, s(5000, 0), 0), Ok(VbusState::On));
    }

    #[test]
    fn mode_write_before_the_off_edge_cancels_it() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        let token = sw.cycle_arm().unwrap();
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert!(!sw.cycle_off(token));
        assert!(sw.enabled());
        assert_eq!(sw.cycle_end(token, s(5000, 0), 0), Ok(VbusState::On));
        assert!(!sw.cycling());
    }

    #[test]
    fn timed_edges_checked() {
        let ms = |v| Second::new(Prefix::Milli, NumericValue::U16(v));
        assert_eq!(
            Timed::cycle(&ms(500), None),
            Ok(Timed {
                after_us: 0,
                off_us: 500_000
            })
        );
        assert_eq!(
            Timed::cycle(&ms(500), Some(&ms(1500))),
            Ok(Timed {
                after_us: 1_500_000,
                off_us: 500_000
            })
        );
        assert_eq!(
            Timed::cycle(
                &ms(500),
                Some(&Second::new(Prefix::Unit, NumericValue::U8(61)))
            ),
            Err(CycleError::InvalidAfter)
        );
        assert_eq!(
            Timed::cycle(
                &ms(500),
                Some(&Second::new(Prefix::Milli, NumericValue::I32(-1)))
            ),
            Err(CycleError::InvalidAfter)
        );
        assert_eq!(
            Timed::pulse(&us(150), Some(&us(20))),
            Ok(Timed {
                after_us: 20,
                off_us: 150
            })
        );
        assert_eq!(
            Timed::pulse(&us(PULSE_OFF_US_MIN - 1), None),
            Err(CycleError::Invalid)
        );
        assert_eq!(
            Timed::pulse(&Second::new(Prefix::Unit, NumericValue::U8(1)), None),
            Ok(Timed {
                after_us: 0,
                off_us: PULSE_OFF_US_MAX
            })
        );
        assert_eq!(
            Timed::pulse(&us(PULSE_OFF_US_MAX + 1), None),
            Err(CycleError::Invalid)
        );
    }

    #[test]
    fn micro_units() {
        assert_eq!(micro(Prefix::Unit, &NumericValue::U8(2)), Some(2_000_000));
        assert_eq!(micro(Prefix::Milli, &NumericValue::I32(15)), Some(15_000));
        assert_eq!(micro(Prefix::Micro, &NumericValue::U16(100)), Some(100));
        assert_eq!(micro(Prefix::Micro, &NumericValue::I32(-5)), None);
        assert_eq!(micro(Prefix::Unit, &NumericValue::U32(5000)), None);
        assert_eq!(micro(Prefix::Kilo, &NumericValue::U8(1)), None);
    }

    #[test]
    fn cycle_from_tripped_rearms() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        sw.on_sample(s(6000, 0), false, 0);
        let (_, token) = sw
            .cycle_start(&Second::new(Prefix::Milli, NumericValue::U16(10)))
            .unwrap();
        assert_eq!(sw.cycle_end(token, s(5000, 0), 0), Ok(VbusState::On));
    }

    #[test]
    fn cycle_end_over_voltage_trips() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        let (_, token) = sw
            .cycle_start(&Second::new(Prefix::Milli, NumericValue::U16(10)))
            .unwrap();
        assert_eq!(
            sw.cycle_end(token, s(9000, 0), 0),
            Err(ModeError::OverVoltage { measured_mv: 9000 })
        );
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::OverVoltage));
        assert!(!sw.cycling());
    }

    #[test]
    fn mode_write_during_a_cycle_wins() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        let (_, token) = sw
            .cycle_start(&Second::new(Prefix::Milli, NumericValue::U16(10)))
            .unwrap();
        sw.set_mode(VbusMode::ForceOff, None, 0).unwrap();
        assert_eq!(sw.cycle_end(token, s(5000, 0), 0), Ok(VbusState::Off));
        assert!(!sw.enabled());
    }

    #[test]
    fn cycle_off_time_checked() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert_eq!(
            sw.cycle_start(&Second::new(Prefix::Unit, NumericValue::U8(61))),
            Err(CycleError::Invalid)
        );
        assert_eq!(
            sw.cycle_start(&Second::new(Prefix::Milli, NumericValue::I32(-1))),
            Err(CycleError::Invalid)
        );
        assert!(sw.enabled());
    }

    fn ms(v: u16) -> Second {
        Second::new(Prefix::Milli, NumericValue::U16(v))
    }

    #[test]
    fn usb_cycle_cuts_data_and_connects_it_again() {
        let (mut data, mut plug) = (DataSwitch::new(), Switch::new(true));
        let c = usb_cycle_start(&mut data, &mut plug, &ms(300), false).unwrap();
        assert_eq!((c.off_ms, c.vbus), (300, None));
        assert_eq!(data.path(), DataPath::Cut);
        assert_eq!(
            usb_cycle_start(&mut data, &mut plug, &ms(300), false),
            Err(CycleError::Busy)
        );
        assert_eq!(data.cycle_end(c.data), DataPath::Connected);
        assert!(!data.cycling());
    }

    #[test]
    fn usb_cycle_from_cut_ends_connected() {
        let (mut data, mut plug) = (DataSwitch::new(), Switch::new(true));
        data.set(DataPath::Cut);
        let c = usb_cycle_start(&mut data, &mut plug, &ms(10), false).unwrap();
        assert_eq!(data.cycle_end(c.data), DataPath::Connected);
    }

    #[test]
    fn usb_cycle_with_vbus_needs_a_mode() {
        let (mut data, mut plug) = (DataSwitch::new(), Switch::new(true));
        assert_eq!(
            usb_cycle_start(&mut data, &mut plug, &ms(10), true),
            Err(CycleError::WrongState)
        );
        // refused: nothing changed
        assert_eq!(data.path(), DataPath::Connected);
        assert!(!data.cycling());
        plug.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        let c = usb_cycle_start(&mut data, &mut plug, &ms(10), true).unwrap();
        assert!(!plug.enabled());
        let token = c.vbus.expect("VBUS cycles too");
        assert_eq!(plug.cycle_end(token, s(5000, 0), 0), Ok(VbusState::On));
        assert_eq!(data.cycle_end(c.data), DataPath::Connected);
    }

    #[test]
    fn a_lost_enable_pin_is_a_fault_until_the_next_mode_write() {
        let mut header = Switch::new(false);
        assert!(!header.cut_by_fault(), "off stays off");
        assert_eq!(header.state(), VbusState::Off);
        header.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert!(header.cut_by_fault());
        assert_eq!(
            (header.state(), header.enabled()),
            (VbusState::Fault, false)
        );
        header.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        assert!(header.enabled());
    }

    #[test]
    fn usb_cycle_refused_during_a_vbus_cycle() {
        let (mut data, mut plug) = (DataSwitch::new(), Switch::new(true));
        plug.set_mode(force_on(5500), s(5000, 0), 0).unwrap();
        plug.cycle_start(&ms(10)).unwrap();
        assert_eq!(
            usb_cycle_start(&mut data, &mut plug, &ms(10), false),
            Err(CycleError::Busy)
        );
        assert_eq!(data.path(), DataPath::Connected);
    }

    #[test]
    fn data_write_during_a_usb_cycle_wins() {
        let (mut data, mut plug) = (DataSwitch::new(), Switch::new(true));
        let c = usb_cycle_start(&mut data, &mut plug, &ms(10), false).unwrap();
        data.set(DataPath::Cut);
        assert_eq!(data.cycle_end(c.data), DataPath::Cut);
        // a later cycle's end doesn't take an older token
        let c2 = usb_cycle_start(&mut data, &mut plug, &ms(10), false).unwrap();
        assert_eq!(data.cycle_end(c.data), DataPath::Cut);
        assert_eq!(data.cycle_end(c2.data), DataPath::Connected);
    }

    #[test]
    fn usb_cycle_off_time_checked() {
        let (mut data, mut plug) = (DataSwitch::new(), Switch::new(true));
        assert_eq!(
            usb_cycle_start(
                &mut data,
                &mut plug,
                &Second::new(Prefix::Unit, NumericValue::U8(61)),
                false
            ),
            Err(CycleError::Invalid)
        );
        assert_eq!(
            cycle_off_ms(&Second::new(Prefix::Unit, NumericValue::U8(60))),
            Ok(60_000)
        );
        assert_eq!(data.path(), DataPath::Connected);
    }
}
