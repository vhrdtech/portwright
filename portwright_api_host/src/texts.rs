//! The English texts of the typed errors of `portwright_api`, and the category each belongs to.
//!
//! The firmware sends the variant and its numbers, never text. The words are here, so the CLI and the Python module
//! print what the dongle's own `CommonError` reasons said before the errors were typed, and a script's `kind` stays
//! `refused`, `invalid_argument` or `wrong_state`.

use std::any::Any;
use std::fmt;
use std::fmt::Write as _;

use portwright_api::{
    ActionOutcome, Cause, Holder, MeterError, PdCapsError, PdSourceError, PowerError, VioError,
};
use portwright_board::calibration::{
    CURRENT_GAIN_MAX_PPM, CURRENT_OFFSET_MAX_MA, VBUS_GAIN_MAX_PPM, VBUS_OFFSET_MAX_MV,
};

use wire_weaver::ww_api::ww_error::{CommonErrorOwned, DetailOwned};

use crate::DeviceErrorKind;

/// The text of a common error. An invalid argument keeps its reason, which says what is wrong, and drops
/// WireWeaver's argument number, which names nothing the user typed.
pub fn common_text<D>(common: &CommonErrorOwned<D>) -> String
where
    D: fmt::Display,
    CommonErrorOwned<D>: fmt::Display,
{
    match common {
        CommonErrorOwned::InvalidArgument { reason, .. } => {
            format!("Invalid argument: {reason}")
        }
        other => other.to_string(),
    }
}

/// Category and text of an error `E` of an item, `None` for a type this module doesn't know.
pub fn describe(item: &str, error: &dyn Any) -> Option<(DeviceErrorKind, String)> {
    if let Some(e) = error.downcast_ref::<PowerError>() {
        Some(power(item, e))
    } else if let Some(e) = error.downcast_ref::<PdSourceError>() {
        Some(pd_source(e))
    } else if let Some(e) = error.downcast_ref::<PdCapsError>() {
        Some(pd_caps(e))
    } else if let Some(e) = error.downcast_ref::<VioError>() {
        Some(vio(e))
    } else {
        error.downcast_ref::<MeterError>().map(meter)
    }
}

/// Text of a `Refused` that names a net or a part.
pub fn refused_by(cause: Cause) -> String {
    match cause {
        // the cause names the net; what the user can act on is who drives it (FW-102)
        Cause::PlugVbus => "Refused: the device on the plug supplies VBUS".to_owned(),
        cause => common_text(&CommonErrorOwned::Refused {
            reason: DetailOwned::Typed(cause),
        }),
    }
}

/// Why a press of the button did nothing, in the words of the matching call's error; `None` when its action was done.
pub fn action_refusal(outcome: &ActionOutcome) -> Option<String> {
    match outcome {
        ActionOutcome::Done => None,
        ActionOutcome::Power(e) => Some(power("Inputs::events", e).1),
        ActionOutcome::Refused(cause) => Some(refused_by(*cause)),
        ActionOutcome::Unknown(n) => Some(refused(&format!("error {n} from a newer firmware")).1),
    }
}

fn refused(reason: &str) -> (DeviceErrorKind, String) {
    (DeviceErrorKind::Refused, format!("Refused: {reason}"))
}

/// `reason` names the argument and what it takes: the user doesn't know an argument by its number.
fn invalid(reason: &str) -> (DeviceErrorKind, String) {
    (DeviceErrorKind::InvalidArgument, reason.to_owned())
}

fn wrong_state(reason: &str) -> (DeviceErrorKind, String) {
    (
        DeviceErrorKind::WrongState,
        format!("Not possible in the current state: {reason}"),
    )
}

