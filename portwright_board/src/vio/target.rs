//! The signal level of the target on the plug's SBU lines (FW-109): which standard level two readings are, when they
//! are steady, and whether a level fits the VIO that is set.
//!
//! Nothing here guesses: a reading between two levels, a line that does not get steady and a line that nothing holds
//! give no level.

use super::DAC_MAX_MV;
use crate::power::volt;
use portwright_api::{TargetLevel, TargetState};

/// VIO while an unknown level is measured: the level shifter passes no more than VIO.
pub const DETECT_VIO_MV: u16 = DAC_MAX_MV;
/// A line below this has no level. The lowest level is 1.2 V, 1.1 V with its tolerance.
pub const LIVE_MIN_MV: u16 = 900;
/// Two readings of a steady line differ by no more.
pub const STEADY_MV: u16 = 50;
/// So many readings may differ from the one before until the lines count as changing.
pub const READINGS_MAX: u8 = 8;
/// A line that reads at least this against the MCU's pull-down is held by the target; a line that floated is near 0 V.
pub const HELD_MIN_MV: u16 = 300;
/// How long a target may take after plug VBUS came on until it holds a line high.
pub const BOOT_MS: u32 = 2_000;
/// How often a silent target is measured during [`BOOT_MS`].
pub const BOOT_RETRY_MS: u32 = 100;
/// How often a target below VIO is measured again, and a silent one while `Auto` listens.
pub const LEVEL_RETRY_MS: u32 = 500;

/// The standard levels and the readings that are each. The windows are the supply ranges the SN74LXC1T45 is specified
/// for (SCES934A p. 9, 6.6). The highest is open: VIO ends there, and a 3.3 V target reads up to 5.6 % low
/// (io_protection s28).
const LEVELS: [(u16, u16, u16); 4] = [
    (1200, 1100, 1300),
    (1800, 1650, 1950),
    (2500, 2300, 2700),
    (3300, 3000, u16::MAX),
];

/// The voltages of SBU1 and SBU2: the highest of the time a reading takes, so a talking line reads its idle level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Lines {
    pub sbu1_mv: u16,
    pub sbu2_mv: u16,
}

/// The standard level `mv` is.
pub fn standard(mv: u16) -> Option<u16> {
    LEVELS
        .iter()
        .find(|(_, min, max)| (*min..=*max).contains(&mv))
        .map(|(level, _, _)| *level)
}

impl Lines {
    /// Which lines the target holds, SBU1 first, by a reading against the pull-downs.
    pub fn held(self) -> [bool; 2] {
        [self.sbu1_mv, self.sbu2_mv].map(|mv| mv >= HELD_MIN_MV)
    }

    fn near(self, other: Self) -> bool {
        self.sbu1_mv.abs_diff(other.sbu1_mv) <= STEADY_MV
            && self.sbu2_mv.abs_diff(other.sbu2_mv) <= STEADY_MV
    }
}

/// What a step of [`Steady`] says.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Progress {
    /// Another reading is needed.
    More,
    /// The lines are steady.
    Steady,
    /// They did not get steady within [`READINGS_MAX`].
    Changing,
}

/// Waits for two readings in a row that agree.
#[derive(Clone, Copy, Debug, Default)]
pub struct Steady {
    last: Option<Lines>,
    count: u8,
}

impl Steady {
    pub const fn new() -> Self {
        Self {
            last: None,
            count: 0,
        }
    }

    pub fn add(&mut self, lines: Lines) -> Progress {
        self.count = self.count.saturating_add(1);
        let agrees = self.last.is_some_and(|last| last.near(lines));
        self.last = Some(lines);
        if agrees {
            Progress::Steady
        } else if self.count >= READINGS_MAX {
            Progress::Changing
        } else {
            Progress::More
        }
    }
}

/// A measurement of the target's level, `vio.target`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub state: TargetState,
    /// The standard level, mV.
    pub level_mv: Option<u16>,
    pub lines: Lines,
}

impl Target {
    /// Before the first measurement.
    pub const NOT_MEASURED: Self = Self::without(
        TargetState::NotMeasured,
        Lines {
            sbu1_mv: 0,
            sbu2_mv: 0,
        },
    );

    /// A measurement that gave no level.
    pub const fn without(state: TargetState, lines: Lines) -> Self {
        Self {
            state,
            level_mv: None,
            lines,
        }
    }

