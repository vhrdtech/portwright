//! Builds a [`VbusMode`] from plain volts and amps, so the CLI, the GUI and Python don't each depend on `ww_si`'s
//! constructors to drive `plug.vbus_mode` / `header.vbus_sw_mode` (API-11, `docs/basic/switching_power.md`).
//!
//! The firmware reads a number only as `u8`, `u16`, `u32` or `i32` and refuses floats and all other types
//! (`PropertyDesFailed`, `ArgsDesFailed`), and so does the mock (CORE-36). So a value goes out as a whole number with a
//! prefix that makes it whole: [millivolts], [milliamps], [milliwatts], [milliseconds], [microseconds].
//!
//! These helpers round to the nearest `i32`, halves away from zero. A value beyond `i32`, infinity included, becomes
//! the `i32` limit, and NaN becomes 0. They report nothing: a caller that must refuse such input checks it first.

use portwright_api::VbusMode;
use std::time::Duration;
use ww_si::{Ampere, Millis, Prefix, Second, Volt, Watt};

/// `max_voltage` hosts use for [`force_on`] / [`auto`] unless told otherwise: enough for a plain USB VBUS, refuses
/// a PD charger that renegotiated above 5 V.
pub const DEFAULT_MAX_VOLTAGE_V: f64 = 5.5;

/// `v` volts as whole millivolts.
pub fn millivolts(v: f64) -> Volt {
    Volt::milli((v * 1000.0).round() as i32)
}

/// `a` amps as whole milliamps.
pub fn milliamps(a: f64) -> Ampere {
    Ampere::milli((a * 1000.0).round() as i32)
}

/// `w` watts as whole milliwatts.
pub fn milliwatts(w: f64) -> Watt {
    Watt::new(Prefix::Milli, (w * 1000.0).round() as i32)
}

/// `s` seconds as whole milliseconds, at most 24 days.
pub fn milliseconds(s: f64) -> Second {
    Second::milli((s * 1e3).round() as i32)
}

/// `s` seconds as whole microseconds, at most 35 minutes.
pub fn microseconds(s: f64) -> Second {
    Second::micro((s * 1e6).round() as i32)
}

/// `ForceOn { max_voltage }` at `max_voltage_v` volts.
pub fn force_on(max_voltage_v: f64) -> VbusMode {
    VbusMode::ForceOn {
        max_voltage: millivolts(max_voltage_v),
    }
}

/// `Auto { max_voltage, max_current, max_power }` at `max_voltage_v` volts and `max_current_a` amps. `max_power`
/// is their product, so it never trips before the voltage or current limit already would: a current trip with no
/// extra power ceiling to pick. The current is judged from the switch-on.
pub fn auto(max_voltage_v: f64, max_current_a: f64) -> VbusMode {
    auto_delayed(max_voltage_v, max_current_a, Duration::ZERO)
}

/// [auto] that leaves the current unjudged for `trip_delay` after each switch-on (FW-114), in whole milliseconds: a
/// part of one counts as one, so a short delay is not lost. The firmware refuses one above 1 s.
pub fn auto_delayed(max_voltage_v: f64, max_current_a: f64, trip_delay: Duration) -> VbusMode {
    let delay_ms = trip_delay.as_nanos().div_ceil(1_000_000);
    VbusMode::Auto {
        max_voltage: millivolts(max_voltage_v),
        max_current: milliamps(max_current_a),
        max_power: milliwatts(max_voltage_v * max_current_a),
        trip_delay: Millis::new(u32::try_from(delay_ms).unwrap_or(u32::MAX)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_are_whole_numbers() {
        assert_eq!(millivolts(1.2345), Volt::milli(1_235));
        assert_eq!(milliamps(-0.0004), Ampere::milli(0));
        assert_eq!(milliwatts(2.5), Watt::new(Prefix::Milli, 2_500));
        assert_eq!(milliseconds(0.05), Second::milli(50));
        assert_eq!(microseconds(0.000_01), Second::micro(10));
    }

    #[test]
    fn what_does_not_fit_ends_at_the_limit() {
        assert_eq!(microseconds(3_600.0), Second::micro(i32::MAX));
        assert_eq!(millivolts(f64::INFINITY), Volt::milli(i32::MAX));
        assert_eq!(milliamps(f64::NEG_INFINITY), Ampere::milli(i32::MIN));
        assert_eq!(milliseconds(f64::NAN), Second::milli(0));
    }

    #[test]
    fn force_on_carries_the_voltage() {
        match force_on(5.5) {
            VbusMode::ForceOn { max_voltage } => assert_eq!(max_voltage.to_f64(), 5.5),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn auto_power_is_the_product() {
        match auto(20.0, 2.0) {
            VbusMode::Auto {
                max_voltage,
                max_current,
                max_power,
                trip_delay,
            } => {
                assert_eq!(max_voltage.to_f64(), 20.0);
                assert_eq!(max_current.to_f64(), 2.0);
                assert!((max_power.to_f64() - 40.0).abs() < 1e-3);
                assert_eq!(trip_delay, Millis::new(0));
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_trip_delay_is_whole_milliseconds() {
        let delay = |d| match auto_delayed(5.5, 0.3, d) {
            VbusMode::Auto { trip_delay, .. } => trip_delay.value,
            other => panic!("{other:?}"),
        };
        assert_eq!(delay(Duration::from_millis(50)), 50);
        assert_eq!(delay(Duration::from_micros(100)), 1, "not lost");
        assert_eq!(delay(Duration::MAX), u32::MAX, "refused, not wrapped");
    }
}