fn power(item: &str, e: &PowerError) -> (DeviceErrorKind, String) {
    match e {
        PowerError::OverVoltage { .. } => refused("VBUS is over max_voltage"),
        PowerError::PdHoldsVbus => refused("the PD source drives plug VBUS (plug.pd)"),
        PowerError::NoMeasurement => refused("no VBUS measurement yet"),
        PowerError::InvalidMode => invalid(if item == "Settings::plug_vbus_at_boot" {
            "the mode must be one that plug.vbus_mode takes"
        } else {
            "VBUS limits must be positive mV / mA / mW and a trip delay up to 1 s, in a known mode"
        }),
        PowerError::VoltageAbove { max } => {
            invalid(&format!("allowed voltage must be up to {} V", max.to_f64()))
        }
        PowerError::CurrentNotMeasured => invalid("Auto: this switch's current isn't measured"),
        PowerError::CycleRunning => refused("a cycle is running"),
        PowerError::ForceOff => wrong_state("vbus_mode is ForceOff"),
        PowerError::OffRange { min, max } => invalid(&format!(
            "off time must be {} to {}",
            micros_min(min.value),
            micros(max.value)
        )),
        PowerError::AfterRange { max } => {
            invalid(&format!("after delay must be up to {}", micros(max.value)))
        }
        PowerError::OffAfterRange { min, max } => invalid(&format!(
            "the time until the plug goes off must be {} s to {} h",
            min.value / 1_000,
            max.value / 3_600_000
        )),
        PowerError::CurrentAbove { max } => {
            invalid(&format!("trip current must be up to {} A", max.to_f64()))
        }
        PowerError::CutCurrentRange { min, max } => invalid(&format!(
            "cut current must be {} A to {} A",
            min.to_f64(),
            max.to_f64()
        )),
        PowerError::ReversePower { plug, receptacle } => refused(&format!(
            "the device has plug VBUS at {} V, above the computer's {} V",
            plug.to_f64(),
            receptacle.to_f64()
        )),
        PowerError::ReverseMarginRange { min, max } => invalid(&format!(
            "reverse margin must be {} V to {} V",
            min.to_f64(),
            max.to_f64()
        )),
        PowerError::Latched => refused(
            "plug VBUS is off after a fault or a trip, a power command switches it on again",
        ),
        PowerError::Unknown(n) => refused(&format!("error {n} from a newer firmware")),
    }
}

fn pd_source(e: &PdSourceError) -> (DeviceErrorKind, String) {
    match e {
        // also a `debug.ucpd_role`, which holds the same pins
        PdSourceError::InUse {
            by: portwright_api::Holder::Ucpd2,
        } => (
            DeviceErrorKind::InUse,
            "In use: Rd on the plug, the device there supplies VBUS (or a debug ucpd_role)"
                .to_owned(),
        ),
        PdSourceError::InUse { by } => (DeviceErrorKind::InUse, format!("In use by {}", by)),
        PdSourceError::CurrentRange { min_ma, max_ma } => invalid(&format!(
            "PD source current must be {} to {}",
            milli(*min_ma, "mA", "A"),
            milli(*max_ma, "mA", "A")
        )),
        PdSourceError::SenderResponseRange { min, max } => invalid(&format!(
            "PD sender response time must be {} to {}",
            milli(min.value, "ms", "s"),
            milli(max.value, "ms", "s")
        )),
        PdSourceError::UnknownSetting => invalid("unknown PD source setting"),
        PdSourceError::ReceptacleBelowOffer => refused("receptacle VBUS below the offer"),
        PdSourceError::ReceptacleAboveOffer => refused("receptacle VBUS above the offer"),
        PdSourceError::OfferAboveCurrent => refused("offer above the receptacle's current"),
        PdSourceError::UnsafeOffer => refused("unsafe offer"),
        PdSourceError::NoMeasurement => refused("no VBUS measurement yet"),
        PdSourceError::PdSink => refused(PD_SINK),
        PdSourceError::ReversePower => refused("the device has plug VBUS above the computer's"),
        PdSourceError::Unknown(n) => refused(&format!("error {n} from a newer firmware")),
    }
}

/// The plug belongs to a reading of a charger. Unplugging the charger ends it.
const PD_SINK: &str = "the PD sink has the plug until the charger's VBUS is gone";

fn pd_caps(e: &PdCapsError) -> (DeviceErrorKind, String) {
    match e {
        PdCapsError::InUse { by: Holder::Swd } => (
            DeviceErrorKind::InUse,
            "In use: an SWD session runs on the plug, end it first".to_owned(),
        ),
        PdCapsError::InUse {
            by: Holder::PdSource,
        } => (
            DeviceErrorKind::InUse,
            "In use: the PD source has the plug, switch it off first".to_owned(),
        ),
        PdCapsError::InUse { by } => (DeviceErrorKind::InUse, format!("In use by {by}")),
        PdCapsError::WaitRange { min, max } => invalid(&format!(
            "the wait for a charger must be {} to {}",
            milli(min.value, "ms", "s"),
            milli(max.value, "ms", "s")
        )),
        PdCapsError::PlugVbusOn => {
            refused("the dongle gives the plug VBUS, switch plug VBUS off first")
        }
        PdCapsError::PlugPowered { plug } => refused(&format!(
            "the device on the plug already supplies {:.2} V without being asked, so it is no USB-C charger",
            plug.to_f64()
        )),
        PdCapsError::BoardOnPlug => refused(
            "the dongle runs from the device on the plug, connect the computer's side first",
        ),
        PdCapsError::NoMeasurement => refused("no VBUS measurement yet"),
        PdCapsError::NoCharger => (
            DeviceErrorKind::Timeout,
            "No charger: plug VBUS did not come on, check that the dongle's plug is in a powered charger"
                .to_owned(),
        ),
        PdCapsError::Running => refused(PD_SINK),
        PdCapsError::Unknown(n) => refused(&format!("error {n} from a newer firmware")),
    }
}

