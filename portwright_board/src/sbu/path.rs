//! The electrical path of the plug SBU lines (notes_b153b.md N12, N15): what connects them to the MCU or the hub, and
//! the order it is switched in.
//!
//! Each line has two ways to the MCU. The push-pull way is an SN74LXC1T45, whose DIR pin makes it receive (high, its
//! state at a reset) or transmit. The open-drain way is an LSF0102, which `SBU_OD_EN` on the I/O expander enables. The
//! expander also switches the 2.2K pull-ups to VIO and the lines to the hub's port 4.
//!
//! - A line transmits only while the expander holds [`SbuOutputs::SAFE`]: open-drain way isolated, pull-ups off, lines
//!   off the hub.
//! - Every change of the function, its [`Route`] or VIO goes through that state first, with both lines receiving.
//! - A route is there only while its [`Holder`] has the pins in the claim table. Without the expander there is none,
//!   without VIO only [`Route::Usb`].
//!
//! [`Path::step`] says what to drive and never waits. The caller makes the lines receive first, then sets the
//! expander's outputs, then lets lines transmit, each by the order of [`super::turn`].
//!
//! SWDIO turns twice in every SWD transfer, too fast for a request and a step. [`Path::swd_may_turn`] says when the SWD
//! host may turn it by itself: nothing but that direction changes then, and the line transmits again at the end.

use crate::expander::{SbuOpenDrain, SbuOutputs};
use crate::pins::Holder;

/// From `SBU_OD_EN` released until the LSF0102 passes its levels, ms: 200K into 100 nF (N15).
pub const OPEN_DRAIN_SETTLE_MS: u32 = 20;
/// How long the expander may take for a change, ms: the hub's reset keeps its bus for 31 ms.
pub const DEADLINE_MS: u32 = 100;
/// How often [`Path::step`] looks while something is awaited, ms.
const POLL_MS: u32 = 1;

/// What the push-pull translator of a line does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Direction {
    /// DIR high: the translator drives the MCU's pin, which must not be an output.
    Receive,
    /// DIR low: the translator drives the SBU line.
    Transmit,
}

/// The [`Direction`] of both lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Lines {
    pub sbu1: Direction,
    pub sbu2: Direction,
}

impl Lines {
    /// Neither line is driven.
    pub const RECEIVE: Self = Self {
        sbu1: Direction::Receive,
        sbu2: Direction::Receive,
    };

    /// Both are: SWCLK and SWDIO between two transfers.
    pub const TRANSMIT: Self = Self {
        sbu1: Direction::Transmit,
        sbu2: Direction::Transmit,
    };
}

/// How a function uses the lines. The MCU receives both through the translators on every route.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Route {
    /// The lines are left alone.
    Idle,
    /// Through the LSF0102: open-drain outputs and the MCU's own weak pulls reach the lines.
    OpenDrain,
    /// Through the translators only.
    PushPull(Lines),
    /// On the hub's port 4.
    Usb,
}

impl Route {
    const fn outputs(self, pull_ups: bool) -> SbuOutputs {
        SbuOutputs {
            to_usb: matches!(self, Self::Usb),
            open_drain: match self {
                Self::OpenDrain => SbuOpenDrain::Enabled,
                Self::Idle | Self::PushPull(_) | Self::Usb => SbuOpenDrain::Isolated,
            },
            pull_ups,
        }
    }

    const fn takes_pull_ups(self) -> bool {
        matches!(self, Self::Idle | Self::OpenDrain)
    }

    fn same_kind(self, other: Self) -> bool {
        core::mem::discriminant(&self) == core::mem::discriminant(&other)
    }
}

/// Whether the function that has the lines leaves the pull-ups to the user: I2C, GPIO and nobody. The UART finds the
/// device's TX by its level, which they would hide.
pub const fn takes_pull_ups(holder: Option<Holder>) -> bool {
    matches!(holder, None | Some(Holder::SbuI2c | Holder::PlugSbu))
}

/// What the path is asked for, as far as it can be had now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Setting {
    holder: Option<Holder>,
    route: Route,
    pull_ups: bool,
    vio_mv: u16,
}

impl Setting {
    const fn is_idle(&self) -> bool {
        matches!(self.route, Route::Idle) && !self.pull_ups
    }

    /// Only the directions or the pull-ups differ, which change without the safe state in between.
    fn same_function(&self, other: &Self) -> bool {
        self.holder == other.holder
            && self.vio_mv == other.vio_mv
            && self.route.same_kind(other.route)
    }
}

/// What the path does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Status {
    /// Nobody asks for anything.
    Idle,
    /// On its way.
    Changing,
    /// As asked.
    Ready,
    /// Off until VIO is on.
    NoVio,
    /// Off: the I/O expander does not answer.
    NoExpander,
    /// Off until the next request: the expander did not switch in [`DEADLINE_MS`].
    Failed,
}

