//! `can[]` (API-31, FW-36, feature `can`): FDCAN1 on the plug's SBU lines, FDCAN2 on the header's H0 / H3.
//!
//! - [`driver`]: one task per controller on an interrupt executor. It alone calls the FDCAN driver (canzone), moves
//!   received frames into [`RX`] and frames of [`TX`] into the controller.
//! - [`port`]: one thread-mode task per port. It has the pins and the SBU path, and lets the port drive its TX line only
//!   while the clock is good enough and the target has power. Otherwise the controller listens.
//! - [`trim`]: keeps HSI16, the CAN clock's source, within the budget of `portwright_board::can::tolerance`.
//!
//! The server (`src/ww/can.rs`) asks a port ([`port::configure`]) or a driver ([`driver::command`]) and pumps the
//! queues. The checks and mappings are in `portwright_board::can`, tested on the host.

pub mod driver;
pub mod port;
pub mod trim;

use core::cell::{Cell, RefCell};

use cnt::cnt;
use embassy_executor::Spawner;
use embassy_stm32::peripherals::{FDCAN1, FDCAN2};
use embassy_stm32::rcc;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::Instant;
use portable_atomic::{AtomicBool, AtomicU32, Ordering};
use portwright_board::can::filter::HwFilters;
use portwright_board::can::queue::{DATA_MAX, FrameMeta, FrameQueue, MARKED_MIN, Outcome, Popped};
use portwright_board::can::{ConfigError, HwConfig, Port};
use portwright_board::per_port;
use portwright_board::per_port::PerPort;
use ww_can_bus::{FilterConfig, Mode, TxOutcome};

/// Number of ports.
pub const COUNT: usize = Port::ALL.len();
/// Bytes of a receive queue: 47 ms of 8 byte classic frames at 1 Mbit/s, 15 ms of 64 byte frames at 1 / 5 Mbit/s.
const RX_BYTES: usize = 8 * 1024;
/// Bytes of a transmit queue. The smallest frame has 4 bytes on the wire and 15 in the queue: [`TX_CREDIT`] always fits.
const TX_BYTES: usize = 7_680;
/// Bytes of a queue of outcomes: 136 of them, 7 ms of the shortest frames at 1 Mbit/s.
const DONE_BYTES: usize = 2 * 1024;
/// Credit of `can[].tx`: bytes of frames the host may have on the way.
pub const TX_CREDIT: u32 = 2048;
const _: () = assert!(TX_BYTES >= TX_CREDIT as usize / 4 * MARKED_MIN);

/// Frames of the longest kind a receive and a transmit queue hold, for the capabilities.
pub const RX_FRAMES: u16 = FrameQueue::<RX_BYTES>::FRAMES_MIN;
pub const TX_FRAMES: u16 = FrameQueue::<TX_BYTES>::FRAMES_MIN;

type Shared<T> = Mutex<CriticalSectionRawMutex, RefCell<T>>;

/// Driver to server.
static RX: PerPort<Shared<FrameQueue<RX_BYTES>>> =
    per_port!(Mutex::new(RefCell::new(FrameQueue::new())));
/// Server to driver.
static TX: PerPort<Shared<FrameQueue<TX_BYTES>>> =
    per_port!(Mutex::new(RefCell::new(FrameQueue::new())));
/// What became of the frames the host marked, driver to server.
static DONE: PerPort<Shared<FrameQueue<DONE_BYTES>>> =
    per_port!(Mutex::new(RefCell::new(FrameQueue::new())));
/// The filter lists in use. The driver reads them when it sets the controller up, the server for the host's index.
static FILTERS: PerPort<Shared<HwFilters>> =
    per_port!(Mutex::new(RefCell::new(HwFilters::ACCEPT_ALL)));
/// Credit of frames done on the bus or dropped, for the server to give back.
static TX_FREED: PerPort<AtomicU32> = per_port!(AtomicU32::new(0));
/// What each port is set to and the mode it runs in, which is listen-only while it may not drive.
static STATE: PerPort<Mutex<CriticalSectionRawMutex, Cell<(HwConfig, Mode)>>> =
    per_port!(Mutex::new(Cell::new((HwConfig::OFF, Mode::Off))));

