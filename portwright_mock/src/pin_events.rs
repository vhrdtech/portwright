//! The mock's `gpio[].pin[].event` (API-15): the edges on the bank pins, through the firmware's own queue and limit
//! ([portwright_board::pin_events]). They come from what a test does to a pin ([MockState::drive_pin],
//! [MockState::play_pin]), from a jumper ([MockState::jumper_header_pins]), from the scene on the plug, and from an
//! output the host switches.
//!
//! The mock's interrupt is never late: it sees two edges at the same moment one by one. The edges a real pin loses
//! without a trace ([portwright_board::pin_events], "What is counted") are not lost here.

use std::collections::VecDeque;

use portwright_api::Cause;
use portwright_board::gpio::Bank;
use portwright_board::pin_events::{self as rules, LINES, Line, Pending, Sources, Taken};
use portwright_board::pins::{Denied, Holder, MODE_OUTPUT, port_index};
use wire_weaver::prelude::*;
use ww_client_server::StreamSideband;

use super::pace::{Counting, SentCount};
use super::scene::STEP_US;
use super::server::{MockServer, api_impl};
use super::{MockState, common_error};

/// A level change on its way.
#[derive(Clone, Copy, Debug)]
struct Change {
    at_us: u64,
    index: usize,
    is_high: bool,
}

/// The edges of the bank pins and what is wired to them.
#[derive(Clone, Debug, Default)]
pub struct PinWires {
    lines: [Line; LINES],
    /// The mock's clock, [MockServer::clock_us].
    pub(crate) now_us: u64,
    /// By time.
    changes: VecDeque<Change>,
    /// Two header pins on one wire.
    jumper: Option<[u32; 2]>,
}

impl PinWires {
    /// Device time of an interrupt now: it wraps as the firmware's does.
    fn stamp_us(&self) -> u32 {
        self.now_us as u32
    }
}

fn line_of(bank: Bank, pin: u32) -> usize {
    rules::index(bank, pin as usize).unwrap_or_else(|| panic!("{} has no pin {pin}", bank.name()))
}

impl MockState {
    /// The dongle has run this long when the mock starts: for a state that no mock runs yet. Its event times are
    /// 32-bit µs, which start over every 71.6 min.
    pub fn set_uptime(&mut self, uptime: std::time::Duration) {
        self.pin_wires.now_us = uptime.as_micros() as u64;
        self.inputs.set_now_ms(uptime.as_millis() as u32);
    }

    /// The device under test puts pin `pin` of `bank` to a level now. An output keeps its own level. On the plug it
    /// needs VIO, and what the scene drives there ends.
    ///
    /// # Panics
    ///
    /// When the bank has no such pin.
    pub fn drive_pin(&mut self, bank: Bank, pin: u32, is_high: bool) {
        self.set_wire(line_of(bank, pin), is_high);
        self.follow_pins();
    }

    /// The device under test changes pin `pin` of `bank` later: `edges` are the times from now in µs, each to the
    /// other level, the first to `first_high`. The clock moves on only while a host waits (CORE-20).
    ///
    /// # Panics
    ///
    /// When the bank has no such pin.
    pub fn play_pin(&mut self, bank: Bank, pin: u32, first_high: bool, edges: &[u64]) {
        let index = line_of(bank, pin);
        let now_us = self.pin_wires.now_us;
        let changes = &mut self.pin_wires.changes;
        changes.extend(edges.iter().enumerate().map(|(i, us)| Change {
            at_us: now_us + us,
            index,
            is_high: first_high == i.is_multiple_of(2),
        }));
        changes.make_contiguous().sort_by_key(|c| c.at_us);
    }

    /// Puts a wire between two header pins: an input reads what the other one drives.
    pub fn jumper_header_pins(&mut self, a: u32, b: u32) {
        self.pin_wires.jumper = Some([a, b]);
        self.follow_pins();
    }

