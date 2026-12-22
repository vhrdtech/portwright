//! The order VIO is switched in, and its supervision (notes_b153b.md N15).
//!
//! On: the pump runs, the discharge is released and the expander confirms it, then the DAC goes up. Off: the DAC goes
//! down, then the discharge goes on. [`Sequence::step`] says what to drive and never waits; the caller drives
//! [`Drive::dac`] before [`Drive::discharge`].
//!
//! VIO stays on only while every ADC update reads it in tolerance. Anything else switches it off with a [`Fault`] that
//! stays until the next [`Sequence::set`]; nothing tries again by itself.

use super::dac::{Code, in_tolerance};

/// From the start of the pump until the op-amp has its supply, ms: 2 ms in io_protection s27 with 1 uF on `+VAUX`,
/// scaled to the board's 4.7 uF (C903).
pub const PUMP_START_MS: u32 = 10;
/// From a new DAC code until VIO is there, ms: 5.5 ms from zero in io_protection s27, and ten times the 1 ms of the
/// filter R904 / C908.
pub const SETTLE_MS: u32 = 10;
/// The longest time a reading averages over, ms: half the ADC's DMA buffer, with the rounding of its time stamp.
pub const READING_MS: u32 = 16;
/// How long the expander may take to release the discharge, and the ADC to give a reading, ms. The hub's reset keeps the
/// bus for 31 ms, a change of the ADC's inputs takes 15 ms and an update.
pub const DEADLINE_MS: u32 = 100;
/// How often [`Sequence::step`] looks while something is awaited, ms.
const POLL_MS: u32 = 5;

/// Why VIO went off by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Fault {
    /// The I/O expander does not answer, or did not release the discharge.
    Expander,
    /// VIO did not get to its level in [`SETTLE_MS`].
    NotSettled { read_mv: u16 },
    /// VIO left its level: a short, or something feeds more into it than the follower sinks (20 mA).
    OutOfTolerance { read_mv: u16 },
    /// The ADC gave no reading for [`DEADLINE_MS`].
    NoReading,
    /// VDDA, the DAC's reference, reads wrong.
    Vdda,
}

/// What VIO does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Status {
    Off,
    /// On its way to a level.
    Changing,
    /// At this level, mV.
    On(u16),
    /// Off after a fault.
    Failed(Fault),
}

/// An ADC update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub vio_mv: u16,
    pub vdda_mv: u16,
    /// End of the time it averages over.
    pub t_ms: u32,
}

/// What [`Sequence::step`] goes by.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inputs {
    /// Milliseconds, free running.
    pub now_ms: u32,
    /// `VIO_DISCH` as the expander confirmed it, `None` while it does not answer.
    pub discharge: Option<bool>,
    /// The newest update that has VIO in it.
    pub reading: Option<Reading>,
}

/// What the board shall do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Drive {
    /// `None`: the DAC off and `VIO_SP` low.
    pub dac: Option<Code>,
    /// `VIO_DISCH`.
    pub discharge: bool,
    /// The ADC samples VIO.
    pub sample: bool,
    /// Call [`Sequence::step`] again after this long, ms; `None` when only [`Sequence::set`] changes anything.
    pub again_ms: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Off(Option<Fault>),
    /// The discharge is on its way off.
    Release {
        since_ms: u32,
    },
    /// The DAC drives.
    Settling {
        code: Code,
        since_ms: u32,
    },
    /// In tolerance at the reading of `read_ms`.
    On {
        code: Code,
        read_ms: u32,
    },
}

/// The state of VIO.
pub struct Sequence {
    pump_ms: u32,
    level_mv: u16,
    /// VDDA of the reading the running code comes from.
    vdda_mv: u16,
    phase: Phase,
}

/// Whether `t` is `ms` or more after `since`, over the wrap of the clock.
const fn reached(t: u32, since: u32, ms: u32) -> bool {
    t.wrapping_sub(since) as i32 >= ms as i32
}

impl Sequence {
    /// VIO off, the pump started at `pump_ms`.
    pub const fn new(pump_ms: u32) -> Self {
        Self {
            pump_ms,
            level_mv: 0,
            vdda_mv: 0,
            phase: Phase::Off(None),
        }
    }

    pub const fn status(&self) -> Status {
        match self.phase {
            Phase::Off(None) => Status::Off,
            Phase::Off(Some(fault)) => Status::Failed(fault),
            Phase::Release { .. } | Phase::Settling { .. } => Status::Changing,
            Phase::On { .. } => Status::On(self.level_mv),
        }
    }

