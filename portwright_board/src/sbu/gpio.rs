//! `gpio[0]`, SBU1 and SBU2 as GPIOs, on the SBU path: the modes asked for, the [`Route`] both lines share and what the
//! MCU's pins do for it.
//!
//! A push-pull output goes through the translators, open drain and the MCU's pulls only through the LSF0102, and the
//! two exclude each other (notes_b153b.md N12). So one line can be push-pull while the other one is push-pull too, a
//! plain input or off. Plain inputs alone take the open-drain way, where `sbu.pullups` can be had. Levels are read
//! behind the translators on every route.

use super::path::{Direction, Lines, Route};
use super::{SBU1, SBU1_PP, SBU2, SBU2_PP};
use crate::pins::{Change, Denied, MODE_ANALOG, MODE_INPUT, PinWrite, Port, plan};
use portwright_api::{Cause, McuPin, PinMode};
use ww_gpio::{Mode, Pull};

/// One line of the bank.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct Line {
    mode: PinMode,
    /// The output register: it shows once the line is an output.
    high: bool,
}

/// What `gpio[0]` is asked for, both lines by their index in the bank.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PlugBank {
    lines: [Line; 2],
}

impl Default for PlugBank {
    fn default() -> Self {
        Self::new()
    }
}

/// Whether `mode` works only through the LSF0102.
const fn needs_open_drain(mode: PinMode) -> bool {
    matches!(
        mode,
        PinMode::OpenDrain
            | PinMode::OpenDrainPullUp
            | PinMode::InputPullUp
            | PinMode::InputPullDown
    )
}

impl PlugBank {
    /// Both lines off.
    pub const fn new() -> Self {
        let off = Line {
            mode: PinMode::Analog,
            high: false,
        };
        Self { lines: [off; 2] }
    }

    /// The bank with line `index` in `mode`; `level` as for [`Change::Mode`]. Refused when the other line needs the
    /// other way to the MCU. A line past the bank is an invalid argument.
    pub fn with(self, index: usize, mode: PinMode, level: Option<bool>) -> Result<Self, Denied> {
        let mut bank = self;
        let Some(line) = bank.lines.get_mut(index) else {
            return Err(Denied::Invalid {
                arg: 0,
                reason: Cause::NoSuchPin,
            });
        };
        line.mode = mode;
        line.high = level.unwrap_or(line.high);
        if bank.any(|m| m == PinMode::PushPull) && bank.any(needs_open_drain) {
            return Err(Denied::Refused(Cause::SbuShifter));
        }
        Ok(bank)
    }

    fn any(&self, f: impl Fn(PinMode) -> bool) -> bool {
        self.lines.iter().any(|l| f(l.mode))
    }

    /// Both lines are off: the bank lets go of them.
    pub fn is_idle(&self) -> bool {
        !self.any(|m| m != PinMode::Analog)
    }

    /// The mode of line `index`, off past the bank.
    pub fn mode(&self, index: usize) -> PinMode {
        self.lines.get(index).map_or(PinMode::Analog, |l| l.mode)
    }

    /// The output register of line `index`.
    pub fn output(&self, index: usize) -> bool {
        self.lines.get(index).is_some_and(|l| l.high)
    }

    /// The route both lines work on.
    pub fn route(&self) -> Route {
        let direction = |l: Line| match l.mode {
            PinMode::PushPull => Direction::Transmit,
            _ => Direction::Receive,
        };
        if self.is_idle() {
            Route::Idle
        } else if self.any(|m| m == PinMode::PushPull) {
            Route::PushPull(Lines {
                sbu1: direction(self.lines[0]),
                sbu2: direction(self.lines[1]),
            })
        } else {
            Route::OpenDrain
        }
    }

    /// The pins on the open-drain side with the write each takes.
    pub fn open_drain_side(&self) -> [(McuPin, PinWrite); 2] {
        let off = PinWrite {
            output: None,
            open_drain: false,
            pull: 0,
            af: None,
            mode: MODE_ANALOG,
        };
        let write = |l: Line| {
            if self.route() != Route::OpenDrain {
                return off;
            }
            let change = Change::Mode {
                mode: l.mode,
                level: Some(l.high),
            };
            plan(change, &Port::default(), 0).unwrap_or(off)
        };
        [(SBU1, write(self.lines[0])), (SBU2, write(self.lines[1]))]
    }

    /// The pins behind the translators, with the write each takes while its line receives: an input, also of a line
    /// that is to transmit. The path makes it an output once the translator points that way.
    pub fn push_pull_side(&self) -> [(McuPin, PinWrite); 2] {
        let write = |l: Line| PinWrite {
            output: Some(l.high),
            open_drain: false,
            pull: 0,
            af: None,
            mode: match l.mode {
                PinMode::Analog => MODE_ANALOG,
                _ => MODE_INPUT,
            },
        };
        [
            (SBU1_PP, write(self.lines[0])),
            (SBU2_PP, write(self.lines[1])),
        ]
    }
}

