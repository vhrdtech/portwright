//! The plug UART, `uart[0]` on SBU (API-14, FW-7), for `src/ww/uart.rs`: USART3 on the B side of the TXS0102 level
//! shifter, TX on PB8 (SBU1 net) and RX on PB9 (SBU2 net), CR2.SWAP for a swapped cable; the monitor receives both
//! lines at once, USART1_RX on PB7 (line A, SBU1) and USART3_RX on PB9 (line B, SBU2). Pins and rules:
//! `portwright_board::sbu`.
//!
//! One task, [plug_uart_task], owns both USARTs and runs what the server asks for through [open], [monitor] and
//! [stop]: a port (`Line`, `HighZ` or `Test` mode) or the monitor, one at a time, each set up from scratch. Every
//! session starts with the shifter off (SBU_OE low) and reads the idle levels of both SBU nets on PA1 / PA0 with
//! pull-downs: a powered DUT holds its TX high. That resolves `Auto` (`plug.orientation`, [sbu::resolve]) and tells
//! whether the DUT has a supply of its own.
//!
//! **Back-feed guard** ([sbu::UartGuard]). The shifter turns on only once `Auto` is resolved and, with
//! `prevent_back_feed` (always for the monitor), while the DUT has power: plug VBUS on, or a line idling high while
//! plug VBUS has been off for [sbu::SUPPLY_DECAY_MS]. Until then the port is parked: SBU_OE low, so nothing on SBU is
//! driven, not even the shifter's 10K pull-ups; bytes sent meanwhile are lost on the floor (their credit comes back),
//! `send_break` and `set_pin_level` answer `NoPower`. The guard looks every [POLL]. While parked, PA0 / PA1 keep
//! their pull-downs and are read at each look: a port opened before the DUT has power waits for its TX to idle high
//! and runs in the orientation that line gives. While the shifter is on, PA0 / PA1 are floating inputs (the safe
//! rule of hw_b153a.md §8). Plug VBUS going off parks the port and looks again. A DUT that runs on its own supply and
//! loses it while the port drives is not seen until the next session.
//!
//! **Data.** As the header UART (`src/uart.rs`): the `tx` sink writes into [TX], the task sends from it by DMA and
//! counts what went out in [take_tx_done]; received bytes go from the DMA ring into the slots of [RX], one chunk
//! per read. A read ends on an idle line (one character time, `idle_chars` 1) or when half the ring filled, so
//! chunks are bursts of the line without the header's gather time. A slot's tag says where its bytes came from
//! ([TAG_RX], [TAG_LINE_A], [TAG_LINE_B]); a line error marks the next chunk of that line.
//!
//! Errata (ES0548 Rev 4): 2.4.1, "DMA disable failure and error flag omission upon simultaneous transfer error and
//! global flag clear" (all revisions; workaround: clear TEIFx, not only GIFx) concerns embassy's DMA driver; no
//! transfer error is expected here, the DMA reads and writes SRAM and the USART. 2.12.2, "Data corruption due to
//! noisy receive line" (all revisions; workaround: a noiseless line or a filter): a glitch in the second half of a
//! stop bit corrupts a byte; the SBU lines run through a cable, so such bytes are possible and show as data errors.

use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use embassy_futures::select::{Either, Either3, Either4, select, select3, select4};
use embassy_stm32::gpio::Pull;
use embassy_stm32::mode::Async;
use embassy_stm32::pac;
use embassy_stm32::pac::gpio::vals;
use embassy_stm32::peripherals;
use embassy_stm32::usart::{self, RingBufferedUartRx, Uart, UartRx, UartTx};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Timer};
use portable_atomic::AtomicU32;
use portwright_api::{Orientation, VbusState};
use portwright_board::pins::Holder;
use portwright_board::sbu::{self, UartPins};
use static_cell::StaticCell;
use ww_uart::{UART_CHUNK_MAX, UART_TX_MAX};

use crate::uart::{RX_FRAMING, RX_OVERRUN, RX_PARITY, RxSlot, RxSlots};
use crate::{Irqs, pins, power};

