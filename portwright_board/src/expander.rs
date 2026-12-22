//! The TCA6408A I/O expander U202 and the internal bus it shares with the USB hub (FW-96, notes_b153b.md N8, N9, N12).
//!
//! [`Outputs`] are the functions on the expander, typed. [`Registers`] is their shadow: every write sends whole
//! registers computed from it, never a read-modify-write, and the output register goes out before the direction register,
//! so a line starts to drive at its right level.
//!
//! [`Expander`] owns the bus and the hub's reset line, because one may not be used without the other: with
//! `HUB_I2C_EN` (the supply of the bus pull-ups) high while RESET_N rises, the hub latches SMBus mode and the USB
//! behind it is gone. So the supply is on only during a transfer, and transfers wait until RESET_N is up
//! ([`RESET_RISE_US`]), or run while the firmware holds it low.
//!
//! A bus error ends with every switch off. A failed transfer is tried [`TRIES_MAX`] times, then all outputs are
//! written to [`Outputs::SAFE`] in as many tries ([`Outcome::Lost`]). If that fails too and the expander may still
//! hold a switch on, only its reset helps: NRST, which an MCU reset pulls low ([`Outcome::Stuck`]).

use crate::soft_i2c::{self, BusError, Lines};

/// U202's address, ADDR on GND.
const ADDRESS: u8 = 0x20;

const REG_INPUT: u8 = 0;
const REG_OUTPUT: u8 = 1;
const REG_POLARITY: u8 = 2;
/// 1 = input, the state after a reset.
const REG_CONFIG: u8 = 3;

const P0_RELAY_EN: u8 = 1 << 0;
const P1_VBUS_HDR_EN: u8 = 1 << 1;
const P2_SBU_TO_USB: u8 = 1 << 2;
const P3_DATA_CUT: u8 = 1 << 3;
const P4_FLT_N: u8 = 1 << 4;
const P5_SBU_OD_EN: u8 = 1 << 5;
const P6_VIO_DISCH: u8 = 1 << 6;
const P7_SBU_PU_EN: u8 = 1 << 7;

/// How often `~FLT` and the driven levels are read, us. U601 (AOZ1375DI-01) restarts 64 ms after it cut a fault and
/// keeps FLTB low until then, so 10 ms does not miss one. It is shorter than the ADC update (15 ms), so each of the
/// guard's [`crate::power::FAULT_SAMPLES`] sees a new reading. The TCA6408A does not latch its inputs: a TPD6S300A fault
/// shorter than this can be missed, and its protection does not need the firmware (N2).
pub const FAULT_POLL_US: u32 = 10_000;

/// How long the hub's RESET_N is held low, us: 200 nF through 1K is empty after five times 0.2 ms.
pub const RESET_LOW_US: u32 = 1_000;

/// No transfer for this long after RESET_N last read low, us: 100K and 200 nF take it to a high level in about 20 ms
/// (N8), N12 asks for about 30 ms.
pub const RESET_RISE_US: u32 = 30_000;

/// How often RESET_N is read while it rises, us.
const RESET_SAMPLE_US: u32 = 5_000;

/// How long an expander that does not answer is left alone, us.
const RETRY_US: u32 = 100_000;

/// Tries of one transfer, and again of the write that switches everything off.
pub const TRIES_MAX: u8 = 3;

/// The open-drain level shifter on the SBU lines (U203, P5 `SBU_OD_EN`). Its enable has its own bias and P5 may only
/// pull it low, so the two states are "output low" and "input"; a driven high does not exist here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum SbuOpenDrain {
    /// P5 an output, low: the MCU's open-drain pins are cut off the SBU lines.
    Isolated,
    /// P5 an input: the shifter's bias enables it.
    Enabled,
}

/// The expander's outputs of the SBU path. `VIO_DISCH` is VIO's own, [`Outputs::vio_discharge`]: neither writes the
/// other's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct SbuOutputs {
    /// P2 `SBU_TO_USB`: the SBU lines on hub port 4 (U906).
    pub to_usb: bool,
    /// P5 `SBU_OD_EN`.
    pub open_drain: SbuOpenDrain,
    /// P7 `SBU_PU_EN`: the target-side 2.2K pull-ups to VIO.
    pub pull_ups: bool,
}

