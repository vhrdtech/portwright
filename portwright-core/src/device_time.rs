//! Device times in full width. The dongle stamps events with the low 32 bits of its µs clock, which start over every
//! 71.6 min. `clock.now` ([crate::levels::Device::now]) is to read the whole clock, but firmware answers the low 32
//! bits there too (FW-124).

use std::time::{Duration, Instant};

use ww_si::{Overflow, Prefix, Rounding, Second};

/// One turn of the 32-bit µs clock.
const WRAP_US: u64 = 1 << 32;

/// The low 32 bits of `time` in µs, as the dongle stamps events. `None` for a time that is no number.
pub(crate) fn low_us(time: &Second) -> Option<u32> {
    time.to_in::<u32>(Prefix::Micro, Rounding::Floor, Overflow::Wrap)
}

/// How long after `start_us` the wrapping clock read `low_us`, negative for before: right within 35.8 min either way.
pub(crate) fn since_us(low_us: u32, start_us: u32) -> i32 {
    #[expect(
        clippy::cast_possible_wrap,
        reason = "a wrapping difference read as signed: before or after"
    )]
    let since_us = low_us.wrapping_sub(start_us) as i32;
    since_us
}

/// The full time with the low bits `low_us` that is nearest to `near_us`, and not before the dongle's start.
pub(crate) fn nearest_us(low_us: u32, near_us: u64) -> u64 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the low 32 bits, as the dongle's wrapping clock has them"
    )]
    let since_us = i64::from(since_us(low_us, near_us as u32));
    match near_us.checked_add_signed(since_us) {
        Some(full_us) => full_us,
        // before the start: one turn later
        None => near_us.saturating_add_signed(since_us.saturating_add_unsigned(WRAP_US)),
    }
}

/// The dongle's clock as this host follows it: one reading, moved on by the host's own clock. It gives the times
/// of all streams of the dongle in full width, however long a stream was quiet and without another request.
///
/// The count starts with the dongle, if `clock.now` reads in full width. Firmware answers 32 bits (FW-124): the count
/// then starts at the last turn before the reading.
///
/// An event must be taken within 35 min of its edge, or its time is off by a turn of 71.6 min. The two clocks may
/// drift apart by as much before that matters: over half a year at 100 ppm.
#[derive(Clone, Debug)]
pub struct DeviceClock {
    device_us: u64,
    /// When the dongle's clock read `device_us`.
    read_at: Instant,
}

impl DeviceClock {
    /// The dongle's clock read `now` at `read_at`. `None` for a time that is no number.
    pub(crate) fn new(now: &Second, read_at: Instant) -> Option<Self> {
        let device_us = now.to_in::<u64>(Prefix::Micro, Rounding::Floor, Overflow::Checked)?;
        Some(DeviceClock { device_us, read_at })
    }

    /// Time of an event taken now, in s since the dongle started. `None` for a time that is no number.
    pub fn time_s(&mut self, time: &Second) -> Option<f64> {
        self.time_s_at(time, Instant::now())
    }

    /// [Self::time_s] of an event taken at `taken_at`.
    pub(crate) fn time_s_at(&mut self, time: &Second, taken_at: Instant) -> Option<f64> {
        let waited = taken_at.saturating_duration_since(self.read_at);
        let waited_us = u64::try_from(waited.as_micros()).unwrap_or(u64::MAX);
        let now_us = self.device_us.saturating_add(waited_us);
        let full_us = nearest_us(low_us(time)?, now_us);
        // no event is from the future: the host's clock stood still (a suspend) or runs slower
        if full_us > now_us {
            self.device_us = full_us;
            self.read_at = taken_at;
        }
        Some(Duration::from_micros(full_us).as_secs_f64())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: Duration = Duration::from_secs(60);

    fn stamp(full_us: u64) -> Second {
        Second::micro(full_us as u32)
    }

    fn assert_time(clock: &mut DeviceClock, full_us: u64, taken_at: Instant) {
        let t_s = clock
            .time_s_at(&stamp(full_us), taken_at)
            .expect("a number");
        assert_eq!((t_s * 1e6).round() as u64, full_us);
    }

    #[test]
    fn nearest_is_never_before_the_start() {
        for (low, near, full) in [
            (5, 3 * WRAP_US + 7, 3 * WRAP_US + 5),
            (u32::MAX, 3 * WRAP_US + 7, 3 * WRAP_US - 1),
            (7, 3 * WRAP_US - 1, 3 * WRAP_US + 7),
            (u32::MAX, 7, WRAP_US - 1),
        ] {
            assert_eq!(nearest_us(low, near), full, "{low} near {near}");
        }
    }

    /// Quiet for longer than half a turn, a turn, and several: the host's clock says which turn it is.
    #[test]
    fn a_long_silence_keeps_the_turn() {
        let at = Instant::now();
        let start_us = 3 * WRAP_US - 1_000_000;
        let mut clock = DeviceClock::new(&Second::micro(start_us), at).expect("a number");
        for minutes in [0, 1, 40, 80, 60 * 24] {
            let waited = MIN * minutes;
            let edge_us = start_us + waited.as_micros() as u64;
            assert_time(&mut clock, edge_us, at + waited);
            // left on the host for 30 min
            assert_time(&mut clock, edge_us, at + waited + 30 * MIN);
        }
    }

    /// The host's clock stood still for 30 min, three times: each event brings it up to the dongle's again.
    #[test]
    fn a_slow_host_clock_catches_up() {
        let at = Instant::now();
        let mut clock = DeviceClock::new(&Second::micro(0u64), at).expect("a number");
        for n in 1..=3 {
            assert_time(&mut clock, n * 30 * 60_000_000, at);
        }
    }
}
