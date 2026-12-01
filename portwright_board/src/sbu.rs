//! The plug SBU lines: the cable orientation read from their idle levels (FW-70).
//!
//! A target with a debug-accessory SBU mux (B129A) routes its SWD pins to SBU once both plug CC lines are driven
//! high: SWCLK on SBU1 and SWDIO on SBU2 of its receptacle. SWCLK has a pull-down (B129A: R28, 10 kΩ, plus the
//! MCU's own) and SWDIO a pull-up (the MCU's own). With the dongle's weak pull-ups on both SBU nets the SWCLK net
//! reads low and the SWDIO net high, so the net that reads low tells where SWCLK is.

use portwright_api::Orientation;

/// The orientation from the levels of the dongle's SBU1 net (PA1) and SBU2 net (PA0), read with pull-ups while
/// the plug CC is driven. `None` when both read alike: no target, a target without power or without the SWCLK
/// pull-down, or a mux that did not switch.
pub fn orientation_from_levels(sbu1_high: bool, sbu2_high: bool) -> Option<Orientation> {
    match (sbu1_high, sbu2_high) {
        // SWCLK (low) on SBU1: the target's SBU1 is the dongle's SBU1
        (false, true) => Some(Orientation::Normal),
        // SWCLK on the dongle's SBU2: the plug went in the other way round
        (true, false) => Some(Orientation::Swapped),
        (true, true) | (false, false) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swclk_low_on_sbu1_is_normal() {
        assert_eq!(
            orientation_from_levels(false, true),
            Some(Orientation::Normal)
        );
    }

    #[test]
    fn swclk_low_on_sbu2_is_swapped() {
        assert_eq!(
            orientation_from_levels(true, false),
            Some(Orientation::Swapped)
        );
    }

    #[test]
    fn both_alike_is_unknown() {
        // both high: nothing pulls down (no target, mux open); both low: no pull-ups win (unpowered target)
        assert_eq!(orientation_from_levels(true, true), None);
        assert_eq!(orientation_from_levels(false, false), None);
    }
}
