//! The trip delay of an `Auto` mode (FW-114): the time after a switch-on in which the guard ([`crate::power::Switch`])
//! does not judge the current, so that the input capacitors of a healthy device do not trip a low limit.
//!
//! The guard checks the peaks of one ADC update, about 15 ms, so an update that began before the delay was over can
//! still hold the inrush. The first one judged is the first that began after it: a current still too high trips one to
//! two updates after the delay, and a delay shorter than an update acts like one that ends with the update.

/// The longest trip delay, ms. Bulk capacitors charge within a few milliseconds and a converter's soft start takes
/// tens; what draws more for longer than 1 s is the device's load, and needs a higher limit. The bound also keeps a
/// mistaken unit (50 s for 50 ms) from leaving the limit off.
pub const MAX_TRIP_DELAY_MS: u32 = 1_000;

/// A `trip_delay` of `ms` in us, `None` above [`MAX_TRIP_DELAY_MS`].
pub const fn delay_us(ms: u32) -> Option<u32> {
    if ms > MAX_TRIP_DELAY_MS {
        None
    } else {
        Some(ms * 1_000)
    }
}

/// How long a switch has been on, as its ADC updates see it. Times are counts of a free-running microsecond counter;
/// they are compared only within the longest delay, so its wrap does not matter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SwitchOn {
    at_us: u32,
    /// The time since `at_us` at the last update; stops at the longest delay.
    seen_us: u32,
}

impl SwitchOn {
    /// Switched on at `now_us`.
    pub const fn at(now_us: u32) -> Self {
        SwitchOn {
            at_us: now_us,
            seen_us: 0,
        }
    }