/// What [`Path::step`] goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inputs {
    /// Milliseconds, free running.
    pub now_ms: u32,
    /// VIO in mV, 0 unless it is on and settled.
    pub vio_mv: u16,
    /// Who has the SBU pins in the claim table.
    pub holder: Option<Holder>,
    /// What the expander holds at this moment, `None` while it does not answer.
    pub expander: Option<SbuOutputs>,
}

/// What the board shall do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drive {
    pub lines: Lines,
    pub expander: SbuOutputs,
    /// `adc.read` may open the LSF0102 besides: no function uses the lines.
    pub adc_may_open: bool,
    /// `MCU_PU_EN`: an I2C bus below 3.3 V reads high at the MCU only with them.
    pub mcu_pull_ups: bool,
    /// Call [`Path::step`] again after this long, ms; `None` when only a request or another input changes anything.
    pub again_ms: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// On the way to the safe state, since a time (`None`: since the next step).
    Isolating {
        since_ms: Option<u32>,
    },
    /// The expander is on its way to the outputs of the route.
    Entering {
        setting: Setting,
        since_ms: u32,
    },
    Ready(Setting),
    Failed,
}

/// The state of the path.
#[derive(Clone, Debug)]
pub struct Path {
    holder: Option<Holder>,
    route: Route,
    pull_ups: bool,
    phase: Phase,
    /// Since when the expander has the LSF0102 enabled.
    open_ms: Option<u32>,
    status: Status,
}

/// Whether `t` is `ms` or more after `since`, over the wrap of the clock.
const fn reached(t: u32, since: u32, ms: u32) -> bool {
    t.wrapping_sub(since) as i32 >= ms as i32
}

impl Default for Path {
    fn default() -> Self {
        Self::new()
    }
}

impl Path {
    /// The state a reset leaves: nothing connected.
    pub const fn new() -> Self {
        Self {
            holder: None,
            route: Route::Idle,
            pull_ups: false,
            phase: Phase::Isolating { since_ms: None },
            open_ms: None,
            status: Status::Idle,
        }
    }

    /// As of the last [`step`](Self::step).
    pub const fn status(&self) -> Status {
        self.status
    }

    /// The route asked for.
    pub const fn route(&self) -> Route {
        self.route
    }

    /// Asks for `route` for `holder`. The newest call counts. Switches the pull-ups off where the function or the route
    /// does not take them.
    pub fn set_route(&mut self, holder: Holder, route: Route) {
        self.holder = Some(holder);
        self.route = route;
        self.pull_ups &= takes_pull_ups(self.holder) && route.takes_pull_ups();
        self.forget_failure();
    }

    /// Gives the lines up; `sbu.release` switches the pull-ups off besides.
    pub fn release(&mut self) {
        self.holder = None;
        self.route = Route::Idle;
        self.forget_failure();
    }

    /// Asks for the pull-ups to VIO, or for none. `holder` has the lines now: the error is the function that does not
    /// take them.
    pub fn set_pull_ups(&mut self, on: bool, holder: Option<Holder>) -> Result<(), Holder> {
        if on
            && let Some(by) = holder
            && !(takes_pull_ups(holder) && self.route.takes_pull_ups())
        {
            return Err(by);
        }
        self.pull_ups = on;
        self.forget_failure();
        Ok(())
    }

    /// Whether the SWD host may turn SWDIO round now: the lines are its own and both transmit. True until the next
    /// [`step`](Self::step) or request, so a transfer runs without one in between.
    pub fn swd_may_turn(&self) -> bool {
        matches!(
            self.phase,
            Phase::Ready(Setting {
                holder: Some(Holder::Swd),
                route: Route::PushPull(Lines::TRANSMIT),
                ..
            })
        ) && self.holder == Some(Holder::Swd)
    }

    fn forget_failure(&mut self) {
        if self.phase == Phase::Failed {
            self.phase = Phase::Isolating { since_ms: None };
            self.status = Status::Changing;
        }
    }

    /// What of the request the inputs allow.
    fn goal(&self, i: &Inputs) -> Setting {
        let on = i.vio_mv != 0;
        let held = self.holder.is_some() && self.holder == i.holder;
        let route = if held && (on || self.route == Route::Usb) {
            self.route
        } else {
            Route::Idle
        };
        Setting {
            holder: i.holder.filter(|_| held),
            route,
            pull_ups: self.pull_ups && on && takes_pull_ups(i.holder) && route.takes_pull_ups(),
            vio_mv: i.vio_mv,
        }
    }

    /// The pull-ups asked for (`sbu.pullups`).
    pub const fn pull_ups(&self) -> bool {
        self.pull_ups
    }

