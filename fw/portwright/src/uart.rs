//! The header UART, `uart[1]` (API-14): USART5 on PB3 (H1, TX) and PB4 (H2, RX), 8N1 at [BAUD] from boot until
//! the host sets another line with [configure], for `src/ww/uart.rs`.
//!
//! DMA does the moving; two tasks decouple it from the server task. `tx_task` writes what the `tx` sink put into the
//! pipe [TX] and counts it in [take_tx_done], which the server task gives back to the host as credit once the bytes
//! left the pipe and went out on the line. `rx_task` reads the receiver's DMA ring straight into the slots of [RX],
//! one chunk each, which the server task sends from ([rx_chunk]); a read that finds no free slot is lost, counted in
//! the next slot filled, so the host is told how many bytes it missed at the right place.
//!
//! With the feature `uart-replay`, `tx_task` can instead send a text capture from flash in a loop ([replay]), a
//! source at the full line rate for the receive path with a jumper from H1 to H2 (FW-42).
//!
//! A new line setting ([configure]) waits until `tx_task` has sent what it took out of [TX] (bytes the host sent
//! before `configure` go out at the old rate); then `rx_task` stops the receiver, sets the USART up and starts it again.
// without the feature only the API-facing helpers are used (`ww/uart.rs`), the tasks are not built in
#![cfg_attr(not(feature = "header-uart"), allow(dead_code))]

use core::cell::{Cell, UnsafeCell};
use core::sync::atomic::{AtomicBool, Ordering};
use defmt::{unwrap, warn};
use embassy_executor::Spawner;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_stm32::mode::Async;
use embassy_stm32::usart::{Config, Uart, UartRx, UartTx};

/// What embassy-stm32 sets the USART up with.
pub type LineConfig = Config;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Timer};
use portable_atomic::AtomicU32; // the M0+ has no atomic read-modify-write
use static_cell::StaticCell;

use crate::Irqs;

/// Line rate at boot, 8N1.
pub const BAUD: u32 = 921_600;
/// USART5's clock: PCLK, 64 MHz (`main.rs`). USART5 has no kernel clock mux on the G0B1.
const PCLK: u32 = 64_000_000;
/// Slowest rate: PCLK / 256 (the largest PRESC) / 0xFFFF (the largest BRR).
pub const MIN_BAUD: u32 = 4;
/// Fastest rate: PCLK / 8 with OVER8. Above 4 Mbaud (PCLK / 16) only PCLK / k is possible, OVER8 drops the
/// lowest bit of USARTDIV (RM0444 34.5.7): 8, 7.11, 6.4, 5.82, 5.33 Mbaud.
pub const MAX_BAUD: u32 = PCLK / 8;

/// Bytes the `tx` sink accepts ahead, its credit: the pipe [TX] holds all of them.
pub const TX_BUF: usize = 2048;
/// Received chunks held for the server task: 32 of up to 512 bytes, 28 ms at 5.8 Mbaud, for bursts above what USB
/// carries (~520 kB/s).
const RX_SLOTS: usize = 32;
/// Received bytes held for the server task, at most.
pub const RX_BUF: usize = RX_SLOTS * CHUNK_MAX;
/// `ww_uart`'s limits as buffer lengths: data bytes of one chunk received, and of one item to send.
pub const CHUNK_MAX: usize = ww_uart::UART_CHUNK_MAX.get() as usize;
pub const TX_MAX: usize = ww_uart::UART_TX_MAX.get() as usize;
/// How long `rx_task` lets received bytes gather after a read that didn't fill its buffer: the latency it adds.
const RX_GATHER: Duration = Duration::from_millis(1);
/// The receiver's DMA ring: 14 ms at 5.8 Mbaud (89 ms at [BAUD]); `rx_task` empties it at every half and idle line,
/// and after [RX_GATHER] while bytes come in.
const RX_RING: usize = 8192;