/// Bytes the `tx` sink accepts ahead, its credit: the pipe [TX] holds all of them.
pub const TX_BUF: usize = 1024;
/// Received chunks held for the server task.
const RX_SLOTS: usize = 8;
/// Received bytes held for the server task, at most.
pub const RX_BUF: usize = RX_SLOTS * UART_CHUNK_MAX;
/// Each receiver's DMA ring: 2 KiB, 18 ms at 1 Mbaud; a read ends at every half of it.
const RX_RING: usize = 2048;
/// How often the back-feed guard looks at plug VBUS while the shifter is on.
const POLL_MS: u32 = 5;
/// How often it looks at plug VBUS and the idle levels while parked: a DUT talks within a few ms of power-up.
const PARKED_POLL_MS: u32 = 1;
/// How long the pull-downs get before the idle levels are read: a 40 kΩ pull-down on a cable's few hundred pF.
const SETTLE: Duration = Duration::from_millis(1);

/// [RxSlot::tag] of bytes of the port's `rx`.
pub const TAG_RX: u8 = 0;
/// [RxSlot::tag] of the monitor's line A (SBU1).
pub const TAG_LINE_A: u8 = 1;
/// [RxSlot::tag] of the monitor's line B (SBU2).
pub const TAG_LINE_B: u8 = 2;

/// What `uart[0]` does with its pins (`ww_uart::Mode`).
#[derive(Copy, Clone, PartialEq, Eq, defmt::Format)]
pub enum PortMode {
    /// USART3 on the line.
    Line,
    /// Every pin Hi-Z, the shifter off, the pins still held.
    HighZ,
    /// TX and RX are GPIOs the host sets ([set_pin]).
    Test,
}

/// A port session, what `configure` asked for.
#[derive(Clone)]
pub struct Port {
    pub line: usart::Config,
    pub orientation: Orientation,
    pub mode: PortMode,
    pub prevent_back_feed: bool,
}

enum Command {
    Port(Port),
    Monitor(usart::Config),
    Stop,
}

/// What runs, as the server asked: one of the `RUN_` codes.
static RUNNING: AtomicU8 = AtomicU8::new(RUN_NONE);
const RUN_NONE: u8 = 0;
const RUN_LINE: u8 = 1;
const RUN_HIGH_Z: u8 = 2;
const RUN_TEST: u8 = 3;
const RUN_MONITOR: u8 = 4;

static COMMAND: Signal<CriticalSectionRawMutex, Command> = Signal::new();
/// The task stopped and gave the pins back, for [stop].
static STOPPED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// The guard keeps the shifter off: the DUT has no power.
static PARKED: AtomicBool = AtomicBool::new(false);
/// A break of so many ms for the port's TX, after the bytes queued before it.
static BREAK: Signal<CriticalSectionRawMutex, u32> = Signal::new();
/// The test mode's pins: CR2.SWAP was set, TX on PB9.
static TEST_SWAP: AtomicBool = AtomicBool::new(false);

static TX: Pipe<CriticalSectionRawMutex, TX_BUF> = Pipe::new();
/// Bytes of [TX] sent (or lost while parked or stopped) since the server task looked.
static TX_DONE: AtomicU32 = AtomicU32::new(0);
/// Bytes taken out of [TX] and not sent yet.
static IN_FLIGHT: AtomicU32 = AtomicU32::new(0);
static RX: RxSlots<RX_SLOTS> = RxSlots::new();
static RING_USART3: StaticCell<[u8; RX_RING]> = StaticCell::new();
static RING_USART1: StaticCell<[u8; RX_RING]> = StaticCell::new();

/// GPIOB pins of the plug UART.
const PB_SBU1_USART3: usize = sbu::SBU1_VT_USART3.pin as usize;
const PB_SBU2_USART3: usize = sbu::SBU2_VT_USART3.pin as usize;
const PB_SBU1_USART1: usize = sbu::SBU1_VT_USART1.pin as usize;
const PB_OE: usize = sbu::SBU_OE.pin as usize;
/// GPIOA pins of the SBU nets.
const PA_SBU1: usize = sbu::SBU1.pin as usize;
const PA_SBU2: usize = sbu::SBU2.pin as usize;

