//! Counts the capture periods of a long gate. One period more or less is 170 ppm of a second, and HSI48 moves by several
//! hundred ppm while the CRS trims it, so a short gate at the start cannot tell how many periods the long one has.
//! Every capture interval is added as it comes instead: each is so short that its own number of periods is certain.
//!
//! Only `core`, and no register: `portwright_bench` tests this file on the host.

/// Three capture periods in counts of an exact clock.
pub const COUNTS_PER_3_PERIODS: u64 = 32_768;

/// The capture intervals of one gate so far.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Gate {
    /// Counts of the 64 MHz clock.
    pub counts: u64,
    /// Capture periods, 8192 of HSI48 each.
    pub periods: u64,
}

impl Gate {
    /// Adds the counts from one capture to a later one, 0 for the same one. The first interval may have 24 periods
    /// (4 ms) with a clock 2 % off. The later ones are read with the ratio so far, so one of 100 ms is still certain
    /// when the two clocks move by 800 ppm.
    pub fn add(&mut self, counts: u64) {
        let (known_counts, known_periods) = if self.periods == 0 {
            (COUNTS_PER_3_PERIODS, 3)
        } else {
            (self.counts, self.periods)
        };
        self.periods += (counts * known_periods + known_counts / 2) / known_counts;
        self.counts += counts;
    }

    /// Error of the counting clock against the captured one in 0.01 ppm, 0 for an empty gate.
    pub fn error(&self) -> i64 {
        let exact = (self.periods * COUNTS_PER_3_PERIODS) as i64;
        if exact == 0 {
            return 0;
        }
        (self.counts as i64 * 3 - exact) * 100_000_000 / exact
    }
}
