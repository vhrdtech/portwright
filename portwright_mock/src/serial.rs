//! `uart[0]` as a serial port of the computer (API-20): the terminal's side of it, for a test.
//!
//! The firmware's rule decides who has the UART ([Door]). Its time passes only in the calls here, [LOOKS] looks of
//! [LOOK_MS] each: enough for the line to settle and for a text about a session that cannot send.

use portwright_api::{SbuFunction, UartOwner};
use portwright_board::acm::{Door, Gate, Line, Look, Step, Trouble, break_ms};
use wire_weaver::prelude::*;

use super::{MockServer, MockState, PlugUart};

const LOOK_MS: u32 = 10;
const LOOKS: u32 = 110;

/// Bytes on the lines during a session of the serial port, for the copies on `uart[0].rx` and `uart[0].monitor`.
#[derive(Clone, Debug)]
struct Copied {
    line: ww_uart::MonitorLine,
    bytes: Vec<u8>,
}

/// The serial port and the terminal program at its other end.
#[derive(Clone, Debug)]
pub struct MockSerial {
    door: Door,
    now_ms: u32,
    is_open: bool,
    opens: u32,
    refused: u32,
    line: Line,
    /// What the terminal has not read yet.
    shown: Vec<u8>,
    copies: Vec<Copied>,
    /// `uart[0].monitor` follows the session.
    pub(super) tapped: bool,
}

impl MockSerial {
    pub(super) fn new() -> Self {
        Self {
            door: Door::new(Line::DEFAULT),
            now_ms: 0,
            is_open: false,
            opens: 0,
            refused: 0,
            line: Line::DEFAULT,
            shown: Vec::new(),
            copies: Vec::new(),
            tapped: false,
        }
    }
}

impl MockState {
    /// A terminal program opens the serial port.
    pub fn serial_open(&mut self) {
        if !self.terminal.is_open {
            self.terminal.is_open = true;
            self.terminal.opens += 1;
        }
        self.serial_settle();
    }

    /// The program sets the line: the seven bytes of a CDC line coding, baud rate, stop bits, parity, data bits.
    /// Refused for one `uart[0]` does not have.
    pub fn serial_set_line(&mut self, coding: [u8; 7]) {
        match Line::from_coding(coding) {
            Some(line) => self.terminal.line = line,
            None => self.terminal.refused += 1,
        }
        self.serial_settle();
    }

    /// The program closes the port.
    pub fn serial_close(&mut self) {
        self.terminal.is_open = false;
        self.serial_settle();
    }

    /// The program sends `bytes`. They get lost when the port has no UART, as on the dongle.
    pub fn serial_send(&mut self, bytes: &[u8]) {
        self.serial_settle();
        if self.terminal.door.gate() != Gate::Pass
            || !self.plug_uart_connected()
            || !self.plug_uart_drives()
        {
            return;
        }
        if self.terminal.tapped {
            self.terminal.copies.push(Copied {
                line: ww_uart::MonitorLine::B,
                bytes: bytes.to_vec(),
            });
        }
        let back = match &mut self.scene {
            Some(scene) => scene.console_input(bytes),
            None => bytes.to_vec(),
        };
        if !back.is_empty() {
            self.terminal.shown.extend_from_slice(&back);
            self.terminal.copies.push(Copied {
                line: ww_uart::MonitorLine::A,
                bytes: back,
            });
        }
    }

    /// The program sends a break of `ms`, until it ends it for `None`; lost as bytes are.
    pub fn serial_break(&mut self, ms: Option<u16>) {
        self.serial_settle();
        if self.serial_owns() && self.plug_uart_connected() && self.plug_uart_drives() {
            self.plug_breaks.push(break_ms(ms));
        }
    }

    /// What the terminal got since the last read, as text.
    pub fn serial_read(&mut self) -> String {
        self.serial_settle();
        let shown = core::mem::take(&mut self.terminal.shown);
        String::from_utf8_lossy(&shown).into_owned()
    }

    /// The serial port has `uart[0]`.
    pub(super) fn serial_owns(&self) -> bool {
        self.sbu_function
            == SbuFunction::Uart {
                owner: UartOwner::Acm,
            }
    }

