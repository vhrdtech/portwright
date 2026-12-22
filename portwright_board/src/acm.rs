//! The serial port function (CDC-ACM, API-20): a second door to `uart[0]`, for any terminal program.
//!
//! **One owner at a time.** [`Door`] decides when the serial port has the UART. A terminal that opens the port (DTR)
//! gets the UART while it is free. Is it in use, the port says so and stays shut until it is opened again: it never
//! takes the UART from someone, also not later on its own. While VIO is off it waits, and opens once VIO is on.
//! `sbu.release` ends a session of the serial port as it ends every other one.
//!
//! **What the person sees.** A terminal has no error channel, so the reason goes into the received text, one line,
//! once: [`Text`].
//!
//! The line settles for [`SETTLE_MS`] before it is used: Linux raises DTR before it sends the line setting.

use crate::sbu::BREAK_MS_MAX;
use ww_uart::{Baud, DataBits, Mode, Parity, StopBits, UartConfig};

/// How long DTR and the line setting must stay the same before the port acts on them.
pub const SETTLE_MS: u32 = 20;
/// How long a session may be unable to send before the terminal is told: `vio.set_level` goes through 0 V, and a
/// target that restarts is off for a moment.
pub const TROUBLE_MS: u32 = 1_000;
/// Bytes still to be sent hold up the end of a session while they go out: until none went for this long. A chunk of 128
/// bytes takes 4.7 s at 300 baud.
pub const DRAIN_MS: u32 = 5_000;
/// The shortest break: a terminal that ends it at once still sends one.
pub const BREAK_MS_MIN: u32 = 10;

/// The line setting of a terminal, as far as `uart[0]` can have it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Line {
    pub baud: u32,
    pub data_bits: DataBits,
    pub parity: Parity,
    pub stop_bits: StopBits,
}

impl Line {
    /// 115200 8N1, the line before a terminal set one.
    pub const DEFAULT: Line = Line {
        baud: 115_200,
        data_bits: DataBits::Eight,
        parity: Parity::None,
        stop_bits: StopBits::Stop1,
    };

    /// The line coding of SET_LINE_CODING as it is on the wire (PSTN 1.2 Table 17). `None` for what `uart[0]` has no
    /// setting for: mark and space parity, 1.5 stop bits, data bits other than 7 and 8. The baud rate is not checked.
    pub fn from_coding(raw: [u8; 7]) -> Option<Self> {
        let [b0, b1, b2, b3, stop, parity, data] = raw;
        Some(Self {
            baud: u32::from_le_bytes([b0, b1, b2, b3]),
            stop_bits: match stop {
                0 => StopBits::Stop1,
                2 => StopBits::Stop2,
                _ => return None,
            },
            parity: match parity {
                0 => Parity::None,
                1 => Parity::Odd,
                2 => Parity::Even,
                _ => return None,
            },
            data_bits: match data {
                7 => DataBits::Seven,
                8 => DataBits::Eight,
                _ => return None,
            },
        })
    }

    /// The setting for `uart[0].configure`, with the back-feed guard as in `settings.uart_plug`.
    pub fn config(self, prevent_back_feed: bool) -> UartConfig {
        UartConfig {
            baud_rate: Baud::base(self.baud),
            data_bits: self.data_bits,
            parity: self.parity,
            stop_bits: self.stop_bits,
            mode: Mode::Asynchronous,
            prevent_back_feed,
            io_level: None,
            idle_chars: ww_si::Fixed::new(1),
        }
    }
}

/// How long a break asked for `ms` is, `None` for one until the terminal ends it: that one ends after
/// [`BREAK_MS_MAX`] at the latest.
pub fn break_ms(ms: Option<u16>) -> u32 {
    ms.map_or(BREAK_MS_MAX, |ms| {
        u32::from(ms).clamp(BREAK_MS_MIN, BREAK_MS_MAX)
    })
}

/// Why the port cannot send now.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// VIO is off.
    Vio,
    /// The I/O expander does not answer: the lines cannot be connected.
    Expander,
    /// The target's level is below VIO.
    TargetLevel,
    /// The target has no power, and the back-feed guard is on.
    NoPower,
}

