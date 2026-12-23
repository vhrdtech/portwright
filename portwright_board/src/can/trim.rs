//! The trim of HSI16 for CAN (FW-36), as pure logic: readings in, one trim step or none out.
//!
//! The board has no crystal, and the CAN clock can only come from HSI16. HSI16 is off by up to 1.9 %, too much for CAN.
//! The start-of-frame of the computer's USB is exact to 500 ppm, and CRS keeps HSI48 on it. So the firmware measures
//! HSI16 against HSI48 and steps HSI16's trim while it is too far off.
//!
//! # Budget
//!
//! | Part | ppm |
//! |---|---|
//! | Error left before a step is taken ([`STEP_AT_PPM`]) | 2200 |
//! | Start-of-frame of the computer (USB 2.0, 7.1.11) | 500 |
//! | Measurement, and drift until the next one | 300 |
//! | Drift while the start-of-frame is gone ([`HOLD_KELVIN`]) | 500 |
//! | Sum: [`super::tolerance::OWN_PPM`] | 3500 |
//!
//! # Steps
//!
//! A step is 0.2 to 0.4 % (DS13560 rev 6, table 44). From 0.22 % off it lands at most 0.18 % off on the other side,
//! which is below [`STEP_AT_PPM`]: no step is taken back. Steps come one at a time, each after a new average. The
//! frequency jumps by several percent where the calibration code passes a multiple of 64, so no step goes there.

/// Steps from this error on. More than half of the largest step, so the next step is never the way back.
pub const STEP_AT_PPM: i32 = 2_200;
/// Largest trim step, ppm (DS13560 rev 6, table 44).
pub const STEP_MAX_PPM: i32 = 4_000;
const _: () = assert!(STEP_MAX_PPM - STEP_AT_PPM < STEP_AT_PPM);
/// The clock counts as lost from this average on: the step is overdue.
const LOST_PPM: i32 = STEP_AT_PPM + 300;

/// Die temperature change after which the drift part of the budget is used up. HSI16 moves by up to 2 % from 0 to 85 °C
/// (DS13560 rev 6, table 44), 235 ppm/K: 500 ppm are 2.1 K.
pub const HOLD_KELVIN: i16 = 2;
/// Longest time without a start-of-frame the last trim is trusted. The die follows the board within seconds, so a
/// reading of its temperature that is older says little.
pub const HOLD_MS: u32 = 10_000;

/// Readings behind one decision. A single one has a standard deviation of 215 ppm, 390 at most (B153A), so three of the
/// average's are 160 ppm, 290 at most: within the budget's 300.
const AVERAGE: u8 = 16;
/// Between two readings while the clock is not locked, ms. Each spans a start-of-frame of its own.
const FAST_MS: u32 = 2;
/// Between two readings on a locked clock, ms: a decision a second.
const SLOW_MS: u32 = 62;
/// A reading further off than this is no HSI16. Low enough that [`relative_ppm`] cannot take one period too many for an
/// error.
const PLAUSIBLE_PPM: i32 = 30_000;

/// What the CAN clock is good for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Clock {
    /// Never within the budget since the start, or no longer: nothing may be sent.
    Lost,
    /// Measured and within the budget.
    Locked,
    /// No start-of-frame, still within the budget.
    Held,
}

impl Clock {
    /// Frames may be sent.
    pub fn is_usable(self) -> bool {
        self != Clock::Lost
    }
}

/// One reading.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    pub now_ms: u32,
    /// Error of HSI16 against the start-of-frame, positive when fast; `None` without one.
    pub error_ppm: Option<i32>,
    /// 0.01 °C; `None` before the first measurement.
    pub die_cdeg: Option<i16>,
    /// `RCC_ICSCR.HSICAL`: the factory calibration plus the trim.
    pub calibration: u8,
    /// `RCC_ICSCR.HSITRIM`, 7 bits.
    pub trim: u8,
}

/// The state between readings.
#[derive(Clone, Debug)]
pub struct Trim {
    clock: Clock,
    sum_ppm: i32,
    readings: u8,
    /// The last average on a locked clock: when, and how warm the die was.
    locked_at: Option<(u32, i16)>,
}

impl Default for Trim {
    fn default() -> Self {
        Self::new()
    }
}

impl Trim {
    pub const fn new() -> Trim {
        Trim {
            clock: Clock::Lost,
            sum_ppm: 0,
            readings: 0,
            locked_at: None,
        }
    }

    pub fn clock(&self) -> Clock {
        self.clock
    }