static TX: Pipe<CriticalSectionRawMutex, TX_BUF> = Pipe::new();
/// Bytes of [TX] written out on the line since the server task looked.
static TX_DONE: AtomicU32 = AtomicU32::new(0);
static RX: RxSlots<RX_SLOTS> = RxSlots::new();
/// The server task has something to do: credit to give back, or received bytes to send.
static EVENT: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// A line setting for `tx_task`, which hands it on to `rx_task` through [APPLY] once its last write is out.
static CONFIGURE: Signal<CriticalSectionRawMutex, Config> = Signal::new();
static APPLY: Signal<CriticalSectionRawMutex, Config> = Signal::new();
/// `rx_task` has set the USART up, `tx_task` goes on.
static APPLIED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static RX_RING_BUF: StaticCell<[u8; RX_RING]> = StaticCell::new();
/// The line in use, for a restart after [suspend].
static LINE: Mutex<CriticalSectionRawMutex, Cell<Option<Config>>> = Mutex::new(Cell::new(None));
/// The supervisor task runs (the feature `header-uart` is on).
static ACTIVE: AtomicBool = AtomicBool::new(false);
/// Stopped for `i2c[1]`, until [resume].
static SUSPENDED_NOW: AtomicBool = AtomicBool::new(false);
static SUSPEND: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static SUSPENDED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static RESUME: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// What `tx_task` replays from now on, empty for nothing ([replay]).
static REPLAY: Signal<CriticalSectionRawMutex, &'static [u8]> = Signal::new();

/// The text captures [replay] sends (`None` for one this firmware doesn't know), 32 KiB each (`replay/`, CR LF line ends as from a serial console).
#[cfg(feature = "uart-replay")]
pub fn capture(which: portwright_api::ReplayCapture) -> Option<&'static [u8]> {
    use portwright_api::ReplayCapture;
    Some(match which {
        ReplayCapture::Stop => &[],
        ReplayCapture::Boot => include_bytes!("../replay/boot.txt"),
        ReplayCapture::Ls => include_bytes!("../replay/ls.txt"),
        ReplayCapture::Top => include_bytes!("../replay/top.txt"),
        ReplayCapture::Unknown(_) => return None,
    })
}

/// Sends `data` on the line in a loop, by DMA straight from flash, until the next call; empty stops. Bytes of the
/// `tx` sink wait in [TX] meanwhile.
#[cfg(feature = "uart-replay")]
pub fn replay(data: &'static [u8]) {
    REPLAY.signal(data);
}

pub fn init(spawner: Spawner, r: crate::UartResources) {
    let mut config = Config::default();
    config.baudrate = BAUD;
    LINE.lock(|l| l.set(Some(config)));
    ACTIVE.store(true, Ordering::Relaxed);
    spawner.spawn(unwrap!(header_uart_task(r)));
}

/// Stops the header UART and gives H1 / H2 back to the pin table's next holder: both USART halves are dropped, so
/// the pins are analog again. Bytes not sent yet are lost (their credit comes back), received ones stay for the
/// host. At once when the UART does not run (without the feature, or already stopped).
pub async fn suspend() {
    if !ACTIVE.load(Ordering::Relaxed) {
        return;
    }
    SUSPENDED.reset();
    SUSPEND.signal(());
    SUSPENDED.wait().await;
}

/// Starts the header UART again with the last line setting, after [suspend].
pub fn resume() {
    if SUSPENDED_NOW.load(Ordering::Relaxed) {
        RESUME.signal(());
    }
}

/// The rate the USART runs at when asked for `baud`, `None` outside [MIN_BAUD]..=[MAX_BAUD]. The same choice as
/// embassy-stm32's `find_and_set_brr`: the smallest prescaler whose divider fits, the divider rounded to the nearest,
/// OVER8 when it is below 16; [line_rate] reads back what was set.
pub fn rate_for(baud: u32) -> Option<u32> {
    if baud == 0 {
        return None;
    }
    for presc in PRESC {
        let clock = PCLK / presc;
        let div = clock / baud + ((clock % baud) + baud / 2) / baud;
        if div < 16 {
            // only with presc 1: the dividers shrink with it
            return (div >= 8).then(|| rounded_div(clock, div));
        }
        if div < 0x1_0000 {
            return Some(rounded_div(clock, div));
        }
    }
    None
}

/// The dividers of PRESC, by its code.
const PRESC: [u32; 12] = [1, 2, 4, 6, 8, 10, 12, 16, 32, 64, 128, 256];

fn rounded_div(a: u32, b: u32) -> u32 {
    (a + b / 2) / b
}

/// The rate the USART runs at now, from BRR, PRESC and OVER8.
fn line_rate() -> u32 {
    let r = embassy_stm32::pac::USART5;
    let brr = r.brr().read().0 & 0xFFFF;
    let div = if r.cr1().read().over8() == embassy_stm32::pac::usart::vals::Over8::Oversampling8 {
        // USARTDIV = BRR[15:4] << 4 | BRR[2:0] << 1, the rate 2 * PCLK / USARTDIV
        (brr >> 4) << 3 | (brr & 0x7)
    } else {
        brr
    };
    // codes from 11 up divide by 256 too
    let presc = PRESC[(r.presc().read().prescaler().to_bits() as usize).min(PRESC.len() - 1)];
    if div == 0 {
        return 0;
    }
    rounded_div(PCLK / presc, div)
}

