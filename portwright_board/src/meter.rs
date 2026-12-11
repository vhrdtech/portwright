//! The meter's decimated samples (API-71): `meter.reading` observed in `Samples` mode with an `every` sends one row
//! per interval, the mean of every ADC sequence since the row before, so the rows keep the charge of the
//! interval and no peak between two rows is lost to aliasing. With `every` 0 each row is one sequence.

use core::num::NonZeroU32;

/// Most sequences one mean adds up exactly: about 21 s of 622 us sequences. The sums of VBUS_IN (below 32 V)
/// and of the current (below 32 A) stay within an `i32` up to it.
pub const MEAN_SEQUENCES_MAX: u32 = 1 << 15;

const MEAN_SEQUENCES_MAX_NZ: NonZeroU32 = match NonZeroU32::new(MEAN_SEQUENCES_MAX) {
    Some(n) => n,
    None => panic!("MEAN_SEQUENCES_MAX is not zero"),
};

/// The mean of the sequences since the last row taken, in integer mV and mA.
///
/// An interval longer than [`MEAN_SEQUENCES_MAX`] sequences gives each sequence past it the weight of one of
/// that many: the mean then follows the newest sequences, as a moving mean does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntervalMean {
    sum_mv: i32,
    sum_ma: i32,
    /// Sequences in the sums, at most [`MEAN_SEQUENCES_MAX`]
    n: u32,
}

impl IntervalMean {
    /// No sequence yet.
    pub const fn new() -> Self {
        IntervalMean {
            sum_mv: 0,
            sum_ma: 0,
            n: 0,
        }
    }

    /// Adds one sequence's VBUS_IN and current, then answers the mean of all since the last [`Self::clear`]
    /// in mV and mA, rounded to the nearest.
    pub fn add(&mut self, mv: i32, ma: i32) -> (i32, i32) {
        if self.n >= MEAN_SEQUENCES_MAX {
            // one sequence's worth of the mean makes room for the new one
            self.sum_mv -= mean_of(self.sum_mv, MEAN_SEQUENCES_MAX_NZ);
            self.sum_ma -= mean_of(self.sum_ma, MEAN_SEQUENCES_MAX_NZ);
            self.n = MEAN_SEQUENCES_MAX - 1;
        }
        self.sum_mv = self.sum_mv.saturating_add(mv);
        self.sum_ma = self.sum_ma.saturating_add(ma);
        let n = NonZeroU32::MIN.saturating_add(self.n);
        self.n = n.get();
        (mean_of(self.sum_mv, n), mean_of(self.sum_ma, n))
    }

    /// The row was taken: the next mean starts from the next sequence.
    pub fn clear(&mut self) {
        *self = Self::new();
    }
}

/// `sum / n` rounded to the nearest, halves away from zero. `n` is at most [`MEAN_SEQUENCES_MAX`], so adding
/// `n / 2` to the magnitude of `sum` (at most 2^31) stays within a `u32`.
fn mean_of(sum: i32, n: NonZeroU32) -> i32 {
    let q = (sum.unsigned_abs() + n.get() / 2) / n;
    #[expect(
        clippy::cast_possible_wrap,
        reason = "at most 2^31: i32::MIN when negated, the mean of a sum at i32::MIN over one sequence"
    )]
    let q = q as i32;
    if sum >= 0 { q } else { q.wrapping_neg() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_sequence_is_its_own_mean() {
        let mut m = IntervalMean::new();
        assert_eq!(m.add(5_123, -42), (5_123, -42));
        m.clear();
        assert_eq!(m.add(0, 7), (0, 7));
    }

    #[test]
    fn the_mean_covers_every_sequence_since_the_clear() {
        let mut m = IntervalMean::new();
        // a 1-sequence pulse of 100 mA in 16 sequences of 0 mA: a decimated reading keeps its charge
        for k in 0..15 {
            assert_eq!(m.add(5_000, 0).1, 0, "sequence {k}");
        }
        assert_eq!(m.add(5_000, 100), (5_000, 6), "100 / 16 = 6.25");
        m.clear();
        assert_eq!(m.add(5_000, 20), (5_000, 20), "a new interval");
    }

    #[test]
    fn rounds_to_the_nearest_both_ways() {
        let mut m = IntervalMean::new();
        m.add(1, 1);
        assert_eq!(m.add(2, -4), (2, -2), "1.5 up, -1.5 down");
        let mut m = IntervalMean::new();
        m.add(0, 0);
        m.add(0, 0);
        assert_eq!(m.add(1, -1), (0, 0), "a third rounds to 0");
    }

    #[test]
    fn a_long_interval_follows_the_newest_sequences() {
        let mut m = IntervalMean::new();
        for _ in 0..MEAN_SEQUENCES_MAX {
            m.add(30_000, 30_000);
        }
        assert_eq!(
            m.add(30_000, -30_000),
            (30_000, 29_998),
            "no overflow at the cap"
        );
        for _ in 0..(10 * MEAN_SEQUENCES_MAX) {
            m.add(5_000, 10);
        }
        let (mv, ma) = m.add(5_000, 10);
        assert!((5_000..5_100).contains(&mv), "{mv}");
        assert!((10..20).contains(&ma), "{ma}");
    }
}