    /// One ADC update, which ended at `now_us`. Returns how long after the switch-on it began: the time of the update
    /// before it, 0 for the first.
    pub fn update(&mut self, now_us: u32) -> u32 {
        let began_us = self.seen_us;
        let longest_us = MAX_TRIP_DELAY_MS * 1_000;
        if began_us < longest_us {
            self.seen_us = now_us.wrapping_sub(self.at_us).min(longest_us);
        }
        began_us
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::{ModeError, Refusal, Sample, Switch, volt};
    use portwright_api::{GuardTrip, PowerError, VbusMode, VbusState};
    use ww_si::{Ampere, Millis, Second, Watt};

    /// One ADC update, us.
    const UPDATE_US: u32 = 15_000;

    const OVER_CURRENT: VbusState = VbusState::Tripped(GuardTrip::OverCurrent);

    /// 5.5 V and `ma`, with the power of both.
    fn auto(ma: i32, delay_ms: u32) -> VbusMode {
        VbusMode::Auto {
            max_voltage: volt(5_500),
            max_current: Ampere::milli(ma),
            max_power: Watt::milli(ma * 11 / 2),
            trip_delay: Millis::new(delay_ms),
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

    /// Switched on in `mode` at `now_us`.
    fn on(mode: VbusMode, now_us: u32) -> Switch {
        let mut sw = Switch::new(true);
        sw.set_mode(mode, s(5_000, 0), now_us)
            .expect("5 V is under the limit");
        sw
    }

    /// Feeds updates with `ma` from the one that ends at `from_us` until the switch goes off, at most 100. Returns when
    /// the one that cut it ended.
    fn cut_at(sw: &mut Switch, ma: i32, from_us: u32) -> Option<u32> {
        (0..100)
            .map(|n| from_us.wrapping_add(n * UPDATE_US))
            .find(|now_us| sw.on_sample(s(5_000, ma), false, *now_us))
    }

    #[test]
    fn without_a_delay_the_first_update_trips() {
        let mut sw = on(auto(300, 0), 7_000);
        assert_eq!(cut_at(&mut sw, 900, 10_000), Some(10_000));
        assert_eq!(sw.state(), OVER_CURRENT);
    }

    #[test]
    fn trips_right_after_the_delay() {
        // the update that ends at 60 ms began before 50 ms: the next one is judged
        let mut sw = on(auto(300, 50), 0);
        assert_eq!(cut_at(&mut sw, 900, UPDATE_US), Some(75_000));
        assert_eq!(sw.state(), OVER_CURRENT);
        // over the power limit alone: it waits with the current
        let mode = VbusMode::Auto {
            max_voltage: volt(5_500),
            max_current: Ampere::milli(3_000),
            max_power: Watt::milli(1_000),
            trip_delay: Millis::new(50),
        };
        let mut sw = on(mode, 0);
        assert_eq!(cut_at(&mut sw, 900, UPDATE_US), Some(75_000));
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::OverPower));
    }

    #[test]
    fn an_inrush_within_the_delay_does_not_trip() {
        let mut sw = on(auto(300, 20), 0);
        assert!(!sw.on_sample(s(5_000, 2_900), false, 15_000), "the inrush");
        assert!(!sw.on_sample(s(5_000, 2_900), false, 30_000), "its tail");
        assert_eq!(cut_at(&mut sw, 200, 45_000), None);
        assert!(sw.enabled(), "a healthy board stays on");
    }

    #[test]
    fn a_delay_below_an_update_covers_the_update_it_ends_in() {
        let mut sw = on(auto(300, 1), 14_000);
        assert!(!sw.on_sample(s(5_000, 2_900), false, 14_500), "0.5 ms in");
        assert!(
            !sw.on_sample(s(5_000, 2_900), false, 29_500),
            "it ends here"
        );
        assert!(sw.on_sample(s(5_000, 2_900), false, 44_500), "judged");
    }

    #[test]
    fn a_second_switch_on_starts_it_again() {
        let mut sw = on(auto(300, 50), 0);
        assert_eq!(cut_at(&mut sw, 900, UPDATE_US), Some(75_000));
        // a mode write after the trip
        sw.set_mode(auto(300, 50), s(5_000, 0), 1_000_000)
            .expect("re-armed");
        assert_eq!(cut_at(&mut sw, 200, 1_015_000), None);
        // the on edge of a cycle
        let (_, token) = sw
            .cycle_start(&Second::milli(100))
            .expect("the switch is on");
        assert_eq!(
            sw.cycle_end(token, s(5_000, 0), 3_000_000),
            Ok(VbusState::On)
        );
        assert_eq!(cut_at(&mut sw, 900, 3_015_000), Some(3_075_000));
    }

    #[test]
    fn a_changed_limit_while_on_does_not_start_it_again() {
        let mut sw = on(auto(1_000, 50), 0);
        assert_eq!(cut_at(&mut sw, 900, UPDATE_US), None);
        sw.set_mode(auto(300, 50), s(5_000, 900), 1_502_000)
            .expect("a lower limit");
        assert_eq!(cut_at(&mut sw, 900, 1_515_000), Some(1_515_000));
        // within the delay it counts from the switch-on, with the new delay
        let mut sw = on(auto(1_000, 500), 0);
        assert!(!sw.on_sample(s(5_000, 900), false, 15_000), "under it");
        sw.set_mode(auto(300, 50), s(5_000, 900), 20_000)
            .expect("a lower limit");
        assert_eq!(cut_at(&mut sw, 900, 30_000), Some(75_000));
    }

    #[test]
    fn everything_else_acts_at_once() {
        let over_voltage = VbusState::Tripped(GuardTrip::OverVoltage);
        let mut sw = on(auto(300, 1_000), 0);
        assert!(sw.on_sample(s(5_600, 0), false, 1_000), "over voltage");
        assert_eq!(sw.state(), over_voltage);
        let mut sw = on(auto(300, 1_000), 0);
        assert!(sw.hardware_cut(), "the comparator");
        let mut sw = on(auto(300, 1_000), 0);
        assert!(!sw.on_sample(s(5_000, 0), true, 1_000), "debounced");
        assert!(sw.on_sample(s(5_000, 0), true, 16_000), "the load switch");
        assert_eq!(sw.state(), VbusState::Fault);
        let mut sw = Switch::new(true).block_reverse();
        sw.set_mode(auto(300, 1_000), s(5_000, 0), 0)
            .expect("5 V is under the limit");
        let reverse = s(5_000, 0).map(|s| Sample {
            plug_above: Some(crate::power::PlugAbove {
                plug_mv: 9_000,
                vbus_mv: 5_000,
            }),
            ..s
        });
        assert!(sw.on_sample(reverse, false, 1_000), "reverse power");
        assert_eq!(sw.state(), VbusState::Tripped(GuardTrip::ReversePower));
    }

    #[test]
    fn the_counters_wrap_does_not_matter() {
        let start = u32::MAX - 20_000;
        let mut sw = on(auto(300, 50), start);
        let cut = cut_at(&mut sw, 900, start.wrapping_add(UPDATE_US));
        assert_eq!(cut, Some(start.wrapping_add(75_000)));
        // on for more than one wrap: the delay stays over
        let mut on_for_long = SwitchOn::at(0);
        for now_us in [600_000, 1_200_000, u32::MAX, 5_000] {
            on_for_long.update(now_us);
        }
        assert_eq!(on_for_long.update(20_000), 1_000_000);
    }

    #[test]
    fn longer_than_a_second_is_refused() {
        let mut sw = Switch::new(true);
        sw.set_mode(auto(300, 1_000), s(5_000, 0), 0)
            .expect("the longest one");
        let refused = sw.set_mode(auto(300, 1_001), s(5_000, 0), 0);
        assert_eq!(refused, Err(ModeError::TripDelayAbove));
        assert_eq!(sw.mode(), &auto(300, 1_000), "nothing changed");
        assert_eq!(
            Refusal::from(ModeError::TripDelayAbove),
            Refusal::Power(PowerError::InvalidMode)
        );
    }
}