/// Sets up the line with `config` once the bytes already taken for sending are out; [rate_for] says the rate.
pub fn configure(config: Config) {
    if SUSPENDED_NOW.load(Ordering::Relaxed) {
        // `i2c[1]` has the pins: the setting is kept for the restart
        cnt::cnt!(uart_configure_while_suspended: u32);
        LINE.lock(|l| l.set(Some(config)));
        return;
    }
    CONFIGURE.signal(config);
}

/// Writes all of `data` into `pipe` that has room, returns how many bytes fit. A pipe takes only the contiguous
/// space at the end of its ring per call, so a write that wraps needs two.
fn write_all<const N: usize>(pipe: &Pipe<CriticalSectionRawMutex, N>, mut data: &[u8]) -> usize {
    let mut written = 0;
    while !data.is_empty() {
        let Ok(n) = pipe.try_write(data) else { break };
        written += n;
        data = &data[n..];
    }
    written
}

/// Queues `data` for sending, returns how many bytes fit (all of them while the host keeps to its credit).
pub fn tx_write(data: &[u8]) -> usize {
    if SUSPENDED_NOW.load(Ordering::Relaxed) {
        // `i2c[1]` has the pins: the bytes go nowhere, the host gets its credit back
        cnt::cnt!(uart_tx_dropped_suspended: u32);
        TX_DONE.fetch_add(data.len() as u32, Ordering::Relaxed);
        EVENT.signal(());
        return data.len();
    }
    write_all(&TX, data)
}

/// Bytes sent on the line since the last call, to be given back to the host as credit.
pub fn take_tx_done() -> u32 {
    TX_DONE.swap(0, Ordering::Relaxed)
}

/// The oldest received chunk, `None` when there is none; [rx_release] frees it once sent.
pub fn rx_chunk() -> Option<&'static RxSlot> {
    RX.oldest()
}

/// Frees the chunk [rx_chunk] gave.
pub fn rx_release() {
    RX.release();
}

/// Received bytes, up to one chunk, and how many were lost on the way just before them.
pub struct RxSlot {
    /// Bytes lost before these: received while every slot was full.
    pub lost: u32,
    len: u16,
    /// What the bytes came from, the producer's own code (`src/sbu_uart.rs`: `rx` or a monitor line).
    pub tag: u8,
    /// Line errors seen while receiving them, [RX_PARITY] and the other `RX_` bits.
    pub flags: u8,
    data: [u8; CHUNK_MAX],
}

/// [RxSlot::flags]: a parity error.
pub const RX_PARITY: u8 = 1;
/// [RxSlot::flags]: a framing error.
pub const RX_FRAMING: u8 = 2;
/// [RxSlot::flags]: a receiver overrun.
pub const RX_OVERRUN: u8 = 4;

impl RxSlot {
    pub fn bytes(&self) -> &[u8] {
        &self.data[..self.len as usize]
    }

    /// The line errors as `ww_uart` reports them, `None` without any.
    pub fn rx_flags(&self) -> Option<ww_uart::RxFlags> {
        (self.flags != 0).then_some(ww_uart::RxFlags {
            parity_error: self.flags & RX_PARITY != 0,
            framing_error: self.flags & RX_FRAMING != 0,
            overrun: self.flags & RX_OVERRUN != 0,
            break_detected: false,
        })
    }

    /// Fills the slot with `bytes` (up to one chunk, the rest is cut), `tag` and `flags`.
    pub fn set(&mut self, bytes: &[u8], tag: u8, flags: u8) {
        let n = bytes.len().min(self.data.len());
        self.data[..n].copy_from_slice(&bytes[..n]);
        self.len = n as u16;
        self.tag = tag;
        self.flags = flags;
    }

    /// The part of the slot without bytes yet, for [RxSlot::extend].
    pub fn rest(&mut self) -> &mut [u8] {
        &mut self.data[self.len as usize..]
    }

    /// The first `n` bytes of [RxSlot::rest] were filled.
    pub fn extend(&mut self, n: usize) {
        self.len = (self.len as usize + n).min(self.data.len()) as u16;
    }
}

