//! The header UART (`uart[1]`) as a loopback in software: what a host writes comes back through the release's receive
//! pool and stream. No pin, no USART. It is the load for USB and WebSocket clients side by side.

use crate::taken::{taken, write_all};
use embassy_futures::yield_now;
use embassy_stm32::usart;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use embassy_sync::signal::Signal;
use portable_atomic::{AtomicU32, Ordering}; // the M0+ has no atomic read-modify-write

use crate::rx_pool::{self, HEAD, Stream};

pub type LineConfig = usart::Config;

pub const MIN_BAUD: u32 = 4;
pub const MAX_BAUD: u32 = 8_000_000;
pub const TX_BUF: usize = 2048;

static LINE: Pipe<CriticalSectionRawMutex, TX_BUF> = Pipe::new();
static TX_DONE: AtomicU32 = AtomicU32::new(0);
static EVENT: Signal<CriticalSectionRawMutex, ()> = Signal::new();

#[embassy_executor::task]
pub async fn loopback_task() {
    let mut lost = 0;
    loop {
        let mut head = [0; HEAD];
        let n = LINE.read(&mut head).await;
        let received = taken(&head, n);
        // a chunk queues itself when it is dropped
        drop(rx_pool::begin(
            Stream::HeaderRx,
            0,
            &mut 0,
            &mut lost,
            received,
        ));
        TX_DONE.fetch_add(n as u32, Ordering::Relaxed);
        EVENT.signal(());
        yield_now().await;
    }
}

/// The loopback has no rate: every one in the range is exact.
pub fn rate_for(baud: u32) -> Option<u32> {
    (MIN_BAUD..=MAX_BAUD).contains(&baud).then_some(baud)
}

pub fn configure(_config: LineConfig) {}

pub fn tx_write(data: &[u8]) -> usize {
    write_all(&LINE, data)
}

pub fn take_tx_done() -> u32 {
    TX_DONE.swap(0, Ordering::Relaxed)
}

pub fn wake() {
    EVENT.signal(());
}

pub async fn wait_event() {
    EVENT.wait().await
}
