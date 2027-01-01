//! VBUS switch modes and the firmware-side guard of the portwright firmware (`fw/portwright/src/power.rs`, API-11).
//!
//! A [`DataSwitch`] is the plug's data switch (U701) with the off time of a USB cycle (CLI-26), [`usb_cycle_start`]
//! starts one on both switches.
//!
//! A [`Switch`] is one VBUS switch (plug U601, header Q102): the [`VbusMode`] a host set, the [`VbusState`] the
//! firmware reports, and the guard that cuts it when the receptacle VBUS, the current or the power goes over the
//! mode's limits, or when the switch reports a fault (U601 FLTB). The firmware drives the enable pin from
//! [`Switch::enabled`] after every call and feeds it one [`Sample`] per ADC update.
//!
//! No embassy and no GPIO in here, so the rules are unit-tested on the host, as [`crate::hub`] and `portwright_dap` do.

use portwright_api::{DataPath, GuardTrip, VbusMode, VbusState};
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

/// Largest margin plug VBUS may be above the receptacle's, mV.
pub const REVERSE_MARGIN_MAX_MV: i32 = 5_000;
/// See [`REVERSE_MARGIN_MAX_MV`].
pub const REVERSE_MARGIN_DEFAULT_MV: i32 = 1_000;

/// The limits of a guarded mode, in mV / mA / mW.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    pub max_mv: i32,
    pub max_ma: Option<i32>,
    pub max_mw: Option<i32>,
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
            })),
            VbusMode::Auto {
                max_voltage,
                max_current,
                max_power,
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
}

/// The highest `max_voltage` a mode takes: what a USB-C source gives (PD EPR stops at 48 V, the dongle at 21 V).
pub const MAX_LIMIT_MV: i32 = 21_000;

/// The highest `max_current` of an `Auto` mode in mA: the dongle's 3 A rating with a margin (FW-90). Plug VBUS switch
/// U601 limits only device-to-computer current in hardware (about 6.2 A), so the guard keeps this one. The mock uses
/// the same constant.
pub const MAX_CURRENT_MA: i32 = 3_300;

/// Why a mode (or the end of a cycle) didn't switch on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModeError {
    /// A limit isn't a positive number in a unit we read, or the mode is unknown.
    Invalid,
    /// `max_voltage` is above [`MAX_LIMIT_MV`].
    VoltageAbove,
    /// An `Auto` `max_current` is above [`MAX_CURRENT_MA`].
    CurrentAbove,
    /// VBUS is already over the mode's `max_voltage`.
    OverVoltage { measured_mv: i32 },
    /// No measurement yet (ADC starting or switching channels): a guarded mode can't be checked.
    NoMeasurement,
    /// `Auto` on a switch whose current isn't measured (the header's VBUS_SW bypasses the shunt).
    CurrentNotMeasured,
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
}

impl From<ModeError> for portwright_api::PowerError {
    fn from(e: ModeError) -> Self {
        match e {
            ModeError::Invalid => Self::InvalidMode,
            ModeError::VoltageAbove => Self::VoltageAbove {
                max: volt(MAX_LIMIT_MV),
            },
            ModeError::CurrentAbove => Self::CurrentAbove {
                max: ww_si::Ampere::new(Prefix::Milli, NumericValue::I32(MAX_CURRENT_MA)),
            },
            ModeError::OverVoltage { measured_mv } => Self::OverVoltage {
                measured: volt(measured_mv),
            },
            ModeError::NoMeasurement => Self::NoMeasurement,
            ModeError::CurrentNotMeasured => Self::CurrentNotMeasured,
        }
    }
}

/// The off times `vbus_cycle` and `usb_cycle` take, in µs.
pub const CYCLE_OFF_RANGE_US: (u32, u32) = (0, MAX_CYCLE_OFF_MS * 1000);
/// The off times `vbus_pulse` takes, in µs.
pub const PULSE_OFF_RANGE_US: (u32, u32) = (PULSE_OFF_US_MIN, PULSE_OFF_US_MAX);

