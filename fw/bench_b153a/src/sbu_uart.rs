//! The serial port's line as a loopback in software: the release's CDC-ACM code (`src/acm.rs`, `src/ww/acm.rs`) opens
//! it like the plug UART, and what a terminal sends comes back. No pin, no USART. `uart[0]` itself does not open:
//! [`crate::sbu_path::check_supplies`] refuses.

use crate::taken::{at_most, taken, write_all};
use embassy_futures::yield_now;
use embassy_stm32::usart;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use portable_atomic::{AtomicBool, Ordering};
use portwright_api::{Orientation, UartOwner};
use portwright_board::pins::Holder;

use crate::pins;
use crate::uart::TX_BUF;

pub const TAG_LINE_A: u8 = 1;
pub const TAG_LINE_B: u8 = 2;
pub const TAG_RX_B: u8 = 3;

static LINE: Pipe<CriticalSectionRawMutex, TX_BUF> = Pipe::new();
static IS_OPEN: AtomicBool = AtomicBool::new(false);
static IS_TAPPED: AtomicBool = AtomicBool::new(false);

#[derive(Copy, Clone, PartialEq, Eq, defmt::Format)]
pub enum PortMode {
    Line,
    HighZ,
    Test,
}

#[expect(dead_code, reason = "the loopback has no line to set up")]
#[derive(Clone)]
pub struct Port {
    pub line: usart::Config,
    pub orientation: Orientation,
    pub mode: PortMode,
    pub prevent_back_feed: bool,
}

#[expect(dead_code, reason = "the release's src/ww/uart.rs matches on it")]
pub enum PortError {
    WrongState,
    NoPower,
    TargetLevel,
    Unsupported,
}

#[embassy_executor::task]
pub async fn loopback_task() {
    let mut buf = [0; 64];
    loop {
        crate::acm::wait_room().await;
        let room = at_most(&mut buf, crate::acm::room().max(1));
        let n = LINE.read(room).await;
        if IS_OPEN.load(Ordering::Relaxed) {
            crate::acm::received(taken(&buf, n));
        }
        yield_now().await;
    }
}

/// Only the serial port gets here.
pub fn owner() -> UartOwner {
    if IS_OPEN.load(Ordering::Relaxed) {
        UartOwner::Acm
    } else {
        UartOwner::WireWeaver
    }
}

pub fn open(owner: UartOwner, _port: Port) {
    LINE.clear();
    IS_OPEN.store(owner == UartOwner::Acm, Ordering::Relaxed);
}

pub fn request_stop() {
    IS_OPEN.store(false, Ordering::Relaxed);
    LINE.clear();
    pins::release(Holder::SbuUart);
}

/// The port goes on as a monitor in the release; here it just closes.
pub fn monitor(_line: usart::Config) {
    request_stop();
}

pub fn monitoring() -> bool {
    false
}

pub fn set_tap(on: bool) {
    IS_TAPPED.store(on, Ordering::Relaxed);
}

pub fn tapped() -> bool {
    IS_TAPPED.load(Ordering::Relaxed)
}

pub fn port_open() -> bool {
    IS_OPEN.load(Ordering::Relaxed)
}

pub fn tx_write(data: &[u8]) -> usize {
    data.len()
}

pub fn queue(data: &[u8]) -> usize {
    write_all(&LINE, data)
}

pub fn begun() -> bool {
    true
}

pub fn level_low() -> bool {
    false
}

pub fn no_power() -> bool {
    false
}

pub fn take_tx_done() -> u32 {
    0
}

pub fn tx_pending() -> u32 {
    LINE.len() as u32
}

/// A break has nothing to come back as.
pub fn send_break(_ms: u32) -> Result<(), PortError> {
    if port_open() {
        Ok(())
    } else {
        Err(PortError::WrongState)
    }
}

pub fn end_break() {}

pub fn set_pin(_pin: ww_uart::Pin, _high: bool) -> Result<(), PortError> {
    Err(PortError::WrongState)
}
