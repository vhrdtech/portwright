//! The rules around one reading of a charger on the plug (`plug.pd.caps`, API-24): when it may start, how long the plug's
//! switch (U601) stays open for it, and who has the plug's CC afterwards. The exchange itself is [`super::sink`]; the
//! firmware (`fw/portwright/src/pd/caps.rs`) and the mock follow these rules.
//!
//! The computer's supply and the charger's must never meet on the plug, so the switch is held open from before Rd is
//! shown until the charger's VBUS is gone, and a reset in between does not end the hold ([`Session::after_reset`]).
//! While it holds, [`crate::power::Switch::set_pd_sink`] refuses whatever would close the switch: `plug.vbus_mode`,
//! the cycles, the button and `plug_vbus_at_boot`.
//!
//! | State | Rd on the plug | Switch held open | Ends with |
//! |---|---|---|---|
//! | idle | no | no | [`Session::start`] |
//! | asking | yes | yes | [`Session::rd_off`] |
//! | leaving | no | yes | plug VBUS off, for [`crate::plug_sink::DEBOUNCE_UPDATES`] updates |
//!
//! The computer may leave while the charger supplies the plug. The board then lives from the plug, and its Rd has to
//! stay: [`Change::TakeOver`] tells the exchange to end, and [`After::TakeOver`] hands the CC over to the plug's own rule
//! ([`crate::plug_sink`], FW-102).

use portwright_api::{Holder, PdCapsEnd, PdCapsError, RpCurrent};
use ww_si::{Second, Volt};

use super::sink::{End, OBJECTS_MAX, Sink};
use super::volt;
use crate::plug_sink::{Level, OFF_MV, Role};
use crate::power::micro;

/// The shortest and the longest wait for a charger's VBUS, ms.
pub const WAIT_MS: (u32, u32) = (1_000, 60_000);
/// What an exchange may take from the charger's VBUS to the contract, µs: a charger without PD gets two Hard Resets, and
/// one that takes its VBUS away for them is back within 2.5 s each time.
pub const RUN_US: u64 = 8_000_000;
/// How long an answer waits for the charger's VBUS to go once Rd is off, µs: tVBUSOFF is 650 ms.
pub const LEAVE_US: u64 = 1_000_000;

/// The plug at the moment of a start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Plug {
    /// The switch is on.
    pub switch_on: bool,
    /// A cycle is running: the switch may come on by itself.
    pub cycling: bool,
    /// `None` before the first measurement.
    pub plug_mv: Option<i32>,
    pub role: Role,
    /// An SWD session runs on the plug's SBU lines.
    pub swd: bool,
}

/// The wait of a call, µs.
pub fn wait_us(wait: &Second) -> Result<u64, PdCapsError> {
    let (min, max) = (WAIT_MS.0 * 1_000, WAIT_MS.1 * 1_000);
    micro(wait.prefix, &wait.value)
        .filter(|us| (min..=max).contains(us))
        .map(u64::from)
        .ok_or(PdCapsError::WaitRange {
            min: ww_si::Millis::new(WAIT_MS.0),
            max: ww_si::Millis::new(WAIT_MS.1),
        })
}

/// What an ADC update changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    None,
    /// The plug is free again: the switch and the CC pins are no longer held.
    Over,
    /// The computer is gone and the charger supplies the board: end the exchange, now. Repeats until
    /// [`Session::rd_off`].
    TakeOver,
}

/// What the plug's CC is after the exchange.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum After {
    /// Open, until the charger's VBUS is gone.
    Leave,
    /// The board lives from the charger: Rd again, as the plug's own role. The session is over.
    TakeOver,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Idle,
    Asking {
        /// The plug's own rule wants Rd ([`Role::Sink`]).
        take_over: bool,
    },
    Leaving(Level),
}

/// One reading of a charger at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Session(State);

impl Session {
    /// The session at a boot. `was_held`: the reset came while a session held the switch, or while the board had Rd on
    /// the plug to live from it. Rd went off with the reset, but the charger's VBUS takes its time. A board that boots
    /// from the plug keeps the switch open by that role.
    pub const fn after_reset(was_held: bool, role: Role) -> Self {
        Session(if was_held && matches!(role, Role::Released) {
            State::Leaving(Level::new(true))
        } else {
            State::Idle
        })
    }

    /// Whether the plug's switch and CC pins are held.
    pub const fn holds(&self) -> bool {
        !matches!(self.0, State::Idle)
    }

    /// Whether Rd is on the plug for a charger.
    pub const fn shows_rd(&self) -> bool {
        matches!(self.0, State::Asking { .. })
    }

    /// The exchange has to end now: [`Change::TakeOver`].
    pub const fn takes_over(&self) -> bool {
        matches!(self.0, State::Asking { take_over: true })
    }