/// Why a request to the port is refused.
#[derive(Copy, Clone, PartialEq, Eq, defmt::Format)]
pub enum PortError {
    /// Not the mode for it (no port, or another mode).
    WrongState,
    /// The DUT has no power and `prevent_back_feed` is on.
    NoPower,
    /// A pin this port doesn't have (RTS, CTS).
    Unsupported,
}

pub fn spawn(spawner: embassy_executor::Spawner, r: crate::PlugUartResources) {
    spawner.spawn(defmt::unwrap!(plug_uart_task(r)));
}

/// Starts a port session with `port`, after the one running (port or monitor) stopped. The caller holds the SBU pins
/// for [Holder::SbuUart].
pub fn open(port: Port) {
    let run = match port.mode {
        PortMode::Line => RUN_LINE,
        PortMode::HighZ => RUN_HIGH_Z,
        PortMode::Test => RUN_TEST,
    };
    RUNNING.store(run, Ordering::Relaxed);
    COMMAND.signal(Command::Port(port));
}

/// Starts the monitor with `line`, after the one running stopped. The caller holds the SBU pins.
pub fn monitor(line: usart::Config) {
    RUNNING.store(RUN_MONITOR, Ordering::Relaxed);
    COMMAND.signal(Command::Monitor(line));
}

/// Stops what runs and waits until every pin is Hi-Z and given back; at once when nothing runs.
pub async fn stop() {
    if RUNNING.load(Ordering::Relaxed) == RUN_NONE {
        return;
    }
    request_stop();
    STOPPED.wait().await;
}

/// Stops what runs without waiting for it: the task gives the pins back once they are Hi-Z.
pub fn request_stop() {
    STOPPED.reset();
    COMMAND.signal(Command::Stop);
}

/// The monitor runs (or was asked for).
pub fn monitoring() -> bool {
    RUNNING.load(Ordering::Relaxed) == RUN_MONITOR
}

/// A port session in line mode runs: its TX takes bytes.
pub fn line_open() -> bool {
    RUNNING.load(Ordering::Relaxed) == RUN_LINE
}

/// A port session runs, in any mode.
pub fn port_open() -> bool {
    matches!(
        RUNNING.load(Ordering::Relaxed),
        RUN_LINE | RUN_HIGH_Z | RUN_TEST
    )
}

/// Queues `data` for sending, returns how many bytes fit. Without a port in line mode the bytes are dropped and
/// counted as done at once, so the host gets its credit back.
pub fn tx_write(data: &[u8]) -> usize {
    if !line_open() {
        cnt::cnt!(sbu_uart_tx_dropped: u32);
        done(data.len() as u32);
        return data.len();
    }
    let mut rest = data;
    let mut written = 0;
    while !rest.is_empty() {
        let Ok(n) = TX.try_write(rest) else { break };
        written += n;
        rest = &rest[n..];
    }
    written
}

/// Counts a failure of the plug UART itself: SBU taken in between, a setting the USART refused, a TX DMA error.
fn error() {
    cnt::cnt!(sbu_uart_errors: u32, warn);
}

fn done(n: u32) {
    TX_DONE.fetch_add(n, Ordering::Relaxed);
    crate::uart::wake();
}

/// Bytes sent on the line since the last call, to be given back to the host as credit.
pub fn take_tx_done() -> u32 {
    TX_DONE.swap(0, Ordering::Relaxed)
}

/// Bytes queued and not sent yet.
pub fn tx_pending() -> u32 {
    TX.len() as u32 + IN_FLIGHT.load(Ordering::Relaxed)
}

/// The oldest received chunk, `None` when there is none; [rx_release] frees it once sent.
pub fn rx_chunk() -> Option<&'static RxSlot> {
    RX.oldest()
}

/// Frees the chunk [rx_chunk] gave.
pub fn rx_release() {
    RX.release();
}