    /// How long to wait for the next reading, ms.
    pub fn interval_ms(&self) -> u32 {
        if self.clock == Clock::Locked {
            SLOW_MS
        } else {
            FAST_MS
        }
    }

    /// Takes a reading and answers the new value of `HSITRIM`, `None` to leave it.
    pub fn read(&mut self, r: &Reading) -> Option<u8> {
        let Some(error) = r.error_ppm.filter(|e| e.abs() <= PLAUSIBLE_PPM) else {
            self.restart();
            self.clock = self.held(r);
            return None;
        };
        self.sum_ppm += error;
        self.readings += 1;
        if self.readings < AVERAGE {
            // a returning start-of-frame proves nothing before the first average
            if self.clock == Clock::Held {
                self.clock = self.held(r);
            }
            return None;
        }
        let average = self.sum_ppm / i32::from(AVERAGE);
        self.restart();
        if average.abs() < LOST_PPM {
            self.clock = Clock::Locked;
            self.locked_at = r.die_cdeg.map(|t| (r.now_ms, t));
        } else {
            self.clock = Clock::Lost;
            self.locked_at = None;
        }
        if average.abs() < STEP_AT_PPM {
            return None;
        }
        step(r, average < 0)
    }

    fn restart(&mut self) {
        self.sum_ppm = 0;
        self.readings = 0;
    }

    fn held(&self, r: &Reading) -> Clock {
        let (Some((at_ms, at_cdeg)), Some(cdeg)) = (self.locked_at, r.die_cdeg) else {
            return Clock::Lost;
        };
        // stays lost: only a new average brings the clock back
        let within = self.clock != Clock::Lost
            && r.now_ms.wrapping_sub(at_ms) < HOLD_MS
            && i32::from(cdeg).abs_diff(i32::from(at_cdeg)) < HOLD_KELVIN as u32 * 100;
        if within { Clock::Held } else { Clock::Lost }
    }
}

/// The trim one step up (faster) or down, unless the calibration code would pass a multiple of 64 or the trim is at
/// its end.
fn step(r: &Reading, faster: bool) -> Option<u8> {
    const BLOCK: u8 = 64;
    let (trim, calibration) = if faster {
        (r.trim.checked_add(1)?, r.calibration.checked_add(1)?)
    } else {
        (r.trim.checked_sub(1)?, r.calibration.checked_sub(1)?)
    };
    (trim < 128 && calibration / BLOCK == r.calibration / BLOCK).then_some(trim)
}

/// TIM14 captures every 8th period of HSI48 / 1024 (MCO) at 64 MHz of HSI16: 512/3 us, 32768/3 counts.
const COUNTS_X3: i32 = 32_768;
/// Most capture periods between two readings that [`relative_ppm`] can tell apart.
pub const MAX_PERIODS: u32 = 12;

/// The capture periods in `elapsed_us`, to the nearest.
pub fn periods(elapsed_us: u32) -> u32 {
    (elapsed_us.min(1_000_000) * 3 + 256) / 512
}

/// Error of HSI16 against HSI48 in ppm from two values of the 16 bit capture register, about `periods` capture periods
/// apart (one more or less is found out). `None` when they are too close, too far apart or make no sense.
pub fn relative_ppm(first: u16, second: u16, periods: u32) -> Option<i32> {
    if !(4..=MAX_PERIODS).contains(&periods) {
        return None;
    }
    let delta = i32::from(second.wrapping_sub(first));
    let error = |periods: i32| {
        // the counter wraps every 65536 counts: the count nearest to what the periods give
        let nominal = periods * COUNTS_X3 / 3;
        let wraps = (nominal - delta + 32_768).div_euclid(65_536);
        let count = delta + wraps * 65_536;
        // 1e6 / 32768 = 15625 / 512; the difference is below 3 x 32768
        let off = count * 3 - periods * COUNTS_X3;
        off.clamp(-100_000, 100_000) * 15_625 / (512 * periods)
    };
    let periods = periods as i32;
    [periods, periods - 1, periods + 1]
        .into_iter()
        .map(error)
        .min_by_key(|e| e.abs())
        .filter(|e| e.abs() <= PLAUSIBLE_PPM)
}