fn vio(e: &VioError) -> (DeviceErrorKind, String) {
    match e {
        VioError::Range { min, max } => invalid(&format!(
            "VIO must be {:.1}-{:.1} V",
            min.to_f64(),
            max.to_f64()
        )),
        VioError::Fixed { level } => refused(&format!(
            "VIO is fixed at {:.1} V on this board",
            level.to_f64()
        )),
        VioError::Unknown(n) => refused(&format!("error {n} from a newer firmware")),
    }
}

fn meter(e: &MeterError) -> (DeviceErrorKind, String) {
    match e {
        MeterError::WindowRange { min, max } => invalid(&format!(
            "meter window must be {} to {}",
            micros(min.value),
            micros(max.value)
        )),
        MeterError::DeadbandInvalid => {
            invalid("deadband must be a non-negative integer number of mV / mA")
        }
        MeterError::CalibrationRange => invalid(&format!(
            "calibration offsets must be up to {VBUS_OFFSET_MAX_MV} mV and {CURRENT_OFFSET_MAX_MA} mA, gains up to {} % \
             (voltage) and {} % (current)",
            VBUS_GAIN_MAX_PPM / 10_000,
            CURRENT_GAIN_MAX_PPM / 10_000
        )),
        MeterError::AlreadyCalibrated => {
            refused("the board already has a calibration, or a record of one that it can't read")
        }
        MeterError::Unknown(n) => refused(&format!("error {n} from a newer firmware")),
    }
}

/// `0` or a time, `1 s`, `10 us`: the lower end of a range.
fn micros_min(us: u32) -> String {
    if us == 0 { "0".to_owned() } else { micros(us) }
}

fn micros(us: u32) -> String {
    let mut s = String::new();
    // Writing to a String does not fail.
    let _ = if us.is_multiple_of(1_000_000) {
        write!(s, "{} s", us / 1_000_000)
    } else if us.is_multiple_of(1_000) {
        write!(s, "{} ms", us / 1_000)
    } else {
        write!(s, "{us} us")
    };
    s
}