    /// Level of the wire at a pin, without a look at the edges it makes.
    fn set_wire(&mut self, index: usize, is_high: bool) {
        let (bank, pin) = rules::at(index);
        if Bank::at(bank) == Some(Bank::Plug) {
            let high_mv = self.vio_mv;
            let mut lines = self.target.lines_mv.unwrap_or_default();
            lines[pin as usize] = if is_high { high_mv } else { 0 };
            self.target.lines_mv = Some(lines);
        } else if let Some(p) = Bank::Header.pin(pin) {
            let state = &mut self.pins[port_index(p.mcu.port)][usize::from(p.mcu.pin)];
            if state.moder != MODE_OUTPUT {
                state.input = is_high;
            }
        }
    }

    fn follow_jumper(&mut self) {
        let Some([a, b]) = self.pin_wires.jumper else {
            return;
        };
        for (from, to) in [(a, b), (b, a)] {
            let Some(p) = Bank::Header.pin(from) else {
                continue;
            };
            let driver = self.pins[port_index(p.mcu.port)][usize::from(p.mcu.pin)];
            if driver.moder == MODE_OUTPUT {
                self.set_wire(line_of(Bank::Header, to), driver.output);
            }
        }
    }

    /// Why pin `pin` of `bank` gives no events now: another function has it, analog mode, or no way to the plug.
    fn check_watchable(&mut self, bank: Bank, pin: u32) -> Result<(), CommonError<'static, Cause>> {
        let Some(p) = bank.pin(pin) else {
            return Err(common_error(Denied::Invalid {
                arg: 0,
                reason: Cause::NoSuchPin,
            }));
        };
        let holder = match bank {
            Bank::Plug => super::sbu_holder(self.sbu_function),
            Bank::Header => self.claims_now().holder(p.mcu),
        };
        let is_analog = || {
            self.bank_pin(bank, pin)
                .is_none_or(|pin| pin.mode == ww_gpio::Mode::Analog)
        };
        match holder {
            Some(by) if by != p.holder => return Err(common_error(Denied::InUse(by))),
            Some(_) if !is_analog() => {}
            _ => {
                return Err(CommonError::WrongState {
                    reason: Detail::text("the pin is in analog mode"),
                });
            }
        }
        match p.holder {
            Holder::PlugSbu => self.check_sbu_path(),
            _ => Ok(()),
        }
    }

    /// The level a pin's events follow, `None` once the pin left the bank.
    fn watched_level(&mut self, index: usize) -> Option<bool> {
        let (bank, pin) = rules::at(index);
        let bank = Bank::at(bank)?;
        match (self.check_watchable(bank, pin), bank) {
            // between two states
            (Err(CommonError::Busy), _) => Some(self.pin_wires.lines[index].is_high()),
            (Err(_), _) => None,
            (Ok(()), Bank::Plug) => self.plug_line_level(pin as usize).ok(),
            (Ok(()), Bank::Header) => Some(self.pin(bank.pin(pin)?.mcu).input),
        }
    }

    /// Gives each pin with a stream the edge of what changed since the last look, or ends its events.
    pub(crate) fn follow_pins(&mut self) {
        self.follow_jumper();
        let at_us = self.pin_wires.stamp_us();
        for index in 0..LINES {
            if !self.pin_wires.lines[index].is_on() {
                continue;
            }
            let level = self.watched_level(index);
            let line = &mut self.pin_wires.lines[index];
            match level {
                None => line.close(),
                Some(is_high) if is_high != line.is_high() => {
                    let _open = line.interrupt(
                        at_us,
                        Pending {
                            rise: is_high,
                            fall: !is_high,
                            settled: Some(is_high),
                        },
                    );
                }
                Some(_) => {}
            }
        }
    }

    /// The clock goes on to `now_us`: what the device under test does until then, each edge at its own time.
    pub(crate) fn pins_until(&mut self, now_us: u64) {
        while let Some(change) = self.pin_wires.changes.front().copied()
            && change.at_us <= now_us
        {
            self.pin_wires.changes.pop_front();
            self.pin_wires.now_us = change.at_us;
            self.set_wire(change.index, change.is_high);
            self.follow_pins();
        }
        self.pin_wires.now_us = now_us;
        self.follow_pins();
    }

    /// Takes what a pin has for the host.
    fn take_pin_event(&mut self, index: usize) -> Option<Taken> {
        let level = self.pin_wires.lines[index]
            .is_limited()
            .then(|| self.watched_level(index))
            .flatten();
        let now_us = self.pin_wires.stamp_us();
        let line = &mut self.pin_wires.lines[index];
        let is_high = level.unwrap_or(line.is_high());
        line.take(now_us, || is_high)
    }
}