/// Holds TX low for `ms` after the queued bytes: only in line mode, and not while parked.
pub fn send_break(ms: u32) -> Result<(), PortError> {
    if !line_open() {
        return Err(PortError::WrongState);
    }
    if PARKED.load(Ordering::Relaxed) {
        return Err(PortError::NoPower);
    }
    BREAK.signal(ms);
    Ok(())
}

/// Sets a pin of the test mode: TX or RX driven `high` or low.
pub fn set_pin(pin: ww_uart::Pin, high: bool) -> Result<(), PortError> {
    if RUNNING.load(Ordering::Relaxed) != RUN_TEST {
        return Err(PortError::WrongState);
    }
    if PARKED.load(Ordering::Relaxed) {
        return Err(PortError::NoPower);
    }
    let swap = TEST_SWAP.load(Ordering::Relaxed);
    let pb = match (pin, swap) {
        (ww_uart::Pin::Tx, false) | (ww_uart::Pin::Rx, true) => PB_SBU1_USART3,
        (ww_uart::Pin::Rx, false) | (ww_uart::Pin::Tx, true) => PB_SBU2_USART3,
        _ => return Err(PortError::Unsupported),
    };
    critical_section::with(|_| {
        pac::GPIOB.bsrr().write(|w| {
            if high {
                w.set_bs(pb, true)
            } else {
                w.set_br(pb, true)
            }
        });
        pac::GPIOB
            .moder()
            .modify(|w| w.set_moder(pb, vals::Moder::Output));
    });
    Ok(())
}

#[embassy_executor::task]
async fn plug_uart_task(mut r: crate::PlugUartResources) {
    let ring3 = RING_USART3.init([0; RX_RING]);
    let ring1 = RING_USART1.init([0; RX_RING]);
    let mut next = COMMAND.wait().await;
    loop {
        let held = !matches!(next, Command::Stop) && claim();
        next = match next {
            Command::Stop => {
                finish();
                COMMAND.wait().await
            }
            _ if !held => COMMAND.wait().await,
            Command::Port(p) => port(&mut r, ring3, p).await,
            Command::Monitor(line) => run_monitor(&mut r, ring3, ring1, line).await,
        };
        // the USARTs are dropped: their pins go Hi-Z again, and what was not sent is lost
        hi_z();
        let left = TX.len() as u32;
        TX.clear();
        if left > 0 {
            done(left);
        }
    }
}

/// Takes the SBU pins for the session about to start, `false` when another function took them in between.
fn claim() -> bool {
    match pins::claim(Holder::SbuUart) {
        Ok(()) => true,
        Err(by) => {
            error();
            defmt::warn!("uart[0]: SBU held by {}", by);
            RUNNING.store(RUN_NONE, Ordering::Relaxed);
            false
        }
    }
}

/// After the last session: the pins Hi-Z (done), given back, `sbu.function` changed.
fn finish() {
    RUNNING.store(RUN_NONE, Ordering::Relaxed);
    PARKED.store(false, Ordering::Relaxed);
    pins::release(Holder::SbuUart);
    STOPPED.signal(());
}

/// The shifter off first (its pull-ups go with it), then every pin of the plug UART analog.
fn hi_z() {
    critical_section::with(|_| {
        pac::GPIOB.bsrr().write(|w| w.set_br(PB_OE, true));
        pac::GPIOB.moder().modify(|w| {
            for pb in [PB_SBU1_USART3, PB_SBU2_USART3, PB_SBU1_USART1] {
                w.set_moder(pb, vals::Moder::Analog);
            }
        });
        pac::GPIOB.pupdr().modify(|w| {
            for pb in [PB_SBU1_USART3, PB_SBU2_USART3, PB_SBU1_USART1] {
                w.set_pupdr(pb, vals::Pupdr::Floating);
            }
        });
        direct(vals::Moder::Analog, vals::Pupdr::Floating);
    });
    PARKED.store(false, Ordering::Relaxed);
}