/// `100 mA`, `3 A`: a count of thousandths in the small unit, as the big unit when it is a whole number.
fn milli(v: u32, small: &str, big: &str) -> String {
    if v.is_multiple_of(1_000) {
        format!("{} {big}", v / 1_000)
    } else {
        format!("{v} {small}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ww_si::{Micros, Millis};

    #[test]
    fn range_texts_name_the_argument() {
        use ww_si::{Ampere, Volt};
        let (_, text) = power(
            "Plug::vbus_mode",
            &PowerError::CurrentAbove {
                max: Ampere::milli(3300),
            },
        );
        assert_eq!(text, "trip current must be up to 3.3 A");
        let (kind, text) = power("Plug::vbus_mode", &PowerError::InvalidMode);
        assert_eq!(kind, DeviceErrorKind::InvalidArgument);
        assert_eq!(
            text,
            "VBUS limits must be positive mV / mA / mW and a trip delay up to 1 s, in a known mode"
        );
        let (_, text) = power(
            "Header::vbus_sw_mode",
            &PowerError::VoltageAbove {
                max: Volt::milli(21_000),
            },
        );
        assert_eq!(text, "allowed voltage must be up to 21 V");
        let (_, text) = meter(&MeterError::WindowRange {
            min: Micros::new(1_000),
            max: Micros::new(1_000_000),
        });
        assert_eq!(text, "meter window must be 1 ms to 1 s");
        let (kind, text) = meter(&MeterError::CalibrationRange);
        assert_eq!(kind, DeviceErrorKind::InvalidArgument);
        assert_eq!(
            text,
            "calibration offsets must be up to 100 mV and 300 mA, gains up to 3 % (voltage) and 5 % (current)"
        );
    }

    #[test]
    fn reverse_power_texts_name_the_voltages() {
        use ww_si::Volt;
        let reverse = PowerError::ReversePower {
            plug: Volt::milli(9_000),
            receptacle: Volt::milli(5_100),
        };
        let (kind, text) = power("Plug::vbus_mode", &reverse);
        assert_eq!(kind, DeviceErrorKind::Refused);
        assert_eq!(
            text,
            "Refused: the device has plug VBUS at 9 V, above the computer's 5.1 V"
        );
        let range = PowerError::ReverseMarginRange {
            min: Volt::milli(800),
            max: Volt::milli(5_000),
        };
        let (kind, text) = power("Settings::plug_vbus_reverse_margin", &range);
        assert_eq!(kind, DeviceErrorKind::InvalidArgument);
        assert_eq!(text, "reverse margin must be 0.8 V to 5 V");
    }

    #[test]
    fn a_refused_reading_of_a_charger_says_what_to_do() {
        for (error, kind, text) in [
            (
                PdCapsError::PlugVbusOn,
                DeviceErrorKind::Refused,
                "Refused: the dongle gives the plug VBUS, switch plug VBUS off first",
            ),
            (
                PdCapsError::WaitRange {
                    min: ww_si::Millis::new(1_000),
                    max: ww_si::Millis::new(60_000),
                },
                DeviceErrorKind::InvalidArgument,
                "the wait for a charger must be 1 s to 60 s",
            ),
            (
                PdCapsError::InUse { by: Holder::Swd },
                DeviceErrorKind::InUse,
                "In use: an SWD session runs on the plug, end it first",
            ),
            (
                PdCapsError::Running,
                DeviceErrorKind::Refused,
                "Refused: the PD sink has the plug until the charger's VBUS is gone",
            ),
        ] {
            assert_eq!(
                describe("PlugPd::caps", &error),
                Some((kind, text.to_owned()))
            );
        }
    }

    #[test]
    fn a_refused_press_reads_like_the_call() {
        assert_eq!(action_refusal(&ActionOutcome::Done), None);
        for (outcome, text) in [
            (
                ActionOutcome::Power(PowerError::ForceOff),
                "Not possible in the current state: vbus_mode is ForceOff",
            ),
            (
                ActionOutcome::Power(PowerError::Latched),
                "Refused: plug VBUS is off after a fault or a trip, a power command switches it on again",
            ),
            (
                ActionOutcome::Refused(Cause::PlugVbus),
                "Refused: the device on the plug supplies VBUS",
            ),
        ] {
            assert_eq!(action_refusal(&outcome).as_deref(), Some(text));
        }
    }

    #[test]
    fn texts_are_the_old_reasons() {
        let (kind, text) = power(
            "Plug::vbus_cycle",
            &PowerError::OffRange {
                min: Micros::new(0),
                max: Micros::new(60_000_000),
            },
        );
        assert_eq!(kind, DeviceErrorKind::InvalidArgument);
        assert_eq!(text, "off time must be 0 to 60 s");
        let (_, text) = power(
            "Plug::vbus_cycle",
            &PowerError::OffRange {
                min: Micros::new(10),
                max: Micros::new(1_000_000),
            },
        );
        assert_eq!(text, "off time must be 10 us to 1 s");
        let (_, text) = power(
            "Plug::vbus_off_after",
            &PowerError::OffAfterRange {
                min: Millis::new(1_000),
                max: Millis::new(86_400_000),
            },
        );
        assert_eq!(text, "the time until the plug goes off must be 1 s to 24 h");
        let (_, text) = pd_source(&PdSourceError::CurrentRange {
            min_ma: 100,
            max_ma: 3000,
        });
        assert_eq!(text, "PD source current must be 100 mA to 3 A");
        let (_, text) = pd_source(&PdSourceError::SenderResponseRange {
            min: Millis::new(24),
            max: Millis::new(1000),
        });
        assert_eq!(text, "PD sender response time must be 24 ms to 1 s");
        let (kind, text) = power("Plug::vbus_cycle", &PowerError::ForceOff);
        assert_eq!(kind, DeviceErrorKind::WrongState);
        assert_eq!(
            text,
            "Not possible in the current state: vbus_mode is ForceOff"
        );
        let (_, text) = power("Plug::vbus_cycle", &PowerError::PdHoldsVbus);
        assert_eq!(text, "Refused: the PD source drives plug VBUS (plug.pd)");
    }
}