    /// What a measurement found: `Err` when the lines did not get steady.
    pub fn measured(lines: Result<Lines, Lines>) -> Self {
        match lines {
            Ok(lines) => Self::of(lines),
            Err(lines) => Self::without(TargetState::Changing, lines),
        }
    }

    /// What steady `lines` are.
    pub fn of(lines: Lines) -> Self {
        let live = |mv: u16| (mv >= LIVE_MIN_MV).then_some(mv);
        let one = |mv: u16| match standard(mv) {
            Some(level) => Self {
                state: TargetState::Found,
                level_mv: Some(level),
                lines,
            },
            None => Self::without(TargetState::Unusual, lines),
        };
        match (live(lines.sbu1_mv), live(lines.sbu2_mv)) {
            (None, None) => Self::without(TargetState::Silent, lines),
            (Some(mv), None) | (None, Some(mv)) => one(mv),
            (Some(a), Some(b)) => match (standard(a), standard(b)) {
                (Some(a), Some(b)) if a != b => Self::without(TargetState::Differ, lines),
                (Some(_), Some(_)) => one(a),
                _ => Self::without(TargetState::Unusual, lines),
            },
        }
    }

    /// [`Self::measured`] at `vio_mv`, before `uart[0]` drives at it. A low line counts although it is not steady.
    pub fn at_vio(lines: Result<Lines, Lines>, vio_mv: u16) -> Self {
        let target = Self::measured(lines);
        if fits(target.lines, vio_mv) {
            target
        } else {
            Self {
                state: TargetState::BelowVio,
                ..target
            }
        }
    }

    /// `vio.target`.
    pub fn report(self) -> TargetLevel {
        TargetLevel {
            state: self.state,
            level: self.level_mv.map(|mv| volt(mv.into())),
            sbu1: volt(self.lines.sbu1_mv.into()),
            sbu2: volt(self.lines.sbu2_mv.into()),
        }
    }
}

/// Whether a function may drive lines the target holds at `lines` with `vio_mv`: neither line has a level below 5/6 of
/// VIO. So 2.8 V fits 3.3 V, 2.5 V does not, and a level that reads 5.6 % low fits its own VIO. A line without a level
/// fits: nothing is known of it.
pub fn fits(lines: Lines, vio_mv: u16) -> bool {
    [lines.sbu1_mv, lines.sbu2_mv]
        .into_iter()
        .all(|mv| mv < LIVE_MIN_MV || u32::from(mv) * 6 >= u32::from(vio_mv) * 5)
}

/// When `uart[0]` measures the target, and whether what it found lets the port drive. Times are ms since boot,
/// wrapping.
///
/// A target that is silent soon after plug VBUS came on may still start, so the port waits [`BOOT_MS`] for it. A
/// session does not know how long plug VBUS has been on when it starts, and takes it as just switched on.
#[derive(Clone, Copy, Debug, Default)]
pub struct LevelCheck {
    /// The state found last, at which VIO in mV, and when.
    last: Option<(TargetState, u16, u32)>,
    plug_vbus: bool,
    /// When plug VBUS came on, `None` once [`BOOT_MS`] passed.
    boot_since: Option<u32>,
}

impl LevelCheck {
    /// A look at plug VBUS, before the questions below.
    pub fn look(&mut self, now_ms: u32, plug_vbus: bool) {
        if !plug_vbus {
            self.boot_since = None;
        } else if !self.plug_vbus {
            self.boot_since = Some(now_ms);
        } else if self
            .boot_since
            .is_some_and(|since| now_ms.wrapping_sub(since) >= BOOT_MS)
        {
            self.boot_since = None;
        }
        self.plug_vbus = plug_vbus;
    }

    /// The port measured `state` at `vio_mv`.
    pub fn measured(&mut self, now_ms: u32, vio_mv: u16, state: TargetState) {
        self.last = Some((state, vio_mv, now_ms));
    }

    /// The target lost its power: it may come back with another level.
    pub fn forget(&mut self) {
        self.last = None;
    }

    fn state_at(&self, vio_mv: u16) -> Option<TargetState> {
        let (state, mv, _) = self.last?;
        (mv == vio_mv).then_some(state)
    }

