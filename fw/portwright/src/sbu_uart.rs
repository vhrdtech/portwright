//! The plug UART, `uart[0]` on SBU (API-14, FW-7), for `src/ww/uart.rs`: USART3 sends on PB8 (SBU1 net), or on PB9
//! (SBU2 net) with CR2.SWAP for a swapped cable. Each net has one receiver in every session: USART3_RX on PB9 for
//! SBU2 and USART1_RX on PB7 for SBU1, so a swapped port receives on USART1 and the monitor tags them line B and
//! line A.
//!
//! The level shifters between these pins and the plug, and the pins that read the idle levels, are the board's
//! [SbuPath]. B153B's is not built yet (FW-97): [run_sessions] has no caller and `uart[0]` answers `Unsupported`
//! before it gets here. The B153A one is at the tag `rev-a-final`.
//!
//! One task, [run_sessions], owns both USARTs and runs what the server asks for through [open], [monitor] and
//! [stop]: a port (`Line`, `HighZ` or `Test` mode) or the monitor, one at a time, each set up from scratch. Every
//! session starts with the shifter off and reads the idle levels of both SBU nets with pull-downs: a powered DUT
//! holds its TX high. That resolves `Auto` (`plug.orientation`, [sbu::resolve]) and tells
//! whether the DUT has a supply of its own.
//!
//! **Back-feed guard** ([sbu::UartGuard]). The shifter turns on only with `prevent_back_feed` off or, with it (always
//! for the monitor), while the DUT has power: plug VBUS on, or a line idling high while plug VBUS has been off for
//! [sbu::SUPPLY_DECAY_MS]. Until then the port is parked: the shifter off, so nothing on SBU is driven; bytes sent
//! meanwhile are lost on the floor (their credit comes back), `send_break` and
//! `set_pin_level` answer `NoPower`. The guard looks every [POLL_MS], every [PARKED_POLL_MS] while parked: then
//! the pull-downs stay on and the idle levels are read at each look. Plug VBUS going off parks the port and looks again. A DUT that runs on its own
//! supply and loses it while the port drives is not seen until the next session.
//!
//! **`Auto` before a line idles high** (FW-87). A DUT sends its first line right after its TX goes high, faster than a
//! look at the idle levels can follow, so a line port does not wait for it: once the guard lets the shifter on, the
//! port listens ([sbu::Drive::Listen]). The shifter is on, the TX pin an input, and both receivers forward what they
//! get; the first chunk without a line error names the DUT's TX line, and the port goes on with that receiver, the
//! TX pin turned on (`Normal`) or USART3 started again to send on PB9 (`Swapped`). A DUT that stays silent is
//! resolved by a short look at the idle levels every [sbu::LISTEN_LOOK_MS], or at once when the host sends; bytes
//! sent while listening are lost as while parked.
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

#![expect(
    dead_code,
    reason = "the sessions run once FW-97 implements SbuPath for B153B"
)]

use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use embassy_futures::select::{Either, Either3, Either4, select, select3, select4};
use embassy_stm32::gpio::Pull;
use embassy_stm32::mode::Async;
use embassy_stm32::pac;
use embassy_stm32::pac::gpio::vals;
use embassy_stm32::usart::{self, RingBufferedUartRx, Uart, UartRx, UartTx};
use embassy_stm32::{Peri, peripherals};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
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
/// USART3_TX / USART3_RX on PB8 / PB9: AF4 (stm32-data, STM32G0B1CE).
const AF_USART3: u8 = 4;
/// The same for a look while `Auto` listens, kept short: the receivers are blind meanwhile. A few times the
/// pull-down's time constant (40 kΩ on 300 pF: 12 µs).
const LOOK_SETTLE: Duration = Duration::from_micros(100);
/// How long both receivers must have been quiet for a look while `Auto` listens: longer than the gaps inside a
/// line of text, so a look does not cut a line the DUT sends with errors on both receivers.
const LOOK_QUIET: Duration = Duration::from_millis(50);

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
/// The guard keeps the TX from driving: the DUT has no power, or `Auto` listens.
static PARKED: AtomicBool = AtomicBool::new(false);
/// The host sent while `Auto` listened: the guard looks at the idle levels at its next poll.
static LOOK_ASKED: AtomicBool = AtomicBool::new(false);
/// When a receiver last got something while `Auto` listened, in ms since boot (wrapping): [rx_quiet].
static LAST_RX_MS: AtomicU32 = AtomicU32::new(0);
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