impl SbuOutputs {
    /// Everything off the SBU lines.
    pub const SAFE: Self = Self {
        to_usb: false,
        open_drain: SbuOpenDrain::Isolated,
        pull_ups: false,
    };
}

/// What the expander's outputs do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Outputs {
    /// P0 `RELAY_EN`: RL1-RL2 closed.
    pub relay: bool,
    /// P1 `VBUS_HDR_EN`: the header's VBUS_SW on.
    pub header_vbus: bool,
    /// P3 `DATA_CUT`: the plug's USB data disconnected.
    pub data_cut: bool,
    /// P6 `VIO_DISCH`: VIO pulled to GND through 330 ohm.
    pub vio_discharge: bool,
    pub sbu: SbuOutputs,
}

impl Outputs {
    /// Every switch off, the same levels the board's pulls give after a reset.
    pub const SAFE: Self = Self {
        relay: false,
        header_vbus: false,
        data_cut: false,
        vio_discharge: true,
        sbu: SbuOutputs::SAFE,
    };

    /// The registers that give these outputs.
    pub const fn registers(self) -> Registers {
        const fn level(on: bool, pin: u8) -> u8 {
            if on { pin } else { 0 }
        }
        Registers {
            // P4 and P5 stay 0: neither is ever driven high, whatever the direction register holds
            output: level(self.relay, P0_RELAY_EN)
                | level(self.header_vbus, P1_VBUS_HDR_EN)
                | level(self.sbu.to_usb, P2_SBU_TO_USB)
                | level(self.data_cut, P3_DATA_CUT)
                | level(self.vio_discharge, P6_VIO_DISCH)
                | level(self.sbu.pull_ups, P7_SBU_PU_EN),
            config: P4_FLT_N
                | level(
                    matches!(self.sbu.open_drain, SbuOpenDrain::Enabled),
                    P5_SBU_OD_EN,
                ),
        }
    }
}

/// The shadow of the expander's output and direction registers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Registers {
    output: u8,
    /// 1 = input.
    config: u8,
}

impl Registers {
    /// Whether every driven pin of `input` is at its level: not so after the expander lost its supply, or with a short
    /// on a line.
    const fn drives(self, input: u8) -> bool {
        (input ^ self.output) & !self.config == 0
    }
}

/// The bus lines with the supply of their pull-ups, the hub's reset line and a clock.
pub trait Board: Lines {
    /// `HUB_I2C_EN`, the supply of the bus pull-ups.
    fn set_bus_supply(&mut self, on: bool);
    /// Pulls the hub's RESET_N low (`true`) or releases it.
    fn hold_hub_reset(&mut self, held: bool);
    /// RESET_N as the MCU reads it.
    fn hub_reset_is_high(&self) -> bool;
    /// A free-running count of microseconds; it may wrap.
    fn now_us(&self) -> u32;
}

/// Why a transfer with the expander failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ExpanderError {
    Bus(BusError),
    /// A driven pin does not have its level.
    Readback,
}

impl From<BusError> for ExpanderError {
    fn from(e: BusError) -> Self {
        Self::Bus(e)
    }
}

/// The hub's reset line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum HubReset {
    /// Held low by the firmware since then.
    Held { since_us: u32 },
    /// Released; read low, or released, at `low_us`.
    Rising { low_us: u32 },
    /// High for longer than [`RESET_RISE_US`].
    Up,
}

/// What a [`Expander::step`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Outcome {
    /// No transfer: the hub's reset line does not allow one yet.
    Waiting,
    /// The expander answers, every output is at [`Outputs::SAFE`]: the first transfer after a start or a loss.
    Found,
    /// The outputs are as wanted.
    Settled,
    /// A transfer failed in all its tries. Every switch is off; [`Expander::is_up`] says whether the expander answers
    /// again.
    Lost(ExpanderError),
    /// Still no answer. Every switch is off.
    Down(ExpanderError),
    /// A transfer failed, and so did switching everything off: the MCU must reset, which resets the expander.
    Stuck(ExpanderError),
}

/// The answer of [`Expander::step`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    pub outcome: Outcome,
    /// Call again after this long, us, or as soon as the wanted outputs change.
    pub again_us: u32,
    /// Failed tries in this step.
    pub errors: u8,
}