/// PA1 / PA0, the A side of the shifter, in `mode` with `pull`. Inside a critical section.
fn direct(mode: vals::Moder, pull: vals::Pupdr) {
    pac::GPIOA.pupdr().modify(|w| {
        w.set_pupdr(PA_SBU1, pull);
        w.set_pupdr(PA_SBU2, pull);
    });
    pac::GPIOA.moder().modify(|w| {
        w.set_moder(PA_SBU1, mode);
        w.set_moder(PA_SBU2, mode);
    });
}

/// The shifter on (PA1 / PA0 floating first) or off (then the pull-downs that read the idle levels).
fn shifter(on: bool) {
    critical_section::with(|_| {
        if on {
            direct(vals::Moder::Input, vals::Pupdr::Floating);
            pac::GPIOB.bsrr().write(|w| w.set_bs(PB_OE, true));
        } else {
            pac::GPIOB.bsrr().write(|w| w.set_br(PB_OE, true));
            direct(vals::Moder::Input, vals::Pupdr::PullDown);
        }
    });
}

/// The idle levels of the SBU1 and SBU2 nets with the shifter off: PA1 / PA0 with pull-downs. They keep them.
async fn idle_levels() -> (bool, bool) {
    shifter(false);
    Timer::after(SETTLE).await;
    read_direct()
}

fn read_direct() -> (bool, bool) {
    let idr = pac::GPIOA.idr().read();
    (
        idr.idr(PA_SBU1) == vals::Idr::High,
        idr.idr(PA_SBU2) == vals::Idr::High,
    )
}

fn plug_vbus() -> bool {
    power::state(power::Which::Plug) == VbusState::On
}

/// Why the guard ended: `Auto` found the other orientation, this one, once the DUT got power.
struct Reorient(Orientation);

/// Keeps the shifter on while `uart[0]` may drive ([sbu::UartGuard]), off (parked) otherwise. `setting` and
/// `in_use` are the orientation asked for and the one the session runs with, `resolved` what `Auto` resolved to
/// before (`None`: not yet): with `Auto`, a DUT that comes up on the other line ends the guard, and the session
/// starts again. Never ends without that.
async fn guard(
    prevent_back_feed: bool,
    setting: Orientation,
    resolved: Option<Orientation>,
    in_use: Orientation,
) -> Reorient {
    let mut g = sbu::UartGuard::new(setting, prevent_back_feed, resolved);
    let mut on = false;
    let mut elapsed_ms = 0;
    loop {
        let levels = (!on).then(read_direct);
        let drive = g.poll(elapsed_ms, plug_vbus(), levels);
        if let Some(o) = drive
            && o != in_use
        {
            defmt::info!(
                "uart[0]: DUT up, swapped now: {}",
                o == Orientation::Swapped
            );
            return Reorient(o);
        }
        let drive = drive.is_some();
        if drive != on {
            shifter(drive);
            on = drive;
            PARKED.store(!drive, Ordering::Relaxed);
            defmt::info!(
                "uart[0]: shifter {}",
                if drive { "on" } else { "off, parked" }
            );
        }
        elapsed_ms = if on { POLL_MS } else { PARKED_POLL_MS };
        Timer::after(Duration::from_millis(u64::from(elapsed_ms))).await;
    }
}

/// Runs a port session until the next command, which it returns.
async fn port(r: &mut crate::PlugUartResources, ring: &mut [u8; RX_RING], p: Port) -> Command {
    // what a guard found `Auto` to be, for the session that starts again with it at once
    let mut found = None;
    loop {
        let levels = if found.is_some() {
            shifter(false);
            read_direct()
        } else {
            idle_levels().await
        };
        let resolved = found.or_else(|| sbu::resolve(p.orientation, levels.0, levels.1));
        if resolved.is_none() {
            cnt::cnt!(sbu_uart_orientation_unknown: u32);
        }
        // until `Auto` is resolved, the session runs as `Normal` behind the parked shifter
        let o = resolved.unwrap_or(Orientation::Normal);
        let pins = sbu::uart_pins(o);
        defmt::info!(
            "uart[0]: {} at {} Bd, swapped {}, SBU1 {} SBU2 {}",
            p.mode,
            p.line.baudrate,
            o == Orientation::Swapped,
            levels.0,
            levels.1
        );
        PARKED.store(true, Ordering::Relaxed);
        let reorient = match p.mode {
            PortMode::HighZ => {
                hi_z();
                return COMMAND.wait().await;
            }
            PortMode::Test => {
                test_pins(pins);
                match select(
                    COMMAND.wait(),
                    guard(p.prevent_back_feed, p.orientation, resolved, o),
                )
                .await
                {
                    Either::First(c) => return c,
                    Either::Second(r) => r,
                }
            }
            PortMode::Line => match line(r, ring, &p, resolved, o, pins).await {
                Ok(c) => return c,
                Err(r) => r,
            },
        };
        let Reorient(now) = reorient;
        found = Some(now);
        hi_z();
    }
}