/// Error of HSI48 against the start-of-frame in ppm, from `CRS_ISR`: `FECAP` counts of 48000 in a frame, `FEDIR` set
/// when HSI48 is slow.
pub fn hsi48_ppm(fecap: u16, slow: bool) -> i32 {
    let ppm = i32::from(fecap) * 125 / 6;
    if slow { -ppm } else { ppm }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// HSI16 of one chip: an error at trim 64, a step per trim code of its own, a factory calibration.
    struct Chip {
        base_ppm: i32,
        step_ppm: [i32; 4],
        factory: i32,
        trim: u8,
    }

    impl Chip {
        fn error(&self) -> i32 {
            let steps = i32::from(self.trim) - 64;
            let sum: i32 = (0..steps.abs())
                .map(|i| self.step_ppm[(i % 4) as usize])
                .sum();
            self.base_ppm + sum * steps.signum()
        }

        fn reading(&self, now_ms: u32, noise: i32) -> Reading {
            Reading {
                now_ms,
                error_ppm: Some(self.error() + noise),
                die_cdeg: Some(3_000),
                calibration: (self.factory + i32::from(self.trim)) as u8,
                trim: self.trim,
            }
        }
    }

    /// Noise of up to `max` ppm, the same on every run.
    fn noise(state: &mut u32, max: i32) -> i32 {
        *state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (*state >> 16) as i32 % (2 * max + 1) - max
    }

    /// Runs `readings` readings and answers the steps taken and when the clock was first locked, in ms.
    fn run(chip: &mut Chip, trim: &mut Trim, readings: u32, max_noise: i32) -> (u32, Option<u32>) {
        let (mut now, mut steps, mut locked, mut seed) = (0, 0, None, 7);
        for _ in 0..readings {
            now += trim.interval_ms();
            let before = chip.trim;
            if let Some(new) = trim.read(&chip.reading(now, noise(&mut seed, max_noise))) {
                assert_eq!(new.abs_diff(before), 1, "one step at a time");
                chip.trim = new;
                steps += 1;
            }
            if trim.clock() == Clock::Locked && locked.is_none() {
                locked = Some(now);
            }
        }
        (steps, locked)
    }

    #[test]
    fn both_ends_of_the_range_lock_and_stay() {
        for base_ppm in [-18_500, -10_000, -2_300, 0, 2_300, 10_000, 15_500] {
            for step_ppm in [
                [2_000; 4],
                [3_000; 4],
                [4_000; 4],
                [2_000, 4_000, 2_500, 3_700],
            ] {
                let mut chip = Chip {
                    base_ppm,
                    step_ppm,
                    factory: 32,
                    trim: 64,
                };
                let mut trim = Trim::new();
                let (steps, locked) = run(&mut chip, &mut trim, 200, 200);
                assert!(locked.is_some_and(|ms| ms <= 500), "{base_ppm} {locked:?}");
                assert!(steps <= 10, "{base_ppm} {step_ppm:?}: {steps}");
                assert!(chip.error().abs() <= STEP_AT_PPM + 200, "{}", chip.error());
                // and it rests there
                let (steps, _) = run(&mut chip, &mut trim, 2_000, 200);
                assert_eq!(steps, 0, "{base_ppm} {step_ppm:?}");
                assert_eq!(trim.clock(), Clock::Locked);
            }
        }
    }

    /// The noise of B153A: its average must not use more than the budget's 300 ppm, so a clock anywhere below the
    /// threshold is neither stepped nor lost.
    #[test]
    fn noisy_readings_stay_within_the_budget() {
        let mut seed = 7;
        for base_ppm in [-1_900, -1_800, 0, 1_800, 1_900] {
            let mut trim = Trim::new();
            let chip = Chip {
                base_ppm,
                step_ppm: [4_000; 4],
                factory: 32,
                trim: 64,
            };
            for i in 0..u32::from(AVERAGE) * 2_000 {
                // three of 215 ppm each way make a standard deviation of 215
                let sum: i32 = (0..3).map(|_| noise(&mut seed, 215)).sum();
                assert_eq!(
                    trim.read(&chip.reading(i * SLOW_MS, sum)),
                    None,
                    "{base_ppm}"
                );
                if i >= u32::from(AVERAGE) {
                    assert_eq!(trim.clock(), Clock::Locked, "{base_ppm}");
                }
            }
        }
    }

    #[test]
    fn a_step_never_makes_the_clock_faster_than_untrimmed() {
        let mut chip = Chip {
            base_ppm: 15_500,
            step_ppm: [4_000; 4],
            factory: 32,
            trim: 64,
        };
        let mut trim = Trim::new();
        let mut last = chip.error();
        for i in 0..400 {
            if let Some(new) = trim.read(&chip.reading(i * 10, 0)) {
                chip.trim = new;
                assert!(chip.error().abs() < last.abs());
                last = chip.error();
            }
        }
    }

    #[test]
    fn a_slow_drift_is_followed_without_losing_the_clock() {
        let mut chip = Chip {
            base_ppm: 0,
            step_ppm: [3_000; 4],
            factory: 32,
            trim: 64,
        };
        let mut trim = Trim::new();
        run(&mut chip, &mut trim, 40, 100);
        let mut steps = 0;
        for i in 0..4_000 {
            // 10 000 ppm in 1000 s
            chip.base_ppm = i * 10 / 4;
            if let Some(new) = trim.read(&chip.reading(1_000 + i as u32 * SLOW_MS, 0)) {
                chip.trim = new;
                steps += 1;
            }
            assert_eq!(trim.clock(), Clock::Locked, "{i}");
            assert!(chip.error().abs() < LOST_PPM);
        }
        assert_eq!(steps, 3);
    }

    #[test]
    fn no_step_passes_a_multiple_of_64() {
        // code 128 with an error that asks for 127
        let mut chip = Chip {
            base_ppm: 9_000,
            step_ppm: [3_000; 4],
            factory: 64,
            trim: 64,
        };
        let mut trim = Trim::new();
        let (steps, locked) = run(&mut chip, &mut trim, 200, 0);
        assert_eq!((steps, locked), (0, None));
        assert!(!trim.clock().is_usable());
    }

    fn silent(now_ms: u32, die_cdeg: Option<i16>) -> Reading {
        Reading {
            now_ms,
            error_ppm: None,
            die_cdeg,
            calibration: 96,
            trim: 64,
        }
    }

    fn locked() -> Trim {
        let mut trim = Trim::new();
        for _ in 0..AVERAGE {
            let r = Reading {
                error_ppm: Some(0),
                ..silent(1_000, Some(3_000))
            };
            assert_eq!(trim.read(&r), None);
        }
        assert_eq!(trim.clock(), Clock::Locked);
        trim
    }

    #[test]
    fn without_a_start_of_frame_the_trim_holds_for_a_while() {
        let mut trim = locked();
        assert_eq!(trim.read(&silent(1_010, Some(3_050))), None);
        assert_eq!(trim.clock(), Clock::Held);
        trim.read(&silent(1_000 + HOLD_MS - 1, Some(3_050)));
        assert_eq!(trim.clock(), Clock::Held);
        trim.read(&silent(1_000 + HOLD_MS, Some(3_050)));
        assert_eq!(trim.clock(), Clock::Lost);
        // the time is over: cooling down again does not bring it back, an average does
        trim.read(&silent(1_500, Some(3_000)));
        assert_eq!(trim.clock(), Clock::Lost);
    }

    #[test]
    fn a_warmer_or_unknown_die_ends_the_hold() {
        for (cdeg, clock) in [
            (Some(3_199), Clock::Held),
            (Some(3_200), Clock::Lost),
            (Some(2_800), Clock::Lost),
            (None, Clock::Lost),
        ] {
            let mut trim = locked();
            trim.read(&silent(1_010, cdeg));
            assert_eq!(trim.clock(), clock, "{cdeg:?}");
        }
        // a board on a charger never had a start-of-frame
        let mut trim = Trim::new();
        trim.read(&silent(10, Some(3_000)));
        assert_eq!(trim.clock(), Clock::Lost);
    }

    #[test]
    fn captures_give_the_error_at_every_distance() {
        for error_ppm in [-29_000, -18_500, -300, 0, 40, 15_500, 29_000] {
            for periods in 4..=MAX_PERIODS {
                let counts =
                    i64::from(periods) * 32_768 * (1_000_000 + i64::from(error_ppm)) / 3_000_000;
                for first in [0u16, 40_000, 65_535] {
                    let second = (i64::from(first) + counts) as u16;
                    for hint in periods - 1..=periods + 1 {
                        let Some(got) = relative_ppm(first, second, hint) else {
                            assert!(!(4..=MAX_PERIODS).contains(&hint));
                            continue;
                        };
                        assert!(
                            got.abs_diff(error_ppm) <= 30,
                            "{error_ppm} {periods} {hint}: {got}"
                        );
                    }
                }
            }
        }
        assert_eq!(relative_ppm(0, 0, 0), None);
        assert_eq!(relative_ppm(0, 0, MAX_PERIODS + 1), None);
    }

    #[test]
    fn periods_and_start_of_frame() {
        assert_eq!(periods(1_365), 8);
        assert_eq!(periods(0), 0);
        assert_eq!(hsi48_ppm(48, false), 1_000);
        assert_eq!(hsi48_ppm(48, true), -1_000);
    }
}