    /// Goes on as far as `inputs` allow and says what to drive.
    pub fn step(&mut self, inputs: Inputs) -> Drive {
        let now_ms = inputs.now_ms;
        let goal = self.goal(&inputs);
        self.open_ms = match inputs.expander {
            Some(held) if held.open_drain == SbuOpenDrain::Enabled => self.open_ms.or(Some(now_ms)),
            _ => None,
        };
        let asked = self.route != Route::Idle || self.pull_ups;
        let Some(held) = inputs.expander else {
            if self.phase != Phase::Failed {
                self.phase = Phase::Isolating {
                    since_ms: Some(now_ms),
                };
            }
            self.status = if asked {
                Status::NoExpander
            } else {
                Status::Idle
            };
            // it tells when it is back
            return Drive {
                again_ms: None,
                ..self.drive()
            };
        };
        // a line that was driven receives for a step before anything else is connected
        if !self.leave(&goal, now_ms) {
            self.enter(goal, held, now_ms);
        }
        self.status = match self.phase {
            Phase::Failed => Status::Failed,
            Phase::Isolating { .. } | Phase::Entering { .. } => Status::Changing,
            Phase::Ready(_) if asked && inputs.vio_mv == 0 && goal.is_idle() => Status::NoVio,
            Phase::Ready(s) if asked && s.route == self.route => Status::Ready,
            Phase::Ready(_) => Status::Idle,
        };
        self.drive()
    }

    /// Goes for the safe state when the function, the route or VIO is no longer the one of `goal`. Whether it
    /// stops driving a line with that.
    fn leave(&mut self, goal: &Setting, now_ms: u32) -> bool {
        if let Phase::Entering { setting, .. } | Phase::Ready(setting) = self.phase
            && !setting.same_function(goal)
        {
            // nothing to leave: VIO or the holder changed with every switch off
            self.phase = if setting.is_idle() && goal.is_idle() {
                Phase::Ready(*goal)
            } else {
                Phase::Isolating {
                    since_ms: Some(now_ms),
                }
            };
            return matches!(setting.route, Route::PushPull(_));
        }
        false
    }

    /// Goes for `goal`, from the safe state on or within the same function.
    fn enter(&mut self, goal: Setting, held: SbuOutputs, now_ms: u32) {
        let since_ms = match self.phase {
            Phase::Failed => return,
            Phase::Isolating { since_ms } if held != SbuOutputs::SAFE => {
                let since_ms = since_ms.unwrap_or(now_ms);
                self.phase = if reached(now_ms, since_ms, DEADLINE_MS) {
                    Phase::Failed
                } else {
                    Phase::Isolating {
                        since_ms: Some(since_ms),
                    }
                };
                return;
            }
            Phase::Entering { setting, since_ms } if setting == goal => since_ms,
            Phase::Isolating { .. } | Phase::Entering { .. } | Phase::Ready(_) => now_ms,
        };
        let settled = match goal.route {
            Route::OpenDrain => self
                .open_ms
                .is_some_and(|open| reached(now_ms, open, OPEN_DRAIN_SETTLE_MS)),
            Route::Idle | Route::PushPull(_) | Route::Usb => true,
        };
        let wanted = goal.route.outputs(goal.pull_ups);
        let there = if goal.route == Route::Idle {
            // `adc.read` may have the LSF0102 open
            held.pull_ups == wanted.pull_ups && !held.to_usb
        } else {
            held == wanted && settled
        };
        self.phase = if there {
            Phase::Ready(goal)
        } else if reached(now_ms, since_ms, DEADLINE_MS) {
            Phase::Failed
        } else {
            Phase::Entering {
                setting: goal,
                since_ms,
            }
        };
    }

    fn drive(&self) -> Drive {
        let (setting, again_ms) = match self.phase {
            Phase::Isolating { .. } | Phase::Failed => {
                return Drive {
                    lines: Lines::RECEIVE,
                    expander: SbuOutputs::SAFE,
                    adc_may_open: false,
                    mcu_pull_ups: false,
                    again_ms: (self.phase != Phase::Failed).then_some(POLL_MS),
                };
            }
            Phase::Entering { setting, .. } => (setting, Some(POLL_MS)),
            Phase::Ready(setting) => (setting, None),
        };
        Drive {
            lines: match setting.route {
                Route::PushPull(lines) if again_ms.is_none() => lines,
                _ => Lines::RECEIVE,
            },
            expander: setting.route.outputs(setting.pull_ups),
            adc_may_open: setting.route == Route::Idle,
            mcu_pull_ups: setting.holder == Some(Holder::SbuI2c)
                && setting.route == Route::OpenDrain,
            again_ms,
        }
    }
}

#[cfg(test)]
mod tests;