    /// `bytes` of the device on the plug for the terminal, when it has the UART.
    pub(super) fn serial_receive(&mut self, bytes: &[u8]) {
        if self.serial_owns() {
            self.terminal.shown.extend_from_slice(bytes);
        }
    }

    fn serial_settle(&mut self) {
        for _ in 0..LOOKS {
            self.terminal.now_ms = self.terminal.now_ms.wrapping_add(LOOK_MS);
            self.serial_look();
        }
    }

    fn serial_look(&mut self) {
        self.follow_sbu();
        let look = Look {
            now_ms: self.terminal.now_ms,
            open: self.terminal.is_open,
            opens: self.terminal.opens,
            line: self.terminal.line,
            refused: self.terminal.refused,
            // the mock sends what it gets at once
            pending: 0,
            running: self.serial_owns(),
            trouble: self.serial_no_supply().or_else(|| self.serial_parked()),
        };
        match self.terminal.door.step(&look) {
            Step::Stay => {}
            Step::Open(_) => {
                let opened = self.serial_take();
                self.terminal.door.opened(opened);
            }
            Step::Close => self.serial_end(),
        }
        if !self.terminal.door.is_active() {
            self.terminal.shown.clear();
        }
        if let Some(text) = self.terminal.door.take_text() {
            self.terminal
                .shown
                .extend_from_slice(text.as_str().as_bytes());
        }
    }

    fn serial_no_supply(&self) -> Option<Trouble> {
        if self.line_mv() == 0 {
            Some(Trouble::Vio)
        } else if self.expander_down {
            Some(Trouble::Expander)
        } else {
            None
        }
    }

    fn serial_parked(&self) -> Option<Trouble> {
        if !self.serial_owns() {
            None
        } else if self.target.is_low() {
            Some(Trouble::TargetLevel)
        } else if self.plug_uart_parked() {
            Some(Trouble::NoPower)
        } else {
            None
        }
    }

    /// Takes the free UART, or keeps it for another line.
    fn serial_take(&mut self) -> Result<(), Option<Trouble>> {
        if !self.serial_owns() {
            if self.plug_uart != PlugUart::Closed {
                return Err(None);
            }
            if let Some(t) = self.serial_no_supply() {
                return Err(Some(t));
            }
        }
        let function = SbuFunction::Uart {
            owner: UartOwner::Acm,
        };
        if self.take_sbu(function).is_err() {
            // another function has the lines
            return Err(None);
        }
        self.plug_uart = PlugUart::Port {
            mode: ww_uart::Mode::Asynchronous,
            prevent_back_feed: self.settings.uart_plug.prevent_back_feed,
        };
        self.target.start_uart();
        self.follow_sbu();
        Ok(())
    }

    /// Ends the session. A monitor that followed it goes on by itself.
    fn serial_end(&mut self) {
        if core::mem::take(&mut self.terminal.tapped) {
            self.plug_uart = PlugUart::Monitor;
            self.sbu_function = SbuFunction::Uart {
                owner: UartOwner::WireWeaver,
            };
        } else {
            self.plug_uart = PlugUart::Closed;
            self.sbu_function = SbuFunction::Off;
        }
    }
}

impl MockServer {
    /// What a monitor that follows the session watches: the terminal's line.
    pub(super) fn serial_monitor_config(&self) -> ww_uart::MonitorConfig {
        let c = self.state.terminal.door.line().config(true);
        ww_uart::MonitorConfig {
            baud_rate: c.baud_rate,
            data_bits: c.data_bits,
            parity: c.parity,
            stop_bits: c.stop_bits,
            io_level: Some(ww_si::Volt::milli(self.state.vio_mv)),
            idle_chars: c.idle_chars,
        }
    }

    /// Sends the copies of what the terminal and the device on the plug said, and what waited for the host.
    pub(super) async fn send_serial_copies(&mut self, out: &mut impl EventOut) {
        for copied in core::mem::take(&mut self.state.terminal.copies) {
            self.send_plug_copy(copied.line, &copied.bytes, out).await;
        }
        self.send_received(out).await;
    }
}