/// A ring of `N` slots (a power of two) with one producer (a receive task) and one consumer (the server task): the
/// producer fills the slot at `head` and moves `head` on, the server task sends the slot at `tail` and moves `tail`
/// on. Each index is written by one side only, and a slot belongs to one side at a time, so plain loads and stores
/// do.
pub struct RxSlots<const N: usize> {
    slots: UnsafeCell<[RxSlot; N]>,
    /// Slots filled so far, wrapping.
    head: AtomicU32,
    /// Slots freed so far, wrapping.
    tail: AtomicU32,
}

// Safety: see the type; the slots between `tail` and `head` belong to the consumer, the others to the producer.
unsafe impl<const N: usize> Sync for RxSlots<N> {}

impl<const N: usize> RxSlots<N> {
    pub const fn new() -> Self {
        const { assert!(N.is_power_of_two(), "the slot index wraps by a mask") };
        const EMPTY: RxSlot = RxSlot {
            lost: 0,
            len: 0,
            tag: 0,
            flags: 0,
            data: [0; CHUNK_MAX],
        };
        RxSlots {
            slots: UnsafeCell::new([EMPTY; N]),
            head: AtomicU32::new(0),
            tail: AtomicU32::new(0),
        }
    }

    fn slot(&self, i: u32) -> *mut RxSlot {
        // N is a power of two: no division
        unsafe { (self.slots.get() as *mut RxSlot).add(i as usize % N) }
    }

    /// The producer's next slot to fill, `None` while all are full. Only the producer calls it.
    #[expect(
        clippy::mut_from_ref,
        reason = "one producer: the slot at `head` is its own"
    )]
    pub fn free(&self) -> Option<&mut RxSlot> {
        let head = self.head.load(Ordering::Relaxed);
        if head.wrapping_sub(self.tail.load(Ordering::Acquire)) as usize >= N {
            return None;
        }
        // Safety: the slot at `head` is the producer's until `fill` hands it over
        Some(unsafe { &mut *self.slot(head) })
    }

    /// Hands the slot [RxSlots::free] gave to the consumer.
    pub fn fill(&self) {
        let head = self.head.load(Ordering::Relaxed);
        self.head.store(head.wrapping_add(1), Ordering::Release);
    }

    /// The consumer's oldest slot. Only the server task calls it.
    pub fn oldest(&self) -> Option<&RxSlot> {
        let tail = self.tail.load(Ordering::Relaxed);
        if tail == self.head.load(Ordering::Acquire) {
            return None;
        }
        // Safety: the slot at `tail` is the consumer's until `release`
        Some(unsafe { &*self.slot(tail) })
    }

    /// Frees the slot [RxSlots::oldest] gave.
    pub fn release(&self) {
        let tail = self.tail.load(Ordering::Relaxed);
        self.tail.store(tail.wrapping_add(1), Ordering::Release);
    }
}

/// Makes [wait_event] complete again: the server task left received bytes for its next turn.
pub fn wake() {
    EVENT.signal(());
}

/// Completes when [take_tx_done] or [rx_chunk] have something.
pub async fn wait_event() {
    EVENT.wait().await
}

/// Owns USART5 and its pins: runs the sender and the receiver until [suspend], drops them (the pins go analog), waits
/// for [resume] and starts again with the last line setting.
#[embassy_executor::task]
async fn header_uart_task(mut r: crate::UartResources) {
    let ring = RX_RING_BUF.init([0; RX_RING]);
    loop {
        let config = LINE.lock(|l| l.get()).unwrap_or_default();
        // stale hand-offs of the session before
        CONFIGURE.reset();
        APPLY.reset();
        APPLIED.reset();
        match Uart::new(
            r.usart5.reborrow(),
            r.pb3.reborrow(),
            r.pb4.reborrow(),
            r.tx_dma.reborrow(),
            r.rx_dma.reborrow(),
            Irqs,
            config,
        ) {
            Ok(uart) => {
                let (mut tx, rx) = uart.split();
                let run = async {
                    match select(tx_loop(&mut tx), rx_loop(rx, &mut ring[..])).await {
                        Either::First(never) | Either::Second(never) => match never {},
                    }
                };
                select(SUSPEND.wait(), run).await;
            }
            Err(e) => {
                warn!("uart[1] config: {:?}", e);
                cnt::cnt!(uart_config_errors: u32, warn);
                SUSPEND.wait().await;
            }
        }
        // the halves are dropped: H1 / H2 are analog again, and what was not sent is lost
        let left = TX.len() as u32;
        TX.clear();
        TX_DONE.fetch_add(left, Ordering::Relaxed);
        EVENT.signal(());
        SUSPENDED_NOW.store(true, Ordering::Relaxed);
        SUSPENDED.signal(());
        RESUME.wait().await;
        SUSPENDED_NOW.store(false, Ordering::Relaxed);
    }
}