/// The board's level shifters between the USARTs' pins and the plug's SBU lines.
pub trait SbuPath {
    /// The shifter off first, then every pin of the path analog. Called inside a critical section.
    fn hi_z(&mut self);
    /// The shifter on (the pins that read the idle levels floating first) or off (then pull-downs on them).
    fn shifter(&mut self, on: bool);
    /// The levels of the SBU1 and SBU2 nets now: the idle levels, with the shifter off and the pull-downs settled.
    fn levels(&mut self) -> (bool, bool);
}

/// The controllers and pins of the plug UART.
pub struct PlugUartResources {
    pub usart3: Peri<'static, peripherals::USART3>,
    /// The monitor's line A: USART1_RX on PB7.
    pub usart1: Peri<'static, peripherals::USART1>,
    /// The SBU1 net: USART1_RX (AF0).
    pub pb7: Peri<'static, peripherals::PB7>,
    /// The SBU2 net: USART3_RX (AF4), its TX with CR2.SWAP.
    pub pb9: Peri<'static, peripherals::PB9>,
    /// Must match the DMA interrupt bound in Irqs
    pub tx_dma: Peri<'static, peripherals::DMA1_CH6>,
    pub rx_dma: Peri<'static, peripherals::DMA1_CH7>,
    pub monitor_dma: Peri<'static, peripherals::DMA2_CH1>,
}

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