/// The owner of the internal bus, the expander on it and the hub's reset line.
pub struct Expander<B> {
    board: B,
    hub: HubReset,
    /// What the expander holds, `None` while it is unknown: after a start or a loss.
    held: Option<Outputs>,
    /// A write that switches something on went out, and no complete write of [`Outputs::SAFE`] since.
    may_be_on: bool,
    /// When the last transfer of an expander that doesn't answer ended.
    failed_us: Option<u32>,
    fault: bool,
    errors: u8,
}

impl<B: Board> Expander<B> {
    /// Takes the bus switched off, both lines low. `hold_hub`: the hub starts in reset, until the [`Self::step`]
    /// [`RESET_LOW_US`] later.
    pub fn new(mut board: B, hold_hub: bool) -> Self {
        board.set_bus_supply(false);
        board.set_scl(false);
        board.set_sda(false);
        board.hold_hub_reset(hold_hub);
        let now_us = board.now_us();
        Self {
            board,
            hub: if hold_hub {
                HubReset::Held { since_us: now_us }
            } else {
                // what RESET_N did before is not known
                HubReset::Rising { low_us: now_us }
            },
            held: None,
            may_be_on: false,
            failed_us: None,
            fault: false,
            errors: 0,
        }
    }

    /// Pulls the hub's reset low. [`Self::step`] releases it after [`RESET_LOW_US`]; [`Self::holds_hub`] is false from
    /// then on.
    pub fn reset_hub(&mut self) {
        self.board.hold_hub_reset(true);
        self.hub = HubReset::Held {
            since_us: self.board.now_us(),
        };
    }

    /// Whether the firmware holds the hub in reset.
    pub fn holds_hub(&self) -> bool {
        matches!(self.hub, HubReset::Held { .. })
    }

    /// Whether the expander answers and its outputs are known.
    pub fn is_up(&self) -> bool {
        self.held.is_some()
    }

    /// The outputs as the expander confirmed them, `None` while they are not known.
    pub fn held(&self) -> Option<Outputs> {
        self.held
    }

    /// `~FLT` low at the last reading: U601 or one of the TPD6S300A reports a fault. `false` while the expander does not
    /// answer.
    pub fn fault(&self) -> bool {
        self.fault && self.is_up()
    }

    /// Brings the outputs to `want`, or reads the inputs when they are there already. Only after [`Outcome::Found`] is
    /// `want` looked at; until then the outputs are off.
    ///
    /// Switching header VBUS off does not wait for the hub: RESET_N goes low again for the transfer, and the hub's reset
    /// starts over.
    pub fn step(&mut self, want: Outputs) -> Step {
        self.errors = 0;
        let now_us = self.board.now_us();
        match self.hub {
            HubReset::Held { since_us } => {
                let low_us = now_us.wrapping_sub(since_us);
                if low_us < RESET_LOW_US {
                    return self.waiting(RESET_LOW_US - low_us);
                }
                let outcome = if self.cuts_header_vbus(want) {
                    self.transfer(want)
                } else {
                    Outcome::Waiting
                };
                self.board.hold_hub_reset(false);
                self.hub = HubReset::Rising {
                    low_us: self.board.now_us(),
                };
                self.ended(outcome, RESET_SAMPLE_US)
            }
            HubReset::Rising { .. } if self.cuts_header_vbus(want) => {
                self.reset_hub();
                self.waiting(RESET_LOW_US)
            }
            HubReset::Rising { low_us } => {
                if !self.board.hub_reset_is_high() {
                    self.hub = HubReset::Rising { low_us: now_us };
                    return self.waiting(RESET_SAMPLE_US);
                }
                let high_us = now_us.wrapping_sub(low_us);
                if high_us < RESET_RISE_US {
                    return self.waiting(RESET_SAMPLE_US.min(RESET_RISE_US - high_us));
                }
                self.hub = HubReset::Up;
                self.step_up(now_us, want)
            }
            HubReset::Up if !self.board.hub_reset_is_high() => {
                self.hub = HubReset::Rising { low_us: now_us };
                self.waiting(RESET_SAMPLE_US)
            }
            HubReset::Up => self.step_up(now_us, want),
        }
    }

