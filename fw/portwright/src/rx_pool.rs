//! The received bytes of both UARTs on their way to the host (FW-42): the slots and the pool that shares them,
//! `portwright_board::rx_pool`, which has the rule. The receive tasks (`src/uart.rs`, `src/sbu_uart.rs`) fill slots
//! through [begin], the server task sends them ([next], [release]) and says which streams are open.
//!
//! All of them run on the thread-mode executor. A slot has one user at a time: its producer between [begin] and the
//! drop of the [Chunk], the server task between [next] and [release].

use core::cell::{RefCell, UnsafeCell};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
pub use portwright_board::rx_pool::{
    CHUNK_MAX, Port, RX_FRAMING, RX_OVERRUN, RX_PARITY, RxSlot, Stream,
};
use portwright_board::rx_pool::{RX_SLOTS, RxPool, Take};

/// The first bytes of a received chunk, read before it gets a slot.
pub const HEAD: usize = 64;

static POOL: Mutex<CriticalSectionRawMutex, RefCell<RxPool<RX_SLOTS>>> =
    Mutex::new(RefCell::new(RxPool::new()));
static SLOTS: Slots = Slots(UnsafeCell::new([RxSlot::EMPTY; RX_SLOTS]));

struct Slots(UnsafeCell<[RxSlot; RX_SLOTS]>);

// Safety: the pool gives each slot to one user at a time, see the module
unsafe impl Sync for Slots {}

impl Slots {
    fn slot(&self, i: u8) -> *mut RxSlot {
        // the pool's indices are below RX_SLOTS; the remainder of a power of two is a mask
        const { assert!(RX_SLOTS.is_power_of_two()) };
        unsafe { (self.0.get() as *mut RxSlot).add(i as usize % RX_SLOTS) }
    }
}

fn with<R>(f: impl FnOnce(&mut RxPool<RX_SLOTS>) -> R) -> R {
    POOL.lock(|p| f(&mut p.borrow_mut()))
}

/// A slot that a producer adds bytes to; the server task has it from the drop on. The producer must not wait while it
/// has one: the server task could get to the slot.
pub struct Chunk {
    port: Port,
    index: u8,
    slot: &'static mut RxSlot,
    /// Not queued yet, else more bytes for the newest one queued.
    new: bool,
}

impl Chunk {
    pub fn slot(&mut self) -> &mut RxSlot {
        self.slot
    }
}

impl Drop for Chunk {
    fn drop(&mut self) {
        if self.new {
            with(|p| p.fill(self.port, self.index));
        }
        crate::uart::wake();
    }
}

/// A slot of the port of `stream` with `head` in it, for more bytes of `tag`; the port's newest one when it has room and
/// the bytes are of the same kind. `None`: `head` is lost, as no slot is free, or as no host listens. `lost` counts the
/// bytes lost since the last slot, for the next one, and `flags` are the line errors before `head`.
pub fn begin(
    stream: Stream,
    tag: u8,
    flags: &mut u8,
    lost: &mut u32,
    head: &[u8],
) -> Option<Chunk> {
    let port = stream.port();
    if *lost == 0
        && *flags == 0
        && let Some(index) = with(|p| p.newest(stream))
    {
        // Safety: the server task is at an older slot and does not run before this task waits
        let slot = unsafe { &mut *SLOTS.slot(index) };
        if slot.takes(tag, head.len()) {
            put(slot, head);
            return Some(Chunk {
                port,
                index,
                slot,
                new: false,
            });
        }
    }
    match with(|p| p.take(stream, lost)) {
        Take::Slot(index) => {
            // Safety: the pool gave it to this caller alone
            let slot = unsafe { &mut *SLOTS.slot(index) };
            slot.start(tag, core::mem::take(flags), core::mem::take(lost));
            put(slot, head);
            Some(Chunk {
                port,
                index,
                slot,
                new: true,
            })
        }
        Take::Full => {
            *lost = lost.saturating_add(head.len() as u32);
            None
        }
        Take::Closed => {
            *flags = 0;
            let n = core::mem::take(lost).saturating_add(head.len() as u32);
            with(|p| {
                p.miss(stream, n);
                if stream == Stream::PlugRx && crate::sbu_uart::tapped() {
                    p.miss(Stream::PlugMonitor, n);
                }
            });
            None
        }
    }
}

/// Puts `head` into a slot that has room for it; what did not go in would show up as lost there.
fn put(slot: &mut RxSlot, head: &[u8]) {
    if slot.push(head).is_err() {
        cnt::cnt!(uart_rx_slot_full: u32, warn);
        slot.lost = slot.lost.saturating_add(head.len() as u32);
    }
}

/// The next slot to send, of the ports in turn; [release] frees it once sent. Only the server task calls it.
pub fn next() -> Option<(Port, &'static RxSlot)> {
    let (port, index) = with(|p| p.oldest())?;
    // Safety: a queued slot is the server task's until `release`; a producer adds to the newest one only, never to the
    // oldest
    Some((port, unsafe { &*SLOTS.slot(index) }))
}

/// Frees the slot [next] gave for `port`.
pub fn release(port: Port) {
    with(|p| p.release(port));
}

/// A host opened `stream`: its port gets slots from now on.
pub fn open(stream: Stream) {
    with(|p| p.open(stream));
}

/// The host closed `stream`, or is gone.
pub fn close(stream: Stream) {
    with(|p| p.close(stream));
}

/// Bytes that came for `stream` while nobody listened to its port, since the last call.
pub fn take_missed(stream: Stream) -> u32 {
    with(|p| p.take_missed(stream))
}

/// Received bytes `port` can hold for the host: the whole pool, or half while the other port is open too.
pub fn capacity(port: Port) -> usize {
    with(|p| p.limit(port)) * CHUNK_MAX
}