impl Trouble {
    /// A session cannot start: the lines have no supply or no path.
    const fn blocks(self) -> bool {
        matches!(self, Self::Vio | Self::Expander)
    }

    const fn text(self) -> Text {
        match self {
            Self::Vio => Text::VioOff,
            Self::Expander => Text::Expander,
            Self::TargetLevel => Text::TargetLevel,
            Self::NoPower => Text::NoPower,
        }
    }
}

/// A line the terminal shows.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Text {
    VioOff,
    Expander,
    TargetLevel,
    NoPower,
    InUse,
    Released,
    Unsupported,
}

/// The longest [`Text`]: the buffer to the host has room for it.
pub const TEXT_MAX: usize = 160;

impl Text {
    pub const ALL: [Text; 7] = [
        Text::VioOff,
        Text::Expander,
        Text::TargetLevel,
        Text::NoPower,
        Text::InUse,
        Text::Released,
        Text::Unsupported,
    ];

    /// The line with its line ends, on a line of its own.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::VioOff => {
                "\r\n[portwright] VIO is off, nothing is sent. Set it to the target's level: pw vio detect, or pw vio set VOLT\r\n"
            }
            Self::Expander => {
                "\r\n[portwright] The I/O expander does not answer, nothing is sent. Plug the dongle in again\r\n"
            }
            Self::TargetLevel => {
                "\r\n[portwright] The target's level is below VIO, nothing is sent. pw vio status shows both\r\n"
            }
            Self::NoPower => {
                "\r\n[portwright] The target has no power, nothing is sent. Switch it on: pw power on\r\n"
            }
            Self::InUse => {
                "\r\n[portwright] The SBU lines are in use, see pw sbu status. Free them with pw sbu release, then open this port again\r\n"
            }
            Self::Released => {
                "\r\n[portwright] The SBU lines were released. Open this port again to go on\r\n"
            }
            Self::Unsupported => {
                "\r\n[portwright] Line setting not supported, the last one stays. 7 or 8 data bits, parity N, E or O, 1 or 2 stop bits\r\n"
            }
        }
    }
}

/// What the port looks like now, for [`Door::step`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Look {
    /// Since boot, wrapping.
    pub now_ms: u32,
    /// DTR: a program has the port open.
    pub open: bool,
    /// Times DTR rose.
    pub opens: u32,
    pub line: Line,
    /// Line settings refused so far.
    pub refused: u32,
    /// Bytes of the terminal that are not on the line yet.
    pub pending: u32,
    /// The session of the serial port still runs.
    pub running: bool,
    pub trouble: Option<Trouble>,
}

/// What to do after a [`Door::step`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Stay,
    /// Take the UART for this line and tell [`Door::opened`] how it went. A session that runs already starts again
    /// with the new line: it keeps the UART.
    Open(Line),
    /// End the session.
    Close,
}

/// What happens to bytes of the terminal.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Gate {
    /// No program has the port open: dropped.
    Closed,
    /// Not taken yet: the line is about to change.
    Hold,
    /// To the line.
    Pass,
    /// Dropped: the port has no UART. A host that cannot get rid of them would hang at the end of the program.
    Drop,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Phase {
    Closed,
    /// Open, and the line settles.
    Opening,
    /// Open without the UART until the lines have their supply.
    Waiting,
    /// The serial port has the UART.
    Owner,
    /// Open without the UART: only another open tries again.
    Shut,
}

/// Decides when the serial port has `uart[0]`, see the module.
#[derive(Copy, Clone, Debug)]
pub struct Door {
    phase: Phase,
    /// DTR, its count and the line of the last look, and since when they are so.
    seen: (bool, u32, Line),
    since: u32,
    /// The line of the session.
    line: Line,
    refused: u32,
    pending: u32,
    pending_since: u32,
    trouble: Option<Trouble>,
    trouble_since: u32,
    /// The terminal knows about `trouble`.
    told: bool,
    text: Option<Text>,
}

impl Door {
    /// Closed, with the line the port has at boot.
    pub const fn new(line: Line) -> Self {
        Self {
            phase: Phase::Closed,
            seen: (false, 0, line),
            since: 0,
            line,
            refused: 0,
            pending: 0,
            pending_since: 0,
            trouble: None,
            trouble_since: 0,
            told: false,
            text: None,
        }
    }