    /// Asks for a level, or for VIO off with `None`. Forgets a fault. The newest call counts.
    pub fn set(&mut self, level_mv: Option<u16>, now_ms: u32) {
        let Some(level_mv) = level_mv else {
            self.phase = Phase::Off(None);
            return;
        };
        let unchanged = self.level_mv == level_mv;
        self.level_mv = level_mv;
        match self.phase {
            Phase::Off(_) => self.phase = Phase::Release { since_ms: now_ms },
            Phase::Release { .. } => {}
            Phase::Settling { .. } | Phase::On { .. } if unchanged => {}
            Phase::Settling { .. } | Phase::On { .. } => self.drive_dac(self.vdda_mv, now_ms),
        }
    }

    /// Asks for the level a board starts with. After a start that the loss of the I/O expander caused
    /// (`expander_lost`) VIO stays off with that fault: on a bus that fails under load it would cause the next reset.
    pub fn start(&mut self, level_mv: u16, expander_lost: bool, now_ms: u32) {
        if expander_lost {
            self.fail(Fault::Expander);
        } else {
            self.set(Some(level_mv), now_ms);
        }
    }

    fn drive_dac(&mut self, vdda_mv: u16, now_ms: u32) {
        self.vdda_mv = vdda_mv;
        self.phase = match Code::new(self.level_mv, vdda_mv) {
            Ok(code) => Phase::Settling {
                code,
                since_ms: now_ms,
            },
            Err(_) => Phase::Off(Some(Fault::Vdda)),
        };
    }

    /// Goes on as far as `inputs` allow and says what to drive.
    pub fn step(&mut self, inputs: Inputs) -> Drive {
        let now_ms = inputs.now_ms;
        match self.phase {
            Phase::Off(_) => {}
            Phase::Release { since_ms } => {
                let fresh = inputs.reading.filter(|r| reached(r.t_ms, since_ms, 0));
                let released = inputs.discharge == Some(false);
                match fresh {
                    _ if inputs.discharge.is_none() => self.fail(Fault::Expander),
                    Some(r) if released && reached(now_ms, self.pump_ms, PUMP_START_MS) => {
                        self.drive_dac(r.vdda_mv, now_ms);
                    }
                    _ if !reached(now_ms, since_ms, DEADLINE_MS) => {}
                    _ if !released => self.fail(Fault::Expander),
                    _ => self.fail(Fault::NoReading),
                }
            }
            Phase::Settling { .. } | Phase::On { .. } if inputs.discharge != Some(false) => {
                self.fail(Fault::Expander);
            }
            Phase::Settling { code, since_ms } => {
                const VERDICT_MS: u32 = SETTLE_MS + READING_MS;
                match inputs
                    .reading
                    .filter(|r| reached(r.t_ms, since_ms, VERDICT_MS))
                {
                    Some(r) if in_tolerance(self.level_mv, r.vio_mv) => {
                        self.phase = Phase::On {
                            code,
                            read_ms: r.t_ms,
                        };
                    }
                    Some(r) => self.fail(Fault::NotSettled { read_mv: r.vio_mv }),
                    None if reached(now_ms, since_ms, VERDICT_MS + DEADLINE_MS) => {
                        self.fail(Fault::NoReading);
                    }
                    None => {}
                }
            }
            Phase::On { code, read_ms } => match inputs.reading {
                Some(r) if !in_tolerance(self.level_mv, r.vio_mv) => {
                    self.fail(Fault::OutOfTolerance { read_mv: r.vio_mv });
                }
                Some(r) if !reached(now_ms, r.t_ms, DEADLINE_MS) => {
                    self.phase = Phase::On {
                        code,
                        read_ms: r.t_ms,
                    };
                }
                _ if reached(now_ms, read_ms, DEADLINE_MS) => self.fail(Fault::NoReading),
                _ => {}
            },
        }
        self.drive()
    }

    fn fail(&mut self, fault: Fault) {
        self.phase = Phase::Off(Some(fault));
    }

    const fn drive(&self) -> Drive {
        let (dac, again_ms) = match self.phase {
            Phase::Off(_) => {
                return Drive {
                    dac: None,
                    discharge: true,
                    sample: false,
                    again_ms: None,
                };
            }
            Phase::Release { .. } => (None, POLL_MS),
            Phase::Settling { code, .. } => (Some(code), POLL_MS),
            Phase::On { code, .. } => (Some(code), DEADLINE_MS / 2),
        };
        Drive {
            dac,
            discharge: false,
            sample: true,
            again_ms: Some(again_ms),
        }
    }
}

#[cfg(test)]
mod tests;
