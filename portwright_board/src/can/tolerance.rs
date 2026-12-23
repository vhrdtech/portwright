//! How far the clocks of two CAN nodes may be apart for a bit timing (FW-36).
//!
//! ISO 11898-1 bounds the clock error `df` of a node by what one resynchronization has to make up for. The conditions
//! are 1 to 5 of A. Mutter, "Robustness of a CAN FD bus system", 14th iCC 2013. Each allows both nodes `df` in opposite
//! directions, so between two nodes the sum of their errors counts, against `2 x df`.

use ww_can_bus::BitTiming;

/// Largest error of this board's CAN clock while [`super::trim`] says it is usable, ppm.
///
/// | Part | ppm |
/// |---|---|
/// | Error left before a step is taken ([`super::trim::STEP_AT_PPM`]) | 2200 |
/// | Start-of-frame of the computer (USB 2.0, 7.1.11) | 500 |
/// | HSI16's wander with the noise of the measurement: three standard deviations of 400 over 10 s, measured | 1200 |
/// | Drift with temperature while the start-of-frame is gone ([`super::trim::HOLD_KELVIN`]) | 500 |
/// | Sum | 4400 |
///
/// With a start-of-frame an average a second follows the wander: 650 instead of 1200, no drift, 3350 in all. The wander
/// is from one chip at 31 °C (B153A, 23 Dec 2026).
// TODO(FW-36): measure the wander on rev B boards, also while they warm up
pub const OWN_PPM: u32 = 4_500;
/// Error allowed for the other node, ppm: a node on a ceramic resonator of 0.3 %.
pub const OTHER_PPM: u32 = 3_000;

/// Whether a node of [`OTHER_PPM`] and this board understand each other at this timing.
pub fn carries(nominal: &BitTiming, data: Option<&BitTiming>) -> bool {
    2 * node_ppm(nominal, data) >= OWN_PPM + OTHER_PPM
}

/// One phase in clock periods.
struct Phase {
    bit: u32,
    /// The shorter phase segment. The propagation segment is part of `seg1`, so `seg2` is the shorter one from a sample
    /// point of 50 % up.
    shorter: u32,
    seg2: u32,
    sjw: u32,
    prescaler: u32,
}

impl Phase {
    fn new(bt: &BitTiming) -> Phase {
        let prescaler = u32::from(bt.prescaler.get());
        let seg1 = u32::from(bt.seg1.get());
        let seg2 = u32::from(bt.seg2.get());
        Phase {
            bit: (1 + seg1 + seg2) * prescaler,
            shorter: seg1.min(seg2) * prescaler,
            seg2: seg2 * prescaler,
            sjw: u32::from(bt.sjw.get()) * prescaler,
            prescaler,
        }
    }
}

/// `df` of the bit timing: the clock error each of two nodes may have, ppm, rounded down.
pub fn node_ppm(nominal: &BitTiming, data: Option<&BitTiming>) -> u32 {
    let a = Phase::new(nominal);
    // one resynchronization in 10 bits, and an error flag after a sampled bit 13 bits past the last edge
    let classic = ppm(a.sjw, 20 * a.bit).min(ppm(a.shorter, 2 * (13 * a.bit - a.seg2)));
    let Some(data) = data else {
        return classic;
    };
    let d = Phase::new(data);
    // the same in the data phase, then across both switches of the bit rate
    let steps = d
        .sjw
        .saturating_sub(a.prescaler.saturating_sub(d.prescaler));
    classic
        .min(ppm(d.sjw, 20 * d.bit))
        .min(ppm(a.shorter, 2 * (6 * d.bit - d.seg2 + 7 * a.bit)))
        .min(ppm(steps, 2 * (2 * a.bit - a.seg2 + d.seg2 + 4 * d.bit)))
}