/// The host's mode and pull of a pin mode, the inverse of [`crate::gpio::pin_mode`].
pub const fn mode_and_pull(mode: PinMode) -> (Mode, Pull) {
    match mode {
        PinMode::PushPull => (Mode::PushPullOutput, Pull::None),
        PinMode::OpenDrain => (Mode::OpenDrainOutput, Pull::None),
        PinMode::OpenDrainPullUp => (Mode::OpenDrainOutput, Pull::Up),
        PinMode::Input => (Mode::Input, Pull::None),
        PinMode::InputPullUp => (Mode::Input, Pull::Up),
        PinMode::InputPullDown => (Mode::Input, Pull::Down),
        _ => (Mode::Analog, Pull::None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::MODE_OUTPUT;

    const MODES: [PinMode; 7] = [
        PinMode::Analog,
        PinMode::Input,
        PinMode::InputPullUp,
        PinMode::InputPullDown,
        PinMode::PushPull,
        PinMode::OpenDrain,
        PinMode::OpenDrainPullUp,
    ];

    #[test]
    fn push_pull_never_shares_the_lines_with_the_open_drain_way() {
        for a in MODES {
            for b in MODES {
                let bank = PlugBank::new()
                    .with(0, a, None)
                    .unwrap()
                    .with(1, b, Some(true));
                let mixed = (a == PinMode::PushPull && needs_open_drain(b))
                    || (b == PinMode::PushPull && needs_open_drain(a));
                assert_eq!(
                    bank.err(),
                    mixed.then_some(Denied::Refused(Cause::SbuShifter)),
                    "{a:?} {b:?}"
                );
                let Ok(bank) = bank else { continue };
                let want = if a == PinMode::PushPull || b == PinMode::PushPull {
                    let dir = |m| match m {
                        PinMode::PushPull => Direction::Transmit,
                        _ => Direction::Receive,
                    };
                    Route::PushPull(Lines {
                        sbu1: dir(a),
                        sbu2: dir(b),
                    })
                } else if a == PinMode::Analog && b == PinMode::Analog {
                    Route::Idle
                } else {
                    Route::OpenDrain
                };
                assert_eq!(bank.route(), want, "{a:?} {b:?}");
            }
        }
    }

    #[test]
    fn a_refused_mode_leaves_the_bank_as_it_was() {
        let bank = PlugBank::new().with(0, PinMode::InputPullUp, None).unwrap();
        assert!(bank.with(1, PinMode::PushPull, Some(true)).is_err());
        assert_eq!(bank.mode(1), PinMode::Analog);
        assert!(!bank.output(1));
    }

    #[test]
    fn no_mcu_pin_behind_a_translator_is_an_output_while_the_line_receives() {
        for a in MODES {
            let bank = PlugBank::new().with(0, a, Some(true)).unwrap();
            for (pin, write) in bank.push_pull_side() {
                assert_ne!(write.mode, MODE_OUTPUT, "{a:?} {pin:?}");
            }
        }
    }

    #[test]
    fn the_open_drain_side_is_off_on_the_push_pull_way() {
        let bank = PlugBank::new().with(1, PinMode::PushPull, None).unwrap();
        assert!(
            bank.open_drain_side()
                .iter()
                .all(|(_, w)| w.mode == MODE_ANALOG)
        );
        let bank = PlugBank::new()
            .with(1, PinMode::OpenDrainPullUp, Some(false))
            .unwrap();
        let [(_, sbu1), (pin, sbu2)] = bank.open_drain_side();
        assert_eq!((pin, sbu1.mode), (SBU2, MODE_ANALOG));
        assert_eq!(
            (sbu2.mode, sbu2.open_drain, sbu2.pull, sbu2.output),
            (MODE_OUTPUT, true, 1, Some(false))
        );
    }

    #[test]
    fn a_mode_keeps_the_output_register_unless_told() {
        let bank = PlugBank::new()
            .with(0, PinMode::PushPull, Some(true))
            .unwrap();
        assert!(bank.with(0, PinMode::Input, None).unwrap().output(0));
        assert!(
            !bank
                .with(0, PinMode::PushPull, Some(false))
                .unwrap()
                .output(0)
        );
    }

    #[test]
    fn a_line_past_the_bank_is_refused() {
        assert!(matches!(
            PlugBank::new().with(2, PinMode::Input, None),
            Err(Denied::Invalid { .. })
        ));
    }

    #[test]
    fn modes_read_back_as_set() {
        for m in MODES {
            let (mode, pull) = mode_and_pull(m);
            assert_eq!(crate::gpio::pin_mode(mode, pull), Some(m));
        }
    }
}