/// Runs the sessions the server asks for, one at a time, for the life of the firmware.
pub async fn run_sessions<P: SbuPath>(mut path: P, mut r: PlugUartResources) -> ! {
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
            Command::Port(p) => port(&mut path, &mut r, ring3, ring1, p).await,
            Command::Monitor(line) => run_monitor(&mut path, &mut r, ring3, ring1, line).await,
        };
        // the USARTs are dropped: their pins go Hi-Z again, and what was not sent is lost
        hi_z(&mut path);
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
        Err(d) => {
            error();
            defmt::warn!("uart[0]: SBU refused, {}", d);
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

/// The path off, then every pin of the plug UART analog.
fn hi_z(path: &mut impl SbuPath) {
    critical_section::with(|_| {
        path.hi_z();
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
    });
    PARKED.store(false, Ordering::Relaxed);
}

/// The idle levels of the SBU1 and SBU2 nets, with the shifter off. The pull-downs stay on.
async fn idle_levels(path: &mut impl SbuPath) -> (bool, bool) {
    path.shifter(false);
    Timer::after(SETTLE).await;
    path.levels()
}

fn plug_vbus() -> bool {
    power::state(power::Which::Plug) == VbusState::On
}

/// What the level shifter does, as the guard set it ([sbu::Drive]).
#[derive(Copy, Clone, PartialEq, Eq, defmt::Format)]
enum Shifter {
    /// Off, the idle levels read with pull-downs: parked.
    Off,
    /// On with the TX pin an input: `Auto` listens on both lines, nothing of the dongle's drives SBU but the
    /// shifter's pull-ups. Sends and breaks are refused as while parked.
    Listen,
    /// On, the TX pin on its USART.
    On,
}

/// Puts the shifter in `to`, with the session's TX pin (GPIOB `tx`, `None` for the test mode and the monitor) an
/// input while listening and on its USART while on.
fn set_shifter(path: &mut impl SbuPath, now: &mut Shifter, to: Shifter, tx: Option<usize>) {
    if *now == to {
        return;
    }
    let on = to != Shifter::Off;
    if let Some(pb) = tx {
        // the pin first when it stops driving, last when it starts
        if to != Shifter::On {
            tx_pin(pb, false);
        }
        path.shifter(on);
        if to == Shifter::On {
            tx_pin(pb, true);
        }
    } else {
        path.shifter(on);
    }
    PARKED.store(to != Shifter::On, Ordering::Relaxed);
    defmt::info!("uart[0]: shifter {}", to);
    *now = to;
}

/// The USART3 TX pin `pb` on its USART (`drive`) or an input, so that nothing is driven before the orientation is
/// known.
fn tx_pin(pb: usize, drive: bool) {
    let mode = if drive {
        vals::Moder::Alternate
    } else {
        vals::Moder::Input
    };
    critical_section::with(|_| pac::GPIOB.moder().modify(|w| w.set_moder(pb, mode)));
}

/// A look at the idle levels while `Auto` listens: the shifter off for [LOOK_SETTLE] (a byte that starts then is
/// lost), then on again.
async fn look(path: &mut impl SbuPath) -> (bool, bool) {
    path.shifter(false);
    Timer::after(LOOK_SETTLE).await;
    let levels = path.levels();
    path.shifter(true);
    levels
}

/// No receiver got a byte or an error for [LOOK_QUIET]: a look now does not cut into what the DUT sends.
fn rx_quiet() -> bool {
    let now = Instant::now().as_millis() as u32;
    now.wrapping_sub(LAST_RX_MS.load(Ordering::Relaxed)) >= LOOK_QUIET.as_millis() as u32
}

/// Why the guard ended: the session starts again in another orientation, or listening.
#[derive(Copy, Clone)]
enum Reorient {
    /// `Auto` resolved to this orientation, not the session's.
    To(Orientation),
    /// `Auto` lost its orientation while parked (the DUT was off) and may drive again: a line session listens
    /// rather than wait for the TX line to idle high and lose the DUT's first line.
    Listen,
}

/// Keeps the shifter as the guard `g` says ([sbu::UartGuard]), from `state`, until `Auto` resolves to an
/// orientation other than `in_use`, the one the session runs with (`None`: it listens, any resolution ends it).
/// A session that runs with an orientation ends to listen when `relisten`, else parks until a line idles high.
/// `tx` as for [set_shifter].
async fn guard(
    path: &mut impl SbuPath,
    g: &mut sbu::UartGuard,
    state: &mut Shifter,
    in_use: Option<Orientation>,
    relisten: bool,
    tx: Option<usize>,
) -> Reorient {
    let mut elapsed_ms = 0;
    loop {
        let levels = match *state {
            Shifter::Off => Some(path.levels()),
            Shifter::Listen if g.look_due(LOOK_ASKED.load(Ordering::Relaxed)) && rx_quiet() => {
                LOOK_ASKED.store(false, Ordering::Relaxed);
                Some(look(path).await)
            }
            _ => None,
        };
        let to = match g.poll(elapsed_ms, plug_vbus(), levels) {
            sbu::Drive::Park => Shifter::Off,
            sbu::Drive::Listen if in_use.is_none() => Shifter::Listen,
            sbu::Drive::Listen if relisten => {
                set_shifter(path, state, Shifter::Off, tx);
                return Reorient::Listen;
            }
            sbu::Drive::Listen => Shifter::Off,
            sbu::Drive::Line(o) if Some(o) != in_use => {
                defmt::info!(
                    "uart[0]: DUT up, swapped now: {}",
                    o == Orientation::Swapped
                );
                return Reorient::To(o);
            }
            sbu::Drive::Line(_) => Shifter::On,
        };
        set_shifter(path, state, to, tx);
        elapsed_ms = if *state == Shifter::Off {
            PARKED_POLL_MS
        } else {
            POLL_MS
        };
        Timer::after(Duration::from_millis(u64::from(elapsed_ms))).await;
    }
}

/// Runs a port session until the next command, which it returns.
async fn port(
    path: &mut impl SbuPath,
    r: &mut PlugUartResources,
    ring3: &mut [u8; RX_RING],
    ring1: &mut [u8; RX_RING],
    p: Port,
) -> Command {
    // why the last session ended, for the next one that starts at once without a settled look
    let mut found = None;
    loop {
        let levels = if found.is_some() {
            path.shifter(false);
            path.levels()
        } else {
            idle_levels(path).await
        };
        let resolved = match found {
            Some(Reorient::To(o)) => Some(o),
            Some(Reorient::Listen) => None,
            None => sbu::resolve(p.orientation, levels.0, levels.1),
        };
        if resolved.is_none() {
            cnt::cnt!(sbu_uart_orientation_unknown: u32);
        }
        defmt::info!(
            "uart[0]: {} at {} Bd, swapped {}, SBU1 {} SBU2 {}",
            p.mode,
            p.line.baudrate,
            resolved.map(|o| o == Orientation::Swapped),
            levels.0,
            levels.1
        );
        PARKED.store(true, Ordering::Relaxed);
        let reorient = match p.mode {
            PortMode::HighZ => {
                hi_z(path);
                return COMMAND.wait().await;
            }
            PortMode::Test => {
                // until `Auto` is resolved, the pins are `Normal`'s behind the parked shifter
                let o = resolved.unwrap_or(Orientation::Normal);
                test_pins(sbu::uart_pins(o));
                let mut g = sbu::UartGuard::new(p.orientation, p.prevent_back_feed, resolved);
                let mut state = Shifter::Off;
                match select(
                    COMMAND.wait(),
                    guard(path, &mut g, &mut state, Some(o), false, None),
                )
                .await
                {
                    Either::First(c) => return c,
                    Either::Second(r) => r,
                }
            }
            PortMode::Line => match line(path, r, ring3, ring1, &p, resolved).await {
                Ok(c) => return c,
                Err(r) => r,
            },
        };
        found = Some(reorient);
        hi_z(path);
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

/// USART3 with TX on PB8 and RX on PB9, or swapped (`swap`): TX on PB9, its RX (PB8) left off, as USART1 receives
/// that net. `None` when the USART refused the setting.
fn usart3<'a>(
    usart3: Peri<'a, peripherals::USART3>,
    pb9: Peri<'a, peripherals::PB9>,
    dma: (
        Peri<'a, peripherals::DMA1_CH6>,
        Peri<'a, peripherals::DMA1_CH7>,
    ),
    config: usart::Config,
    swap: bool,
) -> Option<Uart<'a, Async>> {
    let mut config = config;
    config.swap_rx_tx = swap;
    // SAFETY: the SWD host's SPI2 may use PB8 as well. The claim table hands the SBU pins to one function at a time:
    // [Holder::SbuUart] holds PB8 for this session, so the SWD host leaves it alone until the session ends and the
    // pin is analog again.
    let pb8 = unsafe { peripherals::PB8::steal() };
    match Uart::new(usart3, pb8, pb9, dma.0, dma.1, Irqs, config) {
        Ok(u) => {
            if swap {
                pac::USART3.cr1().modify(|w| w.set_re(false));
            }
            Some(u)
        }
        Err(e) => {
            // the handler checked the setting (`ww/uart.rs`)
            defmt::warn!("uart[0] config: {:?}", e);
            error();
            None
        }
    }
}

/// USART1_RX on PB7, the SBU1 net's receiver. `None` when the USART refused the setting.
fn usart1_rx<'a>(
    usart1: Peri<'a, peripherals::USART1>,
    pb7: Peri<'a, peripherals::PB7>,
    dma: Peri<'a, peripherals::DMA2_CH1>,
    config: usart::Config,
    ring: &'a mut [u8; RX_RING],
) -> Option<RingBufferedUartRx<'a>> {
    match UartRx::new(usart1, pb7, dma, Irqs, config) {
        Ok(rx) => Some(rx.into_ring_buffered(&mut ring[..])),
        Err(e) => {
            defmt::warn!("uart[0] config: {:?}", e);
            error();
            None
        }
    }
}