    /// Whether a program has the port open, or a session still ends: the port needs a look every
    /// [`SETTLE_MS`] or so.
    pub fn is_active(&self) -> bool {
        self.phase != Phase::Closed
    }

    /// The line of the session, or of the last one.
    pub fn line(&self) -> Line {
        self.line
    }

    pub fn gate(&self) -> Gate {
        match self.phase {
            Phase::Closed => Gate::Closed,
            Phase::Opening => Gate::Hold,
            Phase::Waiting | Phase::Shut => Gate::Drop,
            Phase::Owner if self.seen.0 && self.seen.2 != self.line => Gate::Hold,
            Phase::Owner => Gate::Pass,
        }
    }

    /// The line to show in the terminal, once.
    pub fn take_text(&mut self) -> Option<Text> {
        self.text.take()
    }

    /// One look at the port.
    pub fn step(&mut self, look: &Look) -> Step {
        let reopened = look.opens != self.seen.1;
        let seen = (look.open, look.opens, look.line);
        if seen != self.seen {
            self.seen = seen;
            self.since = look.now_ms;
        }
        let settled = look.now_ms.wrapping_sub(self.since) >= SETTLE_MS;
        if look.pending != self.pending || look.pending == 0 {
            self.pending = look.pending;
            self.pending_since = look.now_ms;
        }
        if look.trouble != self.trouble || reopened {
            self.trouble = look.trouble;
            self.trouble_since = look.now_ms;
            self.told = false;
        }
        if look.refused != self.refused {
            self.refused = look.refused;
            if look.open {
                self.text = Some(Text::Unsupported);
            }
        }
        match self.phase {
            Phase::Closed | Phase::Shut if look.open && (reopened || !self.is_active()) => {
                self.phase = Phase::Opening;
                Step::Stay
            }
            Phase::Closed => Step::Stay,
            Phase::Owner => self.owner_step(look, settled),
            _ if !settled => Step::Stay,
            _ if !look.open => {
                self.phase = Phase::Closed;
                self.text = None;
                Step::Stay
            }
            Phase::Shut => Step::Stay,
            Phase::Opening | Phase::Waiting => match look.trouble.filter(|t| t.blocks()) {
                Some(t) => {
                    if self.phase == Phase::Opening {
                        self.wait_for(t);
                    }
                    Step::Stay
                }
                None => {
                    self.line = look.line;
                    Step::Open(look.line)
                }
            },
        }
    }

    fn owner_step(&mut self, look: &Look, settled: bool) -> Step {
        if !look.running {
            // `sbu.release`, or a VBUS cycle that released the lines
            self.phase = Phase::Shut;
            self.text = look.open.then_some(Text::Released);
            return Step::Stay;
        }
        if settled && (!look.open || look.line != self.line) {
            let drained =
                look.pending == 0 || look.now_ms.wrapping_sub(self.pending_since) >= DRAIN_MS;
            if !drained {
                return Step::Stay;
            }
            if look.open {
                self.line = look.line;
                return Step::Open(look.line);
            }
            self.phase = Phase::Closed;
            self.text = None;
            return Step::Close;
        }
        if let Some(t) = look.trouble
            && look.open
            && !self.told
            && look.now_ms.wrapping_sub(self.trouble_since) >= TROUBLE_MS
        {
            self.told = true;
            self.text = Some(t.text());
        }
        Step::Stay
    }

    /// How the [`Step::Open`] went. `Err` with the trouble the lines have, or `None` when something else has the
    /// UART or the lines.
    pub fn opened(&mut self, result: Result<(), Option<Trouble>>) {
        match result {
            Ok(()) => self.phase = Phase::Owner,
            Err(Some(t)) if self.phase == Phase::Waiting => self.trouble = Some(t),
            Err(Some(t)) => self.wait_for(t),
            Err(None) => {
                self.phase = Phase::Shut;
                self.text = Some(Text::InUse);
            }
        }
    }

    fn wait_for(&mut self, t: Trouble) {
        self.phase = Phase::Waiting;
        self.text = Some(t.text());
    }
}

#[cfg(test)]
mod tests;
