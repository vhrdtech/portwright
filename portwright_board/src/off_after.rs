//! The time after which the plug goes off by itself (`plug.vbus_off_after`, API-89): the range, a renewal, and what
//! ends it. A script that dies overnight leaves its device under test on; the countdown on the board does not need the
//! script.
//!
//! Times are microseconds since the start, 64 bits, from one clock: the firmware's ticks, so only a read divides.

use portwright_api::PowerError;
use ww_si::Millis;

/// The shortest time a host can set.
pub const OFF_AFTER_MIN: Millis<u32> = Millis::new(1_000);
/// The longest time a host can set, 24 h.
pub const OFF_AFTER_MAX: Millis<u32> = Millis::new(24 * 60 * 60 * 1_000);

/// The countdown: the time it runs out, or none.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OffAfter {
    end_us: Option<u64>,
}

impl OffAfter {
    /// No countdown, the state at a start.
    pub const fn new() -> Self {
        OffAfter { end_us: None }
    }

    /// Sets or renews the countdown to `after` from `now_us`; `None` ends it. A time out of the range changes nothing.
    pub fn set(&mut self, after: Option<Millis<u32>>, now_us: u64) -> Result<(), PowerError> {
        if let Some(after) = after
            && !(OFF_AFTER_MIN.value..=OFF_AFTER_MAX.value).contains(&after.value)
        {
            return Err(PowerError::OffAfterRange {
                min: OFF_AFTER_MIN,
                max: OFF_AFTER_MAX,
            });
        }
        self.end_us = after.map(|after| now_us.saturating_add(u64::from(after.value) * 1_000));
        Ok(())
    }

    /// Ends the countdown: a write of `ForceOff` does. Returns whether one ran.
    pub fn clear(&mut self) -> bool {
        self.end_us.take().is_some()
    }

    /// The time left, rounded up to a millisecond; 0 between the end and [`OffAfter::take_due`]; `None` without a countdown.
    pub fn left(&self, now_us: u64) -> Option<Millis<u32>> {
        self.end_us.map(|end| {
            // at most OFF_AFTER_MAX, which 32 bits hold
            Millis::new(end.saturating_sub(now_us).div_ceil(1_000) as u32)
        })
    }

    /// When the countdown runs out.
    pub fn end_us(&self) -> Option<u64> {
        self.end_us
    }

    /// Whether the countdown has run out by `now_us`, `true` once: it ends the countdown.
    pub fn take_due(&mut self, now_us: u64) -> bool {
        let is_due = self.end_us.is_some_and(|end| end <= now_us);
        if is_due {
            self.end_us = None;
        }
        is_due
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `ms` on the clock.
    const fn at(ms: u64) -> u64 {
        ms * 1_000
    }

    fn ms(value: u32) -> Option<Millis<u32>> {
        Some(Millis::new(value))
    }

    #[test]
    fn runs_out_once() {
        let mut off = OffAfter::new();
        assert_eq!((off.left(at(0)), off.take_due(u64::MAX)), (None, false));
        off.set(ms(5_000), at(100)).unwrap();
        assert_eq!(off.left(at(100)), ms(5_000));
        assert_eq!(off.left(at(5_099)), ms(1));
        assert_eq!(off.left(at(5_099) + 1), ms(1), "never 0 before the end");
        assert!(!off.take_due(at(5_099)));
        assert_eq!(off.left(at(6_000)), ms(0));
        assert!(off.take_due(at(5_100)));
        assert!(!off.take_due(at(5_100)), "only once");
        assert_eq!(off.left(at(5_100)), None);
    }

    #[test]
    fn a_new_write_counts_from_its_own_time() {
        let mut off = OffAfter::new();
        off.set(ms(5_000), at(0)).unwrap();
        off.set(ms(2_000), at(4_999)).unwrap();
        assert!(!off.take_due(at(6_998)));
        assert_eq!(off.end_us(), Some(at(6_999)));
        off.set(None, at(6_998)).unwrap();
        assert!(!off.take_due(at(6_999)));
    }

    #[test]
    fn clear_says_whether_one_ran() {
        let mut off = OffAfter::new();
        assert!(!off.clear());
        off.set(ms(1_000), at(0)).unwrap();
        assert!(off.clear());
        assert!(!off.take_due(at(1_000)));
    }

    #[test]
    fn a_time_out_of_the_range_leaves_the_old_one() {
        let mut off = OffAfter::new();
        off.set(ms(1_000), at(0)).unwrap();
        for wrong in [0, 999, 86_400_001, u32::MAX] {
            let refused = off.set(ms(wrong), at(500)).unwrap_err();
            assert_eq!(
                refused,
                PowerError::OffAfterRange {
                    min: OFF_AFTER_MIN,
                    max: OFF_AFTER_MAX,
                }
            );
        }
        assert_eq!(off.end_us(), Some(at(1_000)));
        off.set(ms(86_400_000), at(0)).unwrap();
        assert_eq!(off.left(at(0)), ms(86_400_000));
    }
}