    /// The target is below VIO.
    pub fn is_low(&self, vio_mv: u16) -> bool {
        self.state_at(vio_mv) == Some(TargetState::BelowVio)
    }

    /// Nothing holds a line, and the target may still start.
    pub fn is_booting(&self, vio_mv: u16) -> bool {
        self.boot_since.is_some() && self.state_at(vio_mv) == Some(TargetState::Silent)
    }

    /// The port may drive at `vio_mv`.
    pub fn passed(&self, vio_mv: u16) -> bool {
        self.state_at(vio_mv).is_some() && !self.is_low(vio_mv) && !self.is_booting(vio_mv)
    }

    /// A measurement is due. While `Auto` is `listening` nothing is driven, and a silent target is looked for on.
    pub fn is_due(&self, now_ms: u32, vio_mv: u16, listening: bool) -> bool {
        let Some((state, mv, at_ms)) = self.last else {
            return vio_mv != 0;
        };
        let retry_ms = match state {
            _ if mv != vio_mv => return vio_mv != 0,
            TargetState::BelowVio => LEVEL_RETRY_MS,
            TargetState::Silent if self.boot_since.is_some() => BOOT_RETRY_MS,
            TargetState::Silent if listening => LEVEL_RETRY_MS,
            _ => return false,
        };
        now_ms.wrapping_sub(at_ms) >= retry_ms
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn lines(sbu1_mv: u16, sbu2_mv: u16) -> Lines {
        Lines { sbu1_mv, sbu2_mv }
    }

    #[test]
    fn standard_levels_and_the_gaps_between_them() {
        for (mv, level) in [
            (1099, None),
            (1100, Some(1200)),
            (1300, Some(1200)),
            (1301, None),
            (1649, None),
            (1650, Some(1800)),
            (1950, Some(1800)),
            (1951, None),
            (2299, None),
            (2300, Some(2500)),
            (2700, Some(2500)),
            (2701, None),
            (2999, None),
            // 5.6 % below 3.3 V
            (3115, Some(3300)),
            (3400, Some(3300)),
        ] {
            assert_eq!(standard(mv), level, "{mv} mV");
        }
    }

    #[test]
    fn a_level_is_found_or_the_reason_is_said() {
        for (l, state, level_mv) in [
            (lines(0, 0), TargetState::Silent, None),
            (lines(899, 120), TargetState::Silent, None),
            (lines(0, 1790), TargetState::Found, Some(1800)),
            (lines(1210, 0), TargetState::Found, Some(1200)),
            (lines(3280, 3150), TargetState::Found, Some(3300)),
            (lines(1800, 3300), TargetState::Differ, None),
            (lines(0, 1450), TargetState::Unusual, None),
            (lines(1450, 1800), TargetState::Unusual, None),
        ] {
            assert_eq!(
                Target::of(l),
                Target {
                    state,
                    level_mv,
                    lines: l
                }
            );
        }
    }

    #[test]
    fn steady_after_two_that_agree() {
        let mut s = Steady::new();
        assert_eq!(s.add(lines(0, 900)), Progress::More);
        assert_eq!(s.add(lines(0, 1700)), Progress::More);
        assert_eq!(s.add(lines(0, 1750)), Progress::Steady);
    }

    #[test]
    fn changing_when_no_two_agree() {
        let mut s = Steady::new();
        for n in 1..READINGS_MAX {
            assert_eq!(s.add(lines(u16::from(n) * 200, 0)), Progress::More);
        }
        assert_eq!(s.add(lines(0, 0)), Progress::Changing);
    }

    /// Every standard target fits its own VIO, also read 5.6 % low, and no higher standard VIO.
    #[test]
    fn a_target_fits_its_own_vio_only() {
        for target in [1200u16, 1800, 2500, 3300] {
            for vio in [1200u16, 1800, 2500, 3300] {
                for read in [target, target - target / 18] {
                    // the level shifter passes no more than VIO
                    let l = lines(0, read.min(vio));
                    assert_eq!(fits(l, vio), target >= vio, "{read} mV at VIO {vio}");
                }
            }
        }
    }

    #[test]
    fn the_uart_drives_when_nothing_is_known() {
        assert!(fits(lines(0, 0), 3300));
        let silent = Target::at_vio(Ok(lines(0, 0)), 3300);
        assert_eq!(silent.state, TargetState::Silent);
        let low = Target::at_vio(Ok(lines(0, 1800)), 3300);
        assert_eq!(low.state, TargetState::BelowVio);
        assert_eq!(low.level_mv, Some(1800));
        assert_eq!(
            Target::at_vio(Ok(lines(0, 1500)), 1500).state,
            TargetState::Unusual
        );
    }

    /// A higher line or an unsteady one does not hide a line below VIO.
    #[test]
    fn each_line_is_judged_alone() {
        for l in [
            lines(1800, 3300),
            lines(3300, 1800),
            lines(1800, 2750),
            lines(1200, 0),
        ] {
            assert!(!fits(l, 3300), "{l:?}");
            for measured in [Ok(l), Err(l)] {
                let target = Target::at_vio(measured, 3300);
                assert_eq!(target.state, TargetState::BelowVio, "{measured:?}");
            }
        }
        let changing = Target::at_vio(Err(lines(3300, 2900)), 3300);
        assert_eq!(changing.state, TargetState::Changing);
    }

    #[test]
    fn the_pull_down_tells_a_held_line_from_a_floating_one() {
        assert_eq!(lines(0, 299).held(), [false, false]);
        // 1.2 V through 40 kΩ against 40 kΩ
        assert_eq!(lines(20, 600).held(), [false, true]);
        assert_eq!(lines(3300, 1800).held(), [true, true]);
    }

    #[test]
    fn a_silent_target_gets_its_boot_time() {
        let mut c = LevelCheck::default();
        // near the wrap of the ms
        let start = u32::MAX - 50;
        let at = |ms: u32| start.wrapping_add(ms);
        c.look(at(0), true);
        assert!(!c.passed(3300) && c.is_due(at(0), 3300, false));
        c.measured(at(30), 3300, TargetState::Silent);
        assert!(!c.passed(3300) && c.is_booting(3300));
        assert!(!c.is_due(at(30 + BOOT_RETRY_MS - 1), 3300, false));
        assert!(c.is_due(at(30 + BOOT_RETRY_MS), 3300, false));

        // it starts: its level decides
        let mut started = c;
        started.measured(at(200), 3300, TargetState::BelowVio);
        assert!(started.is_low(3300) && !started.passed(3300));
        started.measured(at(700), 3300, TargetState::Found);
        assert!(started.passed(3300) && !started.is_due(at(9_000), 3300, true));

        // it does not: the port drives after the boot time
        c.look(at(BOOT_MS - 1), true);
        assert!(!c.passed(3300));
        c.look(at(BOOT_MS), true);
        assert!(c.passed(3300) && !c.is_due(at(BOOT_MS), 3300, false));
    }

    #[test]
    fn plug_vbus_coming_on_starts_the_boot_time() {
        let mut c = LevelCheck::default();
        c.look(0, false);
        c.measured(30, 3300, TargetState::Silent);
        assert!(c.passed(3300), "no VBUS: nothing boots");
        c.look(5_000, true);
        assert!(!c.passed(3300) && c.is_due(5_000, 3300, false));
    }

    #[test]
    fn a_measurement_is_due_again_when_it_may_say_more() {
        let mut c = LevelCheck::default();
        assert!(!c.is_due(0, 0, true), "VIO is off");
        c.measured(0, 3300, TargetState::BelowVio);
        assert!(!c.is_due(LEVEL_RETRY_MS - 1, 3300, false));
        assert!(c.is_due(LEVEL_RETRY_MS, 3300, false));
        // VIO changed
        assert!(!c.is_low(1800) && c.is_due(1, 1800, false));
        // only a listening port looks on for a silent target
        c.measured(0, 1800, TargetState::Silent);
        assert!(!c.is_due(LEVEL_RETRY_MS, 1800, false));
        assert!(c.is_due(LEVEL_RETRY_MS, 1800, true));
        c.forget();
        assert!(!c.passed(1800) && c.is_due(1, 1800, false));
    }

    #[test]
    fn the_report_has_the_level_and_the_lines() {
        let r = Target::of(lines(10, 1805)).report();
        assert_eq!(r.level, Some(volt(1800)));
        assert_eq!((r.sbu1, r.sbu2), (volt(10), volt(1805)));
        assert_eq!(Target::NOT_MEASURED.report().level, None);
    }
}