    /// Starts one, or says why not. The caller holds the switch open and has the CC pins before it shows Rd.
    pub fn start(&mut self, plug: Plug) -> Result<(), PdCapsError> {
        if self.holds() {
            return Err(PdCapsError::Running);
        }
        if plug.role == Role::Sink {
            return Err(PdCapsError::BoardOnPlug);
        }
        if plug.switch_on || plug.cycling {
            return Err(PdCapsError::PlugVbusOn);
        }
        let mv = plug.plug_mv.ok_or(PdCapsError::NoMeasurement)?;
        if mv >= OFF_MV {
            return Err(PdCapsError::PlugPowered { plug: volt(mv) });
        }
        if plug.swd {
            return Err(PdCapsError::InUse { by: Holder::Swd });
        }
        self.0 = State::Asking { take_over: false };
        Ok(())
    }

    /// Takes one ADC update. `wanted` is what the plug's own rule asks for ([`crate::plug_sink::PlugSink::update`]).
    pub fn update(&mut self, plug_mv: i32, wanted: Option<Role>) -> Change {
        let to_sink = wanted == Some(Role::Sink);
        match &mut self.0 {
            State::Idle => Change::None,
            State::Asking { take_over } => {
                *take_over = to_sink;
                if to_sink {
                    Change::TakeOver
                } else {
                    Change::None
                }
            }
            State::Leaving(vbus) => {
                vbus.update(plug_mv);
                if to_sink || !vbus.is_on() {
                    self.0 = State::Idle;
                    Change::Over
                } else {
                    Change::None
                }
            }
        }
    }

    /// Rd is off: the exchange ended, however it did.
    pub fn rd_off(&mut self) -> After {
        match self.0 {
            State::Asking { take_over: true } => {
                self.0 = State::Idle;
                After::TakeOver
            }
            State::Asking { take_over: false } => {
                self.0 = State::Leaving(Level::new(true));
                After::Leave
            }
            State::Idle | State::Leaving(_) => After::Leave,
        }
    }
}

/// The current a charger announces with its Rp, from looks at the CC line some ms apart. The messages on the line move
/// its voltage too, for 2 ms at most, so a level counts once two looks in a row have it. The highest one stands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RpWatch {
    last: u8,
    highest: u8,
}

impl RpWatch {
    /// `vstate`: TYPEC_VSTATE_CC of a sink, from 0 for no Rp to 3 for 3 A (RM0444, UCPD_SR).
    pub fn look(&mut self, vstate: u8) {
        if vstate == self.last {
            self.highest = self.highest.max(vstate);
        }
        self.last = vstate;
    }

    pub const fn rp(&self) -> RpCurrent {
        match self.highest {
            0 => RpCurrent::None,
            1 => RpCurrent::DefaultUsb,
            2 => RpCurrent::A1_5,
            _ => RpCurrent::A3_0,
        }
    }
}

/// What a reading found, for the answer of `plug.pd.caps`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Report {
    pub rp: RpCurrent,
    /// The highest plug VBUS, mV.
    pub vbus_mv: i32,
    pub revision: Option<u8>,
    /// The Power Data Objects, the first [`Report::objects_len`] of them.
    pub objects: [u32; OBJECTS_MAX],
    pub objects_len: usize,
    /// `None` for a contract.
    pub end: Option<End>,
}

impl Report {
    /// What `sink` knows at its end. Out of line: the caller is a large async function (flash).
    #[inline(never)]
    pub fn new(sink: &Sink, rp: RpCurrent, vbus_mv: i32, end: Option<End>) -> Self {
        let mut objects = [0; OBJECTS_MAX];
        let offers = sink.offers();
        for (to, from) in objects.iter_mut().zip(offers) {
            *to = *from;
        }
        Report {
            rp,
            vbus_mv,
            revision: sink.charger_revision(),
            objects,
            objects_len: offers.len(),
            end,
        }
    }

    /// The objects the charger offered.
    pub fn objects(&self) -> &[u32] {
        self.objects.get(..self.objects_len).unwrap_or_default()
    }

    /// How it ended, or that nobody was there.
    pub fn end(&self) -> Result<PdCapsEnd, PdCapsError> {
        Ok(match self.end {
            None => PdCapsEnd::Contract,
            Some(End::NoVbus) => return Err(PdCapsError::NoCharger),
            Some(End::NoPd) => PdCapsEnd::NoPd,
            Some(End::Refused) => PdCapsEnd::Refused,
            Some(End::NoFit) => PdCapsEnd::NoFit,
            Some(End::NoAnswer) => PdCapsEnd::NoAnswer,
            Some(End::Disconnected) => PdCapsEnd::Disconnected,
            Some(End::OverVoltage { mv }) => PdCapsEnd::OverVoltage { vbus: volt(mv) },
        })
    }

    /// Plug VBUS as the API has it.
    pub fn vbus(&self) -> Volt {
        volt(self.vbus_mv)
    }
}

#[cfg(test)]
mod tests;
