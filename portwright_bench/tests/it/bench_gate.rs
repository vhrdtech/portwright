//! The period count of the rev A bench image's clock record (FW-120): its firmware crate builds for the chip only.

#[path = "../../../fw/bench_b153a/src/gate.rs"]
mod gate;

use gate::{COUNTS_PER_3_PERIODS, Gate};

/// Up to `max` either way, the same on every run.
fn noise(state: &mut u32, max: i64) -> i64 {
    *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
    i64::from(*state >> 16) % (2 * max + 1) - max
}

/// Counts of `periods` for a clock `error_ppm` fast.
fn counts(periods: u64, error_ppm: i64) -> u64 {
    let ppm = (1_000_000 + error_ppm) as u64;
    periods * COUNTS_PER_3_PERIODS * ppm / 3_000_000
}

/// A second of readings of 8 periods with 300 ppm of noise, while HSI48 flips by 670 ppm between two codes: the count
/// is exact. A first gate of 4 ms that is held against the whole second miscounts most of them.
#[test]
fn a_noisy_second_is_counted_exactly() {
    let mut seed = 7;
    let mut miscounted_by_a_short_gate = 0;
    for base_ppm in [-18_500, -900, 0, 2_100, 15_500] {
        for _ in 0..20 {
            let (mut gate, mut periods, mut short) = (Gate::default(), 0, Gate::default());
            let mut code = 335;
            for reading in 0..730 {
                if noise(&mut seed, 100) > 80 {
                    code = -code;
                }
                let interval = 8 + (reading % 3 == 0) as u64;
                gate.add(counts(interval, base_ppm + code + noise(&mut seed, 300)));
                periods += interval;
                if reading == 2 {
                    short = gate;
                }
            }
            assert_eq!(gate.periods, periods, "{base_ppm}");
            let off = gate.error() / 100 - base_ppm;
            assert!(off.abs() < 400, "{base_ppm}: {off}");
            let by_short = (gate.counts * short.periods + short.counts / 2) / short.counts;
            miscounted_by_a_short_gate += (by_short != periods) as u32;
        }
    }
    assert!(
        miscounted_by_a_short_gate > 50,
        "{miscounted_by_a_short_gate}"
    );
}

/// Another task may hold the readings up, e.g., for an erase of the flash.
#[test]
fn a_late_or_repeated_capture_does_not_miscount() {
    for base_ppm in [-20_000, 0, 20_000] {
        let mut gate = Gate::default();
        gate.add(counts(24, base_ppm));
        gate.add(0);
        gate.add(counts(585, base_ppm + 800));
        assert_eq!(gate.periods, 609, "{base_ppm}");
    }
    assert_eq!(Gate::default().error(), 0);
}