/// A cycle that didn't start as the method's error; `off_range_us` is the off times the method takes
/// ([`CYCLE_OFF_RANGE_US`] or [`PULSE_OFF_RANGE_US`]).
pub fn cycle_error(e: CycleError, off_range_us: (u32, u32)) -> portwright_api::PowerError {
    use portwright_api::PowerError;
    match e {
        CycleError::WrongState => PowerError::ForceOff,
        CycleError::Busy => PowerError::CycleRunning,
        CycleError::Invalid => PowerError::OffRange {
            min: ww_si::Micros::new(off_range_us.0),
            max: ww_si::Micros::new(off_range_us.1),
        },
        CycleError::InvalidAfter => PowerError::AfterRange {
            max: ww_si::Micros::new(AFTER_US_MAX),
        },
    }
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

/// One VBUS switch: mode, state, guard.
#[derive(Clone, Debug)]
pub struct Switch {
    mode: VbusMode,
    limits: Option<Limits>,
    state: VbusState,
    fault_samples: u8,
    cycling: bool,
    /// Bumped by every mode write: a cycle that ends after one doesn't override it.
    generation: u32,
    /// Whether [`Sample::current_ma`] is this switch's current; `Auto` is refused when it isn't.
    current_measured: bool,
}

impl Switch {
    /// `ForceOff` and off, the boot state (hw_b153a.md §14). `current_measured`: whether the samples' current is
    /// this switch's (plug: yes, header: no).
    pub const fn new(current_measured: bool) -> Self {
        Switch {
            mode: VbusMode::ForceOff,
            limits: None,
            state: VbusState::Off,
            fault_samples: 0,
            cycling: false,
            generation: 0,
            current_measured,
        }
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

    /// Sets `mode`. A guarded mode switches on when `sample` is under its `max_voltage`, else nothing changes.
    /// Any write re-arms a tripped or faulted switch (the enable pin went low when it tripped, so U601 sees the
    /// EN toggle it needs to leave its latch) and ends a running cycle.
    pub fn set_mode(&mut self, mode: VbusMode, sample: Option<Sample>) -> Result<(), ModeError> {
        let limits = Limits::from_mode(&mode)?;
        if !self.current_measured && matches!(mode, VbusMode::Auto { .. }) {
            return Err(ModeError::CurrentNotMeasured);
        }
        if let Some(limits) = limits {
            let s = sample.ok_or(ModeError::NoMeasurement)?;
            if s.vbus_mv > limits.max_mv {
                return Err(ModeError::OverVoltage {
                    measured_mv: s.vbus_mv,
                });
            }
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
    /// always `false` for a switch without one). Returns whether the state changed.
    pub fn on_sample(&mut self, sample: Option<Sample>, fault: bool) -> bool {
        if self.state != VbusState::On {
            self.fault_samples = 0;
            return false;
        }
        if fault {
            self.fault_samples = self.fault_samples.saturating_add(1);
            if self.fault_samples >= FAULT_SAMPLES {
                self.state = VbusState::Fault;
                return true;
            }
        } else {
            self.fault_samples = 0;
        }
        if let (Some(limits), Some(s)) = (self.limits, sample)
            && let Some(trip) = limits.check(s)
        {
            self.state = VbusState::Tripped(trip);
            return true;
        }
        false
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
        true
    }

    /// Ends the cycle started with `token`: back to the mode, through the guard as a mode write is. When the mode
    /// was written meanwhile, that write stands and the state is returned as it is. Over voltage leaves the switch
    /// `Tripped(OverVoltage)`.
    pub fn cycle_end(
        &mut self,
        token: u32,
        sample: Option<Sample>,
    ) -> Result<VbusState, ModeError> {
        if token != self.generation || !self.cycling {
            return Ok(self.state);
        }
        self.cycling = false;
        match self.set_mode(self.mode.clone(), sample) {
            Ok(()) => Ok(self.state),
            Err(e) => {
                if matches!(e, ModeError::OverVoltage { .. }) {
                    self.state = VbusState::Tripped(GuardTrip::OverVoltage);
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

/// The plug's data switch (U701): the path a host set, and the off time of a USB cycle. The firmware drives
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
pub fn volt(mv: i32) -> Volt {
    Volt::new(Prefix::Milli, NumericValue::I32(mv))
}

#[cfg(test)]
mod tests {
    use super::*;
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
        }
    }

    fn s(mv: i32, ma: i32) -> Option<Sample> {
        Some(Sample {
            vbus_mv: mv,
            current_ma: ma,
        })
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
    fn force_on_under_the_limit() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5100, 0)).unwrap();
        assert!(sw.enabled());
        // current isn't guarded in ForceOn
        assert!(!sw.on_sample(s(5100, 6000), false));
        assert!(sw.enabled());
    }

    #[test]
    fn refused_over_the_limit_changes_nothing() {
        let mut sw = Switch::new(true);
        assert_eq!(
            sw.set_mode(force_on(4000), s(5100, 0)),
            Err(ModeError::OverVoltage { measured_mv: 5100 })
        );
        assert_eq!(sw.state(), VbusState::Off);
        assert_eq!(sw.mode(), &VbusMode::ForceOff);
        assert_eq!(
            sw.set_mode(force_on(5500), None),
            Err(ModeError::NoMeasurement)
        );
        // ForceOff needs no measurement
        sw.set_mode(VbusMode::ForceOff, None).unwrap();
    }

    #[test]
    fn invalid_limits() {
        let mut sw = Switch::new(true);
        assert_eq!(
            sw.set_mode(force_on(0), s(5000, 0)),
            Err(ModeError::Invalid)
        );
        assert_eq!(
            sw.set_mode(auto(5500, -1, 1000), s(5000, 0)),
            Err(ModeError::Invalid)
        );
        let mega = VbusMode::ForceOn {
            max_voltage: Volt::new(Prefix::Mega, NumericValue::U8(1)),
        };
        assert_eq!(sw.set_mode(mega, s(5000, 0)), Err(ModeError::Invalid));
    }

    #[test]
    fn current_above_the_rating() {
        let mut sw = Switch::new(true);
        assert_eq!(sw.set_mode(auto(5500, 3300, 20_000), s(5000, 0)), Ok(()));
        assert_eq!(
            sw.set_mode(auto(5500, 3301, 20_000), s(5000, 0)),
            Err(ModeError::CurrentAbove)
        );
        // the current wins over a voltage above the limit, as in the mock
        assert_eq!(
            Limits::from_mode(&auto(30_000, 5000, 20_000)),
            Err(ModeError::CurrentAbove)
        );
        // ForceOn has no current limit
        assert_eq!(sw.set_mode(force_on(5500), s(5000, 0)), Ok(()));
        // the answer names the limit
        assert_eq!(
            portwright_api::PowerError::from(ModeError::CurrentAbove),
            portwright_api::PowerError::CurrentAbove {
                max: ww_si::Ampere::new(Prefix::Milli, NumericValue::I32(3300))
            }
        );
    }

    #[test]
    fn limit_above_what_a_source_gives() {
        let mut sw = Switch::new(true);
        assert_eq!(sw.set_mode(force_on(21_000), s(5000, 0)), Ok(()));
        assert_eq!(
            sw.set_mode(force_on(30_000), s(5000, 0)),
            Err(ModeError::VoltageAbove)
        );
    }

    #[test]
    fn trips_on_a_later_rise() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        assert!(sw.on_sample(s(9000, 0), false));
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::OverVoltage));
        assert!(!sw.enabled());
        // latched: VBUS coming back down doesn't switch it on again
        assert!(!sw.on_sample(s(5000, 0), false));
        assert!(!sw.enabled());
        // a write re-arms it
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        assert!(sw.enabled());
    }

    #[test]
    fn auto_trips_on_current_and_power() {
        let mut sw = Switch::new(true);
        sw.set_mode(auto(5500, 500, 10_000), s(5000, 0)).unwrap();
        assert!(!sw.on_sample(s(5000, 400), false));
        // the magnitude: the DUT feeding the computer trips too
        assert!(sw.on_sample(s(5000, -600), false));
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::OverCurrent));

        sw.set_mode(auto(5500, 3000, 2000), s(5000, 0)).unwrap();
        assert!(!sw.on_sample(s(5000, 399), false));
        assert!(sw.on_sample(s(5000, 401), false));
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::OverPower));
    }

    #[test]
    fn auto_needs_a_measured_current() {
        let mut sw = Switch::new(false);
        assert_eq!(
            sw.set_mode(auto(5500, 500, 2500), s(5000, 0)),
            Err(ModeError::CurrentNotMeasured)
        );
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        assert!(sw.enabled());
    }

    #[test]
    fn missing_samples_dont_trip() {
        let mut sw = Switch::new(true);
        sw.set_mode(auto(5500, 100, 100), s(5000, 0)).unwrap();
        assert!(!sw.on_sample(None, false));
        assert!(sw.enabled());
    }

    #[test]
    fn fault_is_debounced() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        assert!(!sw.on_sample(s(5000, 0), true));
        assert!(!sw.on_sample(s(5000, 0), false));
        assert!(!sw.on_sample(s(5000, 0), true));
        assert!(sw.on_sample(s(5000, 0), true));
        assert_eq!(sw.state(), VbusState::Fault);
        assert!(!sw.enabled());
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        assert!(sw.enabled());
    }

    #[test]
    fn cycle_returns_to_the_mode() {
        let mut sw = Switch::new(true);
        assert_eq!(
            sw.cycle_start(&Second::new(Prefix::Milli, NumericValue::U16(500))),
            Err(CycleError::WrongState)
        );
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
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
        assert!(!sw.on_sample(s(9000, 0), true));
        assert_eq!(sw.cycle_end(token, s(5000, 0)), Ok(VbusState::On));
        assert!(sw.enabled());
    }

    fn us(v: u32) -> Second {
        Second::new(Prefix::Micro, NumericValue::U32(v))
    }

    #[test]
    fn armed_cycle_stays_on_until_its_off_edge() {
        let mut sw = Switch::new(true);
        assert_eq!(sw.cycle_arm(), Err(CycleError::WrongState));
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        let token = sw.cycle_arm().unwrap();
        assert!(sw.enabled(), "armed, before the off edge");
        assert!(sw.cycling());
        assert_eq!(sw.cycle_arm(), Err(CycleError::Busy));
        // the guard still watches the switch while it waits
        assert!(sw.on_sample(s(6000, 0), false));
        assert!(sw.cycle_off(token));
        assert!(!sw.enabled());
        assert_eq!(sw.cycle_end(token, s(5000, 0)), Ok(VbusState::On));
    }

    #[test]
    fn mode_write_before_the_off_edge_cancels_it() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        let token = sw.cycle_arm().unwrap();
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        assert!(!sw.cycle_off(token));
        assert!(sw.enabled());
        assert_eq!(sw.cycle_end(token, s(5000, 0)), Ok(VbusState::On));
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
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        sw.on_sample(s(6000, 0), false);
        let (_, token) = sw
            .cycle_start(&Second::new(Prefix::Milli, NumericValue::U16(10)))
            .unwrap();
        assert_eq!(sw.cycle_end(token, s(5000, 0)), Ok(VbusState::On));
    }

    #[test]
    fn cycle_end_over_voltage_trips() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        let (_, token) = sw
            .cycle_start(&Second::new(Prefix::Milli, NumericValue::U16(10)))
            .unwrap();
        assert_eq!(
            sw.cycle_end(token, s(9000, 0)),
            Err(ModeError::OverVoltage { measured_mv: 9000 })
        );
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::OverVoltage));
        assert!(!sw.cycling());
    }

    #[test]
    fn mode_write_during_a_cycle_wins() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
        let (_, token) = sw
            .cycle_start(&Second::new(Prefix::Milli, NumericValue::U16(10)))
            .unwrap();
        sw.set_mode(VbusMode::ForceOff, None).unwrap();
        assert_eq!(sw.cycle_end(token, s(5000, 0)), Ok(VbusState::Off));
        assert!(!sw.enabled());
    }

    #[test]
    fn cycle_off_time_checked() {
        let mut sw = Switch::new(true);
        sw.set_mode(force_on(5500), s(5000, 0)).unwrap();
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
        plug.set_mode(force_on(5500), s(5000, 0)).unwrap();
        let c = usb_cycle_start(&mut data, &mut plug, &ms(10), true).unwrap();
        assert!(!plug.enabled());
        let token = c.vbus.expect("VBUS cycles too");
        assert_eq!(plug.cycle_end(token, s(5000, 0)), Ok(VbusState::On));
        assert_eq!(data.cycle_end(c.data), DataPath::Connected);
    }

    #[test]
    fn usb_cycle_refused_during_a_vbus_cycle() {
        let (mut data, mut plug) = (DataSwitch::new(), Switch::new(true));
        plug.set_mode(force_on(5500), s(5000, 0)).unwrap();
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
}