impl MockServer {
    /// `gpio[].pin[].event`, with the firmware's refusals.
    pub(crate) fn open_pin_events(
        &mut self,
        (bank, pin): (Bank, u32),
        enabled: &ww_gpio::IoPinEnabledEvents<'_>,
    ) -> Result<(), CommonError<'static, Cause>> {
        let sources = Sources::from_api(enabled).map_err(|_| CommonError::Unsupported)?;
        self.state.check_watchable(bank, pin)?;
        let index = line_of(bank, pin);
        let is_high = self.state.watched_level(index).unwrap_or(false);
        let wires = &mut self.state.pin_wires;
        let now_us = wires.stamp_us();
        wires.lines[index].open(sources, is_high, now_us);
        Ok(())
    }

    /// Follows the pins after a request or a test's change, then sends what they have.
    pub(crate) async fn send_pin_changes(&mut self, sink: &mut impl EventOut, count: &SentCount) {
        for (stream, line) in self.pin_streams.iter().zip(&mut self.state.pin_wires.lines) {
            // the host closed the stream
            if !stream.is_attached() {
                line.close();
            }
        }
        self.state.follow_pins();
        let sent_us = self.sent_us.clone();
        let mut out = Counting {
            inner: sink,
            count,
            sent: false,
            sent_us: &sent_us,
            scene_us: self.state.scene.as_ref().map(|scene| scene.now_us),
        };
        self.send_pin_events(&mut out).await;
    }

    /// Sends the edges the pins have, and the end of the stream of a pin that left its bank.
    pub(crate) async fn send_pin_events(&mut self, out: &mut impl EventOut) {
        for index in 0..LINES {
            if !self.pin_streams[index].is_attached() {
                continue;
            }
            let (bank, pin) = rules::at(index);
            while let Some(taken) = self.state.take_pin_event(index) {
                let stream = &mut self.pin_streams[index];
                match taken {
                    Taken::Lost(count) => stream.lost(u64::from(count)),
                    Taken::Edge(edge) => {
                        let ser = api_impl::stream_data_ser().gpio(bank).pin(pin);
                        let time = Some(edge.time());
                        _ = ser.event_send(stream, &edge.to_api(), 1, time, out).await;
                    }
                }
            }
            if !self.state.pin_wires.lines[index].is_on() {
                let ser = api_impl::stream_data_ser().gpio(bank).pin(pin);
                _ = ser.event_sideband_send(StreamSideband::Close, out).await;
                self.pin_streams[index].detach();
            }
        }
    }

    /// The link went down: nobody has the streams.
    pub(crate) fn detach_pin_events(&mut self) {
        self.pin_streams.iter_mut().for_each(|s| s.detach());
        self.state.pin_wires.lines.iter_mut().for_each(Line::close);
    }

    /// Time until the pins may have something for a host that waits, `None` when nothing is on its way.
    pub(crate) fn pins_next_us(&self) -> Option<u64> {
        let wires = &self.state.pin_wires;
        let is_open = |index: &usize| self.pin_streams[*index].is_attached();
        let open: Vec<usize> = (0..LINES).filter(is_open).collect();
        if open.is_empty() {
            return None;
        }
        let change_us = wires
            .changes
            .front()
            .map(|c| c.at_us.saturating_sub(wires.now_us).max(1));
        // the plug's lines follow the scene
        let follows_scene = self.state.scene.is_some() && open.iter().any(|i| rules::at(*i).0 == 0);
        let is_limited = open.iter().any(|i| wires.lines[*i].is_limited());
        let step_us = (follows_scene || is_limited).then_some(STEP_US);
        change_us.into_iter().chain(step_us).min()
    }
}