/// The line session until the next command (`Ok`) or a new orientation (`Err`): `resolved` as for [guard], the
/// orientation `Auto` resolved to before (`None`: not yet, the session listens first). USART3 sends; USART3 receives
/// the SBU2 net and USART1 the SBU1 net, so a session that listens keeps the receiver that decoded and loses no byte.
async fn line(
    path: &mut impl SbuPath,
    r: &mut PlugUartResources,
    ring3: &mut [u8; RX_RING],
    ring1: &mut [u8; RX_RING],
    p: &Port,
    resolved: Option<Orientation>,
) -> Result<Command, Reorient> {
    let mut config = p.line;
    // the shifter's B side floats while it is off: no noise for the receivers then
    config.rx_pull = Pull::Up;
    let mut g = sbu::UartGuard::new(p.orientation, p.prevent_back_feed, resolved);
    let mut state = Shifter::Off;
    let o = match resolved {
        Some(o) => o,
        None => {
            let Some(uart) = usart3(
                r.usart3.reborrow(),
                r.pb9.reborrow(),
                (r.tx_dma.reborrow(), r.rx_dma.reborrow()),
                config,
                false,
            ) else {
                return Ok(COMMAND.wait().await);
            };
            let (mut tx, rx3) = uart.split();
            tx_pin(PB_SBU1_USART3, false);
            let mut rx3 = rx3.into_ring_buffered(&mut ring3[..]);
            let Some(mut rx1) = usart1_rx(
                r.usart1.reborrow(),
                r.pb7.reborrow(),
                r.monitor_dma.reborrow(),
                config,
                ring1,
            ) else {
                return Ok(COMMAND.wait().await);
            };
            let o = match select4(
                COMMAND.wait(),
                guard(path, &mut g, &mut state, None, false, Some(PB_SBU1_USART3)),
                listen(&mut rx1, &mut rx3),
                drop_tx(),
            )
            .await
            {
                Either4::First(c) => return Ok(c),
                Either4::Second(Reorient::To(o)) => o,
                // a listening guard ends only with an orientation
                Either4::Second(Reorient::Listen) => return Err(Reorient::Listen),
                Either4::Third(sbu1) => {
                    g.decoded(sbu1);
                    sbu::orientation_of_rx(sbu1)
                }
                Either4::Fourth(never) => match never {},
            };
            defmt::info!(
                "uart[0]: resolved while listening, swapped {}",
                o == Orientation::Swapped
            );
            if o == Orientation::Normal {
                drop(rx1);
                return run(path, &mut g, &mut state, o, &mut tx, &mut rx3).await;
            }
            // swapped: USART1 goes on receiving, USART3 sends on PB9
            drop(rx3);
            swap_tx_to_pb9(state == Shifter::On);
            return run(path, &mut g, &mut state, o, &mut tx, &mut rx1).await;
        }
    };
    if o == Orientation::Normal {
        let Some(uart) = usart3(
            r.usart3.reborrow(),
            r.pb9.reborrow(),
            (r.tx_dma.reborrow(), r.rx_dma.reborrow()),
            config,
            false,
        ) else {
            return Ok(COMMAND.wait().await);
        };
        let (mut tx, rx) = uart.split();
        let mut rx = rx.into_ring_buffered(&mut ring3[..]);
        return run(path, &mut g, &mut state, o, &mut tx, &mut rx).await;
    }
    let Some(mut rx) = usart1_rx(
        r.usart1.reborrow(),
        r.pb7.reborrow(),
        r.monitor_dma.reborrow(),
        config,
        ring1,
    ) else {
        return Ok(COMMAND.wait().await);
    };
    let Some(uart) = usart3(
        r.usart3.reborrow(),
        r.pb9.reborrow(),
        (r.tx_dma.reborrow(), r.rx_dma.reborrow()),
        config,
        true,
    ) else {
        return Ok(COMMAND.wait().await);
    };
    let (mut tx, _) = uart.split();
    run(path, &mut g, &mut state, o, &mut tx, &mut rx).await
}