    /// A step with the hub running.
    fn step_up(&mut self, now_us: u32, want: Outputs) -> Step {
        if let Some(failed_us) = self.failed_us {
            let left_us = RETRY_US.saturating_sub(now_us.wrapping_sub(failed_us));
            if left_us > 0 {
                return self.waiting(left_us);
            }
        }
        let outcome = self.transfer(want);
        let again_us = if self.is_up() {
            FAULT_POLL_US
        } else {
            RETRY_US
        };
        self.ended(outcome, again_us)
    }

    /// Whether `want` switches the header's VBUS_SW off, which the guard on its voltage may be asking for.
    fn cuts_header_vbus(&self, want: Outputs) -> bool {
        self.held.is_some_and(|held| held.header_vbus) && !want.header_vbus
    }

    const fn waiting(&self, again_us: u32) -> Step {
        self.ended(Outcome::Waiting, again_us)
    }

    const fn ended(&self, outcome: Outcome, again_us: u32) -> Step {
        Step {
            outcome,
            again_us,
            errors: self.errors,
        }
    }

    /// One transfer with the bus supply on for its time only.
    fn transfer(&mut self, want: Outputs) -> Outcome {
        // the expander sees a stop when the bus comes up and a start when it goes away, nothing in between
        self.board.set_bus_supply(true);
        self.board.half_period();
        self.board.set_scl(true);
        self.board.half_period();
        self.board.set_sda(true);
        self.board.half_period();
        let outcome = self.exchange(want);
        self.board.set_sda(false);
        self.board.half_period();
        self.board.set_scl(false);
        self.board.half_period();
        self.board.set_bus_supply(false);
        outcome
    }

    fn exchange(&mut self, want: Outputs) -> Outcome {
        let Some(held) = self.held else {
            return match self.switch_off() {
                Ok(()) => Outcome::Found,
                Err(e) => Outcome::Down(e),
            };
        };
        let done = if want == held {
            self.tries(|s| s.read_back(held.registers()))
        } else {
            self.may_be_on |= want != Outputs::SAFE;
            self.tries(|s| s.write(want.registers()))
        };
        match done {
            Ok(()) => {
                self.held = Some(want);
                self.may_be_on = want != Outputs::SAFE;
                Outcome::Settled
            }
            Err(e) => match self.switch_off() {
                Err(_) if self.may_be_on => Outcome::Stuck(e),
                _ => Outcome::Lost(e),
            },
        }
    }

    /// Writes every register for [`Outputs::SAFE`].
    fn switch_off(&mut self) -> Result<(), ExpanderError> {
        self.held = None;
        let done = self.tries(|s| {
            s.write(Outputs::SAFE.registers())?;
            Ok(soft_i2c::write_register(
                &mut s.board,
                ADDRESS,
                REG_POLARITY,
                0,
            )?)
        });
        match done {
            Ok(()) => {
                self.held = Some(Outputs::SAFE);
                self.may_be_on = false;
                self.failed_us = None;
            }
            Err(_) => self.failed_us = Some(self.board.now_us()),
        }
        done
    }

    /// Runs `transfer` until it succeeds, [`TRIES_MAX`] times at most.
    fn tries(
        &mut self,
        mut transfer: impl FnMut(&mut Self) -> Result<(), ExpanderError>,
    ) -> Result<(), ExpanderError> {
        let mut result = transfer(self);
        for _ in 1..TRIES_MAX {
            if result.is_ok() {
                return result;
            }
            self.errors += 1;
            // what holds the bus shows in the next try
            result = match soft_i2c::clear(&mut self.board) {
                Ok(()) => transfer(self),
                Err(e) => Err(e.into()),
            };
        }
        if result.is_err() {
            self.errors += 1;
        }
        result
    }

    /// Output register first, then the direction, then the levels read back.
    fn write(&mut self, r: Registers) -> Result<(), ExpanderError> {
        soft_i2c::write_register(&mut self.board, ADDRESS, REG_OUTPUT, r.output)?;
        soft_i2c::write_register(&mut self.board, ADDRESS, REG_CONFIG, r.config)?;
        self.read_back(r)
    }

    fn read_back(&mut self, r: Registers) -> Result<(), ExpanderError> {
        let input = soft_i2c::read_register(&mut self.board, ADDRESS, REG_INPUT)?;
        if !r.drives(input) {
            return Err(ExpanderError::Readback);
        }
        self.fault = input & P4_FLT_N == 0;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