/// The server is to look whether the observers of `status` hear of something new.
static CHANGED: PerPort<AtomicBool> = per_port!(AtomicBool::new(false));

/// The state of `port` may have changed.
fn note_change(port: Port) {
    CHANGED[port].store(true, Ordering::Release);
    crate::ww::OBSERVE.wake();
}

/// Whether the state of `port` may have changed since the last call.
pub fn take_change(port: Port) -> bool {
    CHANGED[port].swap(false, Ordering::Acquire)
}

/// The configuration asked for, and the mode in effect.
pub fn state(port: Port) -> (HwConfig, Mode) {
    STATE[port].lock(Cell::get)
}

fn set_state(port: Port, hw: HwConfig, mode: Mode) {
    STATE[port].lock(|s| s.set((hw, mode)));
    note_change(port);
}

/// The oldest received frame, or the count of frames lost there.
pub fn receive(port: Port, data: &mut [u8; DATA_MAX]) -> Option<Popped> {
    RX[port].lock(|q| q.borrow_mut().pop(data))
}

/// Queues a frame to send, `meta.stamp` being its credit. `false` without room.
pub fn send(port: Port, meta: &FrameMeta, data: &[u8]) -> bool {
    let queued = TX[port].lock(|q| q.borrow_mut().push(meta, data));
    driver::wake(port);
    queued
}

/// What became of the frame `meta`, if the host marked it.
fn done(port: Port, meta: &FrameMeta, outcome: TxOutcome) {
    if let Some(marker) = meta.marker {
        report(port, marker, meta.id, meta.extended, outcome);
    }
}

/// A marked frame that never came into the queue.
pub fn rejected(port: Port, marker: u32, id: u32, extended: bool) {
    report(port, marker, id, extended, TxOutcome::Rejected);
}

fn report(port: Port, marker: u32, id: u32, extended: bool, outcome: TxOutcome) {
    let done = Outcome {
        marker,
        id,
        extended,
        at_us: Instant::now().as_micros() as u32,
        outcome,
    };
    if !DONE[port].lock(|q| q.borrow_mut().push(&done.to_meta(), &[])) {
        cnt!(can_done_queue_full: u32);
    }
    crate::ww::OBSERVE.wake();
}

/// The oldest outcome, or the count of those lost there.
pub fn take_done(port: Port) -> Option<Popped> {
    DONE[port].lock(|q| q.borrow_mut().pop(&mut [0; DATA_MAX]))
}

/// Credit freed since the last call.
pub fn take_freed(port: Port) -> u32 {
    TX_FREED[port].swap(0, Ordering::Relaxed)
}

fn free(port: Port, credit: u32) {
    TX_FREED[port].fetch_add(credit, Ordering::Relaxed);
    crate::ww::OBSERVE.wake();
}

/// The filter lists of `port`.
pub fn with_filters<R>(port: Port, f: impl FnOnce(&mut HwFilters) -> R) -> R {
    FILTERS[port].lock(|filters| f(&mut filters.borrow_mut()))
}

/// Takes the host's filters, all or none.
pub fn set_filters(port: Port, config: &FilterConfig<'_>) -> Result<(), ConfigError> {
    let mut filters = HwFilters::ACCEPT_ALL;
    filters.fill(config)?;
    with_filters(port, |f| *f = filters);
    Ok(())
}

/// Starts the drivers, the ports and the trim. Both ports are off.
pub fn start(spawner: Spawner, r: crate::CanResources) {
    // the timers are used by their registers and their vector
    let _owned = (r.fdcan1, r.fdcan2, r.tim15);
    // one reset for both controllers: before the driver sees either
    rcc::enable_and_reset::<FDCAN1>();
    rcc::enable_and_reset::<FDCAN2>();
    driver::start();
    for port in Port::ALL {
        spawner.spawn(defmt::unwrap!(port::port_task(port)));
    }
    spawner.spawn(defmt::unwrap!(trim::trim_task(r.tim14)));
}
