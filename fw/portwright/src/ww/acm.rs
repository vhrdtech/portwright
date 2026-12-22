//! The serial port's session of `uart[0]` (feature `acm`, API-20): opened and closed here, in the server task, like
//! WireWeaver's. [Door] decides, `src/acm.rs` moves the bytes.

use super::ServerState;
use super::uart::line_config;
use crate::sbu_uart::{self, PortMode};
use crate::{acm, expander, pins, uart, vio};
use bedrock_usb::acm::{Break, Port, Status};
use cnt::cnt;
use embassy_time::Instant;
use portwright_api::UartOwner;
use portwright_board::acm::{BREAK_MS_MIN, Door, Line, Look, Step, Trouble, break_ms};
use portwright_board::pins::Holder;

/// The door, and the USART setting of the session for the monitor that takes over from it.
pub(super) struct SerialPort {
    port: Port,
    /// Break requests seen.
    breaks: u32,
    door: Door,
    config: uart::LineConfig,
    /// The rate the line really runs at.
    rate: u32,
}

impl SerialPort {
    pub(super) fn new(port: Port) -> Self {
        Self {
            port,
            breaks: 0,
            door: Door::new(Line::DEFAULT),
            config: uart::LineConfig::default(),
            rate: 0,
        }
    }
}

fn is_owner() -> bool {
    sbu_uart::port_open() && sbu_uart::owner() == UartOwner::Acm
}

/// What keeps the lines from working at all.
fn no_supply() -> Option<Trouble> {
    if vio::line_mv() == 0 {
        Some(Trouble::Vio)
    } else if expander::check_up().is_err() {
        Some(Trouble::Expander)
    } else {
        None
    }
}

impl ServerState {
    /// One look at the serial port, each turn of the server task.
    pub(super) fn acm_step(&mut self) {
        let status = self.serial.port.status();
        self.acm_break(&status);
        let was_active = self.serial.door.is_active();
        if !was_active && !status.open {
            return;
        }
        let look = Look {
            now_ms: Instant::now().as_millis() as u32,
            open: status.open,
            opens: status.opens,
            line: acm::line(&status),
            refused: status.refused,
            pending: acm::pending(),
            running: is_owner(),
            trouble: no_supply().or_else(|| self.acm_parked()),
        };
        match self.serial.door.step(&look) {
            Step::Stay => {}
            Step::Open(line) => {
                let opened = self.acm_open(line);
                self.serial.door.opened(opened);
            }
            Step::Close => self.acm_close(),
        }
        acm::set_gate(self.serial.door.gate());
        if !self.serial.door.is_active() {
            acm::forget();
        }
        if let Some(text) = self.serial.door.take_text() {
            acm::say(text);
        }
    }

    /// Sends or ends the break the terminal asked for since the last look.
    fn acm_break(&mut self, status: &Status) {
        let requests = status.breaks.wrapping_sub(self.serial.breaks);
        self.serial.breaks = status.breaks;
        if !is_owner() {
            return;
        }
        let ms = match status.line_break {
            _ if requests == 0 => {
                if !status.open {
                    sbu_uart::end_break();
                }
                return;
            }
            Break::On => break_ms(None),
            Break::Ms(ms) => break_ms(Some(ms)),
            // began and ended between two looks
            Break::Off if requests > 1 => BREAK_MS_MIN,
            Break::Off => return sbu_uart::end_break(),
        };
        if sbu_uart::send_break(ms).is_err() {
            // parked: nothing is sent, as with bytes
            cnt!(acm_break_dropped: u32);
        }
    }

    /// Why the session does not drive the lines, as far as the person can change it.
    fn acm_parked(&self) -> Option<Trouble> {
        if !is_owner() {
            None
        } else if sbu_uart::level_low() {
            Some(Trouble::TargetLevel)
        } else {
            (self.user.get().uart_plug.prevent_back_feed && sbu_uart::no_power())
                .then_some(Trouble::NoPower)
        }
    }

    /// Takes the free UART for `line`, or starts the running session again with it.
    fn acm_open(&mut self, line: Line) -> Result<(), Option<Trouble>> {
        let prevent_back_feed = self.user.get().uart_plug.prevent_back_feed;
        if !is_owner() {
            if sbu_uart::port_open() || sbu_uart::monitoring() {
                return Err(None);
            }
            if let Some(t) = no_supply() {
                return Err(Some(t));
            }
        }
        let Some((config, rate)) = line_config(&line.config(prevent_back_feed), true) else {
            // the class refuses such a line (`acm::supported`)
            cnt!(acm_line_errors: u32, warn);
            return Err(None);
        };
        if pins::claim(Holder::SbuUart).is_err() {
            // another function has the lines
            cnt!(acm_open_in_use: u32);
            return Err(None);
        }
        self.serial.config = config;
        self.serial.rate = rate;
        sbu_uart::open(
            UartOwner::Acm,
            sbu_uart::Port {
                line: config,
                orientation: crate::swd::orientation(),
                mode: PortMode::Line,
                prevent_back_feed,
            },
        );
        Ok(())
    }

    /// What a monitor that follows the session watches: the terminal's line, not the one asked for.
    pub(super) fn acm_monitor_config(&self) -> ww_uart::MonitorConfig {
        let c = self.serial.door.line().config(true);
        ww_uart::MonitorConfig {
            baud_rate: ww_uart::Baud::base(self.serial.rate),
            data_bits: c.data_bits,
            parity: c.parity,
            stop_bits: c.stop_bits,
            io_level: Some(super::uart::io_level()),
            idle_chars: c.idle_chars,
        }
    }

    /// Ends the session. A monitor that followed it goes on by itself.
    fn acm_close(&mut self) {
        if sbu_uart::tapped() {
            sbu_uart::monitor(self.serial.config);
        } else {
            sbu_uart::request_stop();
        }
    }
}