/// The line in orientation `o`: sends with `tx`, receives with `rx`, the shifter as the guard says, until the next
/// command (`Ok`) or a new orientation (`Err`).
async fn run(
    path: &mut impl SbuPath,
    g: &mut sbu::UartGuard,
    state: &mut Shifter,
    o: Orientation,
    tx: &mut UartTx<'_, Async>,
    rx: &mut RingBufferedUartRx<'_>,
) -> Result<Command, Reorient> {
    let tx_pin = if o == Orientation::Swapped {
        PB_SBU2_USART3
    } else {
        PB_SBU1_USART3
    };
    match select4(
        COMMAND.wait(),
        guard(path, g, state, Some(o), true, Some(tx_pin)),
        send(tx, tx_pin),
        receive(rx, TAG_RX),
    )
    .await
    {
        Either4::First(c) => Ok(c),
        Either4::Second(r) => Err(r),
        Either4::Third(never) | Either4::Fourth(never) => match never {},
    }
}

/// Moves the TX of the running USART3 from PB8 to PB9 (CR2.SWAP), its receiver off, with PB9 on its USART when
/// `drive`. Not through a new `Uart`: that puts PB8 on its alternate function, USART3_TX, before CR2.SWAP is set,
/// and the USART would drive the SBU1 net the DUT sends on. PB8 stays an input ([tx_pin]); the session's end
/// ([hi_z]) and the next `Uart` (RCC reset) undo the rest.
fn swap_tx_to_pb9(drive: bool) {
    let u = pac::USART3;
    // CR2 is written only with UE off; the TX is idle, as nothing is sent while `Auto` listens
    u.cr1().modify(|w| w.set_ue(false));
    u.cr2().modify(|w| w.set_swap(true));
    u.cr1().modify(|w| {
        w.set_re(false);
        w.set_ue(true);
    });
    critical_section::with(|_| {
        pac::GPIOB
            .afr(PB_SBU2_USART3 / 8)
            .modify(|w| w.set_afr(PB_SBU2_USART3 % 8, AF_USART3));
        pac::GPIOB
            .otyper()
            .modify(|w| w.set_ot(PB_SBU2_USART3, vals::Ot::PushPull));
        pac::GPIOB
            .pupdr()
            .modify(|w| w.set_pupdr(PB_SBU2_USART3, vals::Pupdr::PullUp));
    });
    tx_pin(PB_SBU2_USART3, drive);
}