async fn tx_loop(tx: &mut UartTx<'_, Async>) -> core::convert::Infallible {
    let mut buf = [0u8; TX_MAX];
    let mut replaying: &'static [u8] = &[];
    loop {
        if !replaying.is_empty() {
            // the write in flight is dropped (its DMA stopped) for a new setting or capture
            match select3(CONFIGURE.wait(), REPLAY.wait(), tx.write(replaying)).await {
                Either3::First(config) => set_line(tx, config).await,
                Either3::Second(data) => replaying = data,
                Either3::Third(Ok(())) => {
                    cnt::cnt!(uart_replay_loops: u32);
                }
                Either3::Third(Err(e)) => warn!("uart[1] replay: {:?}", e),
            }
            continue;
        }
        // a new setting first: what the host sent after `configure` is for the new line
        let n = match select3(CONFIGURE.wait(), REPLAY.wait(), TX.read(&mut buf)).await {
            Either3::First(config) => {
                set_line(tx, config).await;
                continue;
            }
            Either3::Second(data) => {
                replaying = data;
                continue;
            }
            Either3::Third(n) => n,
        };
        if let Err(e) = tx.write(&buf[..n]).await {
            warn!("uart[1] tx: {:?}", e);
        }
        TX_DONE.fetch_add(n as u32, Ordering::Relaxed);
        EVENT.signal(());
    }
}

/// Waits until the last byte is out, then has `rx_task` set the line up with `config`.
async fn set_line(tx: &mut UartTx<'_, Async>, config: Config) {
    if let Err(e) = tx.flush().await {
        warn!("uart[1] flush: {:?}", e);
    }
    APPLY.signal(config);
    APPLIED.wait().await;
}

async fn rx_loop(rx: UartRx<'_, Async>, ring: &mut [u8]) -> core::convert::Infallible {
    let mut rx = rx.into_ring_buffered(ring);
    // a read with no free slot goes here and is lost
    let mut spill = [0u8; CHUNK_MAX];
    // bytes lost since the last slot filled
    let mut lost = 0u32;
    loop {
        let mut slot = RX.free();
        let buf: &mut [u8] = match slot.as_deref_mut() {
            Some(s) => &mut s.data,
            None => &mut spill,
        };
        let read = match select(APPLY.wait(), rx.read(buf)).await {
            Either::First(config) => {
                // what is still in the DMA ring goes: it was received on the old line
                rx.stop();
                if let Err(e) = rx.set_config(&config) {
                    // the handler checked it with `rate_for` and the frame match in `ww/uart.rs`
                    warn!("uart[1] config: {:?}", e);
                    cnt::cnt!(uart_config_errors: u32, warn);
                }
                LINE.lock(|l| l.set(Some(config)));
                let rate = line_rate();
                if Some(rate) != rate_for(config.baudrate) {
                    warn!(
                        "uart[1] runs at {} Bd, {} Bd answered",
                        rate,
                        rate_for(config.baudrate)
                    );
                    cnt::cnt!(uart_rate_mismatches: u32, warn);
                }
                defmt::info!("uart[1] at {} Bd (asked {})", rate, config.baudrate);
                APPLIED.signal(());
                continue;
            }
            Either::Second(read) => read,
        };
        match read {
            Ok(n) => {
                cnt::cnt!(uart_rx_reads: u32);
                match slot {
                    Some(s) => {
                        s.lost = core::mem::take(&mut lost);
                        s.len = n as u16;
                        s.tag = 0;
                        s.flags = 0;
                        RX.fill();
                        EVENT.signal(());
                    }
                    None => lost = lost.saturating_add(n as u32),
                }
                if n < CHUNK_MAX {
                    // A read gives what is in the ring at once: on a busy line the next one would find a byte or two,
                    // the task would spin and the host get tiny chunks (FW-42). So let the ring fill for a while; it
                    // holds 7 ms at 5.8 Mbaud, and a line going idle still ends the wait of the read after it.
                    Timer::after(RX_GATHER).await;
                }
            }
            Err(e) => {
                // bytes were lost in the ring (or the line broke): the next read starts the receiver again
                warn!("uart[1] rx: {:?}", e);
                cnt::cnt!(uart_rx_errors: u32, warn);
            }
        }
    }
}