/// `num / den` in ppm without a 64 bit division. `num` is at most 128 quanta of 512 clock periods, `den` below 2^22.
fn ppm(num: u32, den: u32) -> u32 {
    if den == 0 {
        return 0;
    }
    let scaled = num * 1_000;
    scaled / den * 1_000 + scaled % den * 1_000 / den
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::can::{CLOCK_HZ, DATA, NOMINAL, rate_segments};

    fn sum_ppm(nominal: u32, data: Option<u32>, sample_point: u16) -> u32 {
        let a = rate_segments(CLOCK_HZ, nominal, sample_point, &NOMINAL).unwrap();
        let d = data.map(|r| rate_segments(CLOCK_HZ, r, sample_point, &DATA).unwrap());
        2 * node_ppm(&a, d.as_ref())
    }

    /// The sums the book names (docs): what both nodes may be apart, at 80 % and 75 %.
    #[test]
    fn the_sums_of_the_usual_rates() {
        for (nominal, data, at_80, at_75) in [
            (500_000, None, 15_625, 19_607),
            (1_000_000, None, 15_625, 19_607),
            (500_000, Some(2_000_000), 15_625, 19_607),
            (1_000_000, Some(5_000_000), 15_625, 19_230),
        ] {
            let got = (sum_ppm(nominal, data, 800), sum_ppm(nominal, data, 750));
            assert!(got.0.abs_diff(at_80) <= 2, "{nominal} {data:?}: {got:?}");
            assert!(got.1.abs_diff(at_75) <= 2, "{nominal} {data:?}: {got:?}");
            assert!(got.0 > OWN_PPM + OTHER_PPM);
        }
    }

    /// The clocks of this board and of another node leave the common rates usable (FW-36).
    #[test]
    fn the_common_rates_are_carried() {
        for (nominal, data) in [
            (125_000, None),
            (250_000, None),
            (500_000, None),
            (1_000_000, None),
            (500_000, Some(2_000_000)),
            (1_000_000, Some(2_000_000)),
            (1_000_000, Some(5_000_000)),
        ] {
            for sample_point in [750, 800] {
                let sum = sum_ppm(nominal, data, sample_point);
                assert!(
                    sum >= 2 * (OWN_PPM + OTHER_PPM),
                    "{nominal} {data:?} at {sample_point}: {sum}"
                );
            }
        }
    }

    #[test]
    fn a_fast_data_phase_behind_a_slow_arbitration_is_refused() {
        let carried = |nominal, data| {
            let a = rate_segments(CLOCK_HZ, nominal, 800, &NOMINAL).unwrap();
            let d = rate_segments(CLOCK_HZ, data, 800, &DATA).unwrap();
            carries(&a, Some(&d))
        };
        assert!(carried(125_000, 1_000_000));
        assert!(!carried(125_000, 2_000_000));
        assert!(!carried(125_000, 5_000_000));
        assert!(carried(500_000, 5_000_000));
        assert!(!carried(500_000, 8_000_000));
        assert!(carried(1_000_000, 8_000_000));
    }

    #[test]
    fn a_late_sample_point_or_a_short_jump_costs_tolerance() {
        let bt = rate_segments(CLOCK_HZ, 1_000_000, 875, &NOMINAL).unwrap();
        assert!(node_ppm(&bt, None).abs_diff(4_854) <= 2);
        let short = BitTiming {
            sjw: ww_si::Fixed::new(1),
            ..bt
        };
        assert!(!carries(&short, None));
    }

    #[test]
    fn the_slowest_timing_does_not_overflow() {
        let bt = BitTiming {
            prescaler: ww_can_bus::Prescaler::new(512),
            seg1: ww_si::Fixed::new(256),
            seg2: ww_si::Fixed::new(128),
            sjw: ww_si::Fixed::new(128),
        };
        let data = BitTiming {
            prescaler: ww_can_bus::Prescaler::new(32),
            seg1: ww_si::Fixed::new(32),
            seg2: ww_si::Fixed::new(16),
            sjw: ww_si::Fixed::new(16),
        };
        assert!(node_ppm(&bt, None) > 10_000);
        assert_eq!(node_ppm(&bt, Some(&data)), 47, "sjw eaten by the switch");
    }
}