/// While `Auto` listens: forwards what both receivers get until one decodes a chunk without a line error, and
/// answers whether that was the SBU1 net's (`rx1`).
async fn listen(rx1: &mut RingBufferedUartRx<'_>, rx3: &mut RingBufferedUartRx<'_>) -> bool {
    match select(until_clean(rx1), until_clean(rx3)).await {
        Either::First(()) => true,
        Either::Second(()) => false,
    }
}

/// Moves received bytes into [RX] until a chunk without a line error went.
async fn until_clean(rx: &mut RingBufferedUartRx<'_>) {
    let mut buf = [0u8; UART_CHUNK_MAX];
    let mut flags = 0u8;
    let mut lost = 0u32;
    loop {
        let got = rx.read(&mut buf).await;
        LAST_RX_MS.store(Instant::now().as_millis() as u32, Ordering::Relaxed);
        match got {
            Ok(n) => {
                let clean = flags == 0;
                store(&buf[..n], TAG_RX, &mut flags, &mut lost);
                if clean && n > 0 {
                    return;
                }
            }
            Err(e) => flags |= error_flag(e),
        }
    }
}

/// While `Auto` listens: what the host sends is lost, as while parked (its credit comes back), and asks the guard
/// for a look at the idle levels.
async fn drop_tx() -> core::convert::Infallible {
    let mut buf = [0u8; UART_TX_MAX];
    loop {
        let n = TX.read(&mut buf).await;
        cnt::cnt!(sbu_uart_tx_unresolved: u32);
        done(n as u32);
        LOOK_ASKED.store(true, Ordering::Relaxed);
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
            Ok(n) => store(&buf[..n], tag, &mut flags, &mut lost),
            Err(e) => flags |= error_flag(e),
        }
    }
}

/// A received chunk into a free slot of [RX] with the line errors `flags` and the bytes `lost` before it (both
/// taken), or counted as lost.
fn store(bytes: &[u8], tag: u8, flags: &mut u8, lost: &mut u32) {
    match RX.free() {
        Some(slot) => {
            slot.set(bytes, tag, core::mem::take(flags));
            slot.lost = core::mem::take(lost);
            RX.fill();
            crate::uart::wake();
        }
        None => {
            cnt::cnt!(sbu_uart_rx_lost: u32);
            *lost = lost.saturating_add(bytes.len() as u32);
        }
    }
}

fn error_flag(e: usart::Error) -> u8 {
    cnt::cnt!(sbu_uart_rx_errors: u32);
    match e {
        usart::Error::Parity => RX_PARITY,
        usart::Error::Framing | usart::Error::Noise => RX_FRAMING,
        _ => RX_OVERRUN,
    }
}

/// Runs the monitor until the next command: USART1_RX on PB7 (line A, SBU1) and USART3_RX on PB9 (line B, SBU2),
/// through the shifter while the watched devices have power.
async fn run_monitor(
    path: &mut impl SbuPath,
    r: &mut PlugUartResources,
    ring3: &mut [u8; RX_RING],
    ring1: &mut [u8; RX_RING],
    line: usart::Config,
) -> Command {
    let levels = idle_levels(path).await;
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
    let mut g = sbu::UartGuard::new(Orientation::Normal, true, None);
    let mut state = Shifter::Off;
    match select3(
        COMMAND.wait(),
        guard(
            path,
            &mut g,
            &mut state,
            Some(Orientation::Normal),
            false,
            None,
        ),
        lines,
    )
    .await
    {
        Either3::First(c) => c,
        Either3::Second(_) => COMMAND.wait().await,
        Either3::Third(never) => never,
    }
}