/// The test mode's pins: both outputs high (a line's idle level), through the shifter once the guard lets it on.
fn test_pins(pins: UartPins) {
    TEST_SWAP.store(pins.swap, Ordering::Relaxed);
    critical_section::with(|_| {
        pac::GPIOB.bsrr().write(|w| {
            w.set_bs(PB_SBU1_USART3, true);
            w.set_bs(PB_SBU2_USART3, true);
        });
        pac::GPIOB.moder().modify(|w| {
            w.set_moder(PB_SBU1_USART3, vals::Moder::Output);
            w.set_moder(PB_SBU2_USART3, vals::Moder::Output);
        });
    });
}

/// USART3 on the line until the next command (`Ok`) or a new orientation (`Err`); `resolved` as for [guard].
async fn line(
    r: &mut crate::PlugUartResources,
    ring: &mut [u8; RX_RING],
    p: &Port,
    resolved: Option<Orientation>,
    o: Orientation,
    pins: UartPins,
) -> Result<Command, Reorient> {
    let mut config = p.line;
    config.swap_rx_tx = pins.swap;
    // the shifter's B side floats while it is off: no noise for the receiver then
    config.rx_pull = Pull::Up;
    // SAFETY: PB8 is SBU1_VT, the SWD host's SPI2_SCK pin as well (`SwdResources`). The claim table hands the SBU
    // pins to one function at a time: [Holder::SbuUart] holds PB8 for this session, so the SWD host leaves it
    // alone until the session ends and the pin is analog again.
    let pb8 = unsafe { peripherals::PB8::steal() };
    let uart = match Uart::new(
        r.usart3.reborrow(),
        pb8,
        r.pb9.reborrow(),
        r.tx_dma.reborrow(),
        r.rx_dma.reborrow(),
        Irqs,
        config,
    ) {
        Ok(u) => u,
        Err(e) => {
            // the handler checked the setting (`ww/uart.rs`)
            defmt::warn!("uart[0] config: {:?}", e);
            error();
            return Ok(COMMAND.wait().await);
        }
    };
    let (mut tx, rx) = uart.split();
    let mut rx = rx.into_ring_buffered(&mut ring[..]);
    let tx_pin = if pins.swap {
        PB_SBU2_USART3
    } else {
        PB_SBU1_USART3
    };
    match select4(
        COMMAND.wait(),
        guard(p.prevent_back_feed, p.orientation, resolved, o),
        send(&mut tx, tx_pin),
        receive(&mut rx, TAG_RX),
    )
    .await
    {
        Either4::First(c) => Ok(c),
        Either4::Second(r) => Err(r),
        Either4::Third(never) | Either4::Fourth(never) => match never {},
    }
}

/// Sends what the `tx` sink queued, and the breaks asked for after it.
async fn send(tx: &mut UartTx<'_, Async>, tx_pin: usize) -> core::convert::Infallible {
    let mut buf = [0u8; UART_TX_MAX];
    loop {
        match select(BREAK.wait(), TX.read(&mut buf)).await {
            Either::First(ms) => {
                // the bytes queued before the break go first
                while let Ok(n) = TX.try_read(&mut buf) {
                    write(tx, &buf[..n]).await;
                }
                if tx.flush().await.is_err() {
                    error();
                }
                hold_low(tx_pin, ms).await;
            }
            Either::Second(n) => write(tx, &buf[..n]).await,
        }
    }
}

async fn write(tx: &mut UartTx<'_, Async>, bytes: &[u8]) {
    let n = bytes.len() as u32;
    IN_FLIGHT.store(n, Ordering::Relaxed);
    if tx.write(bytes).await.is_err() {
        error();
    }
    IN_FLIGHT.store(0, Ordering::Relaxed);
    done(n);
}

/// A break: the TX pin a GPIO driven low for `ms`, then back to the USART.
async fn hold_low(pb: usize, ms: u32) {
    critical_section::with(|_| {
        pac::GPIOB.bsrr().write(|w| w.set_br(pb, true));
        pac::GPIOB
            .moder()
            .modify(|w| w.set_moder(pb, vals::Moder::Output));
    });
    Timer::after_millis(u64::from(ms)).await;
    critical_section::with(|_| {
        pac::GPIOB
            .moder()
            .modify(|w| w.set_moder(pb, vals::Moder::Alternate));
    });
}

/// Moves received bytes into [RX], tagged `tag`.
async fn receive(rx: &mut RingBufferedUartRx<'_>, tag: u8) -> core::convert::Infallible {
    let mut buf = [0u8; UART_CHUNK_MAX];
    // line errors since the last chunk, for the next one
    let mut flags = 0u8;
    // bytes lost since the last slot filled
    let mut lost = 0u32;
    loop {
        match rx.read(&mut buf).await {
            Ok(n) => match RX.free() {
                Some(slot) => {
                    slot.set(&buf[..n], tag, core::mem::take(&mut flags));
                    slot.lost = core::mem::take(&mut lost);
                    RX.fill();
                    crate::uart::wake();
                }
                None => {
                    cnt::cnt!(sbu_uart_rx_lost: u32);
                    lost = lost.saturating_add(n as u32);
                }
            },
            Err(e) => {
                cnt::cnt!(sbu_uart_rx_errors: u32);
                flags |= match e {
                    usart::Error::Parity => RX_PARITY,
                    usart::Error::Framing | usart::Error::Noise => RX_FRAMING,
                    _ => RX_OVERRUN,
                };
            }
        }
    }
}

/// Runs the monitor until the next command: USART1_RX on PB7 (line A, SBU1) and USART3_RX on PB9 (line B, SBU2),
/// through the shifter while the watched devices have power.
async fn run_monitor(
    r: &mut crate::PlugUartResources,
    ring3: &mut [u8; RX_RING],
    ring1: &mut [u8; RX_RING],
    line: usart::Config,
) -> Command {
    let levels = idle_levels().await;
    defmt::info!(
        "uart[0] monitor at {} Bd, SBU1 {} SBU2 {}",
        line.baudrate,
        levels.0,
        levels.1
    );
    PARKED.store(true, Ordering::Relaxed);
    let mut config = line;
    config.rx_pull = Pull::Up;
    let a = UartRx::new(
        r.usart1.reborrow(),
        r.pb7.reborrow(),
        r.monitor_dma.reborrow(),
        Irqs,
        config,
    );
    let b = UartRx::new(
        r.usart3.reborrow(),
        r.pb9.reborrow(),
        r.rx_dma.reborrow(),
        Irqs,
        config,
    );
    let (Ok(a), Ok(b)) = (a, b) else {
        error();
        return COMMAND.wait().await;
    };
    let mut a = a.into_ring_buffered(&mut ring1[..]);
    let mut b = b.into_ring_buffered(&mut ring3[..]);
    // both orientations alike: nothing to resolve, the guard only keeps an unpowered link undriven
    let lines = async {
        match select(receive(&mut a, TAG_LINE_A), receive(&mut b, TAG_LINE_B)).await {
            Either::First(never) | Either::Second(never) => match never {},
        }
    };
    match select3(
        COMMAND.wait(),
        guard(true, Orientation::Normal, None, Orientation::Normal),
        lines,
    )
    .await
    {
        Either3::First(c) => c,
        Either3::Second(Reorient(_)) => COMMAND.wait().await,
        Either3::Third(never) => never,
    }
}
