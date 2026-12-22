//! The plug UART, `uart[0]` on SBU (API-14, FW-7), for `src/ww/uart.rs`, on the push-pull translators of the SBU path
//! (`src/sbu_path.rs`, FW-97). USART3 sends on PB8 (SBU1), or on PB9 (SBU2) with CR2.SWAP for a swapped cable. Each
//! line has one receiver in every session: USART3 on PB9 for SBU2 and USART6, with CR2.SWAP, on PB8 for SBU1. The
//! monitor tags them line B and line A.
//!
//! One task, [plug_uart_task], owns both USARTs and runs what the server asks for through [open], [monitor] and [stop]:
//! a port (`Line`, `HighZ` or `Test` mode) or the monitor, one at a time, each set up from scratch.
//!
//! **What is on the lines.** Until the port may drive, the path is on its open-drain side with the MCU's pull-downs
//! (40 kΩ) behind it and both translators receive ([quiet_route]). Nothing drives SBU then, both receivers work, and
//! the idle levels can be read at any time: a powered DUT holds its TX high. That resolves `Auto` (`plug.orientation`,
//! [sbu::resolve]) and tells whether the DUT has a supply of its own. To send, the path isolates the open-drain side
//! and turns the translator of the TX line round.
//!
//! **Back-feed guard** ([sbu::UartGuard]). The port drives only with `prevent_back_feed` off or, with it, while the DUT
//! has power: plug VBUS on, or a line idling high while plug VBUS has been off for [sbu::SUPPLY_DECAY_MS]. Until then
//! it is parked: bytes sent meanwhile are lost on the floor (their credit comes back), `send_break` and `set_pin_level`
//! answer `NoPower`. The guard looks every [POLL_MS], every [PARKED_POLL_MS] while parked. Plug VBUS going off parks
//! the port and looks again. A DUT that runs on its own supply and loses it while the port drives is not seen until the
//! next session. The monitor never drives.
//!
//! **The target's level** (FW-109). Before the port drives, and again when VIO changed, it measures the lines on the
//! quiet route ([target::fits], about 50 ms). A level below VIO parks it: `send_break` and `set_pin_level` answer
//! [PortError::TargetLevel], and it measures again every [LEVEL_RETRY] or when VIO changes. The receivers go on
//! meanwhile, and bytes to send wait for the first measurement.
//!
//! **`Auto` before a line idles high** (FW-87). A DUT sends its first line right after its TX goes high, faster than a
//! look at the idle levels can follow, so a line port does not wait for it: both receivers forward what they get. The
//! first chunk without a line error names the DUT's TX line, and the port goes on with that receiver. A DUT that stays
//! silent is resolved by a look at the idle levels every [sbu::LISTEN_LOOK_MS], or at once when the host sends. Bytes
//! sent while listening are lost as while parked.
//!
//! **Data.** As the header UART (`src/uart.rs`): the `tx` sink writes into [TX], the task sends from it by DMA and
//! counts what went out in [take_tx_done]; received bytes go from the DMA ring into the slots of [RX]. A chunk ends on
//! an idle line (one character time) or when half the ring filled, so chunks are bursts of the line without the
//! header's gather time. A slot's tag says where its bytes came from ([TAG_RX], [TAG_LINE_A], [TAG_LINE_B]); a line
//! error marks the next chunk of that line.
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
use embassy_stm32::usart::{self, OutputConfig, RingBufferedUartRx, Uart, UartRx, UartTx};
use embassy_stm32::{Peri, peripherals};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::MutexGuard;
use embassy_sync::pipe::Pipe;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use portable_atomic::AtomicU32;
use portwright_api::{Orientation, VbusState};
use portwright_board::pins::{Holder, MODE_ALTERNATE, MODE_INPUT, PinWrite};
use portwright_board::sbu;
use portwright_board::sbu::path::{Direction, Lines, Status};

use crate::sbu_buffers::{BUFFERS, Buffers};
use crate::sbu_path::{self, Route, Source};
use crate::uart::{CHUNK_MAX, RX_FRAMING, RX_OVERRUN, RX_PARITY, RxSlot, RxSlots};
use crate::{Irqs, pins, power, target, vio};

/// Bytes the `tx` sink accepts ahead, its credit: the pipe [TX] holds all of them.
pub const TX_BUF: usize = 1024;
/// Received chunks held for the server task.
const RX_SLOTS: usize = 4;
/// Received bytes held for the server task, at most.
pub const RX_BUF: usize = RX_SLOTS * CHUNK_MAX;
/// Bytes taken out of [TX] for one DMA transfer.
const TX_CHUNK: usize = 128;
/// The first bytes of a received chunk, read before it gets a slot of [RX].
const RX_HEAD: usize = 16;
/// How often the back-feed guard looks at plug VBUS while the port drives or listens.
const POLL_MS: u32 = 5;
/// How often it looks at plug VBUS and the idle levels while parked: a DUT talks within a few ms of power-up.
const PARKED_POLL_MS: u32 = 1;
/// How long both receivers must have been quiet for a look at the idle levels while `Auto` listens: longer than the
/// gaps inside a line of text, so a start bit is not taken for an idle level.
const LOOK_QUIET: Duration = Duration::from_millis(50);
/// How often a port that a low level parks measures again. Each time the ADC changes its inputs twice.
const LEVEL_RETRY: Duration = Duration::from_millis(500);
/// USART3 on PB8 and PB9 (DS13560, alternate functions of port B).
const AF_USART3: u8 = 4;
/// USART6 on PB8 and PB9.
const AF_USART6: u8 = 8;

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
    /// Nothing on the lines, the pins still held.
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
/// The target's level is below VIO, and only that parks the port.
static LEVEL_LOW: AtomicBool = AtomicBool::new(false);
/// The port measures the target's level and may drive after it: bytes to send wait.
static CHECKING: AtomicBool = AtomicBool::new(false);
/// The host sent while `Auto` listened: the guard looks at the idle levels at its next poll.
static LOOK_ASKED: AtomicBool = AtomicBool::new(false);
/// When a receiver last got something while `Auto` listened, in ms since boot (wrapping): [rx_quiet].
static LAST_RX_MS: AtomicU32 = AtomicU32::new(0);
/// A break of so many ms for the port's TX, after the bytes queued before it.
static BREAK: Signal<CriticalSectionRawMutex, u32> = Signal::new();
/// The test mode's TX is SBU2.
static TEST_SWAP: AtomicBool = AtomicBool::new(false);
/// The host set the test mode's RX: that line is driven too.
static TEST_RX: AtomicBool = AtomicBool::new(false);

static TX: Pipe<CriticalSectionRawMutex, TX_BUF> = Pipe::new();
/// Bytes of [TX] sent (or lost while parked or stopped) since the server task looked.
static TX_DONE: AtomicU32 = AtomicU32::new(0);
/// Bytes taken out of [TX] and not sent yet.
static IN_FLIGHT: AtomicU32 = AtomicU32::new(0);
static RX: RxSlots<RX_SLOTS> = RxSlots::new();

/// The controllers of the plug UART. Its pins, PB8 and PB9, are the claim table's.
struct Usarts {
    usart3: Peri<'static, peripherals::USART3>,
    usart6: Peri<'static, peripherals::USART6>,
    tx_dma: Peri<'static, peripherals::DMA1_CH6>,
    rx3_dma: Peri<'static, peripherals::DMA1_CH7>,
    rx6_dma: Peri<'static, peripherals::DMA2_CH1>,
    /// The receive rings, there while a session runs.
    rings: Option<MutexGuard<'static, CriticalSectionRawMutex, Buffers>>,
}

/// Why a request to the port is refused.
#[derive(Copy, Clone, PartialEq, Eq, defmt::Format)]
pub enum PortError {
    /// Not the mode for it (no port, or another mode).
    WrongState,
    /// The DUT has no power and `prevent_back_feed` is on.
    NoPower,
    /// The target's level is below VIO.
    TargetLevel,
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
    // until the new session drives, whatever the one before did
    PARKED.store(true, Ordering::Relaxed);
    LEVEL_LOW.store(false, Ordering::Relaxed);
    target::forget();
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

/// Refuses while the port is parked, with the reason.
fn check_driving() -> Result<(), PortError> {
    if !PARKED.load(Ordering::Relaxed) {
        Ok(())
    } else if LEVEL_LOW.load(Ordering::Relaxed) {
        Err(PortError::TargetLevel)
    } else {
        Err(PortError::NoPower)
    }
}

/// Holds TX low for `ms` after the queued bytes: only in line mode, and not while parked.
pub fn send_break(ms: u32) -> Result<(), PortError> {
    if !line_open() {
        return Err(PortError::WrongState);
    }
    check_driving()?;
    BREAK.signal(ms);
    Ok(())
}

/// Sets a pin of the test mode: TX or RX driven `high` or low.
pub fn set_pin(pin: ww_uart::Pin, high: bool) -> Result<(), PortError> {
    if RUNNING.load(Ordering::Relaxed) != RUN_TEST {
        return Err(PortError::WrongState);
    }
    check_driving()?;
    let swap = TEST_SWAP.load(Ordering::Relaxed);
    let line = match (pin, swap) {
        (ww_uart::Pin::Tx, false) | (ww_uart::Pin::Rx, true) => sbu::SBU1_PP,
        (ww_uart::Pin::Rx, false) | (ww_uart::Pin::Tx, true) => sbu::SBU2_PP,
        _ => return Err(PortError::Unsupported),
    };
    sbu_path::write_pin(line, pin_input(Some(high)));
    if pin == ww_uart::Pin::Rx {
        TEST_RX.store(true, Ordering::Relaxed);
    }
    set_route(test_route(), Source::Output);
    Ok(())
}

/// Runs the sessions the server asks for, one at a time, for the life of the firmware.
#[embassy_executor::task]
pub async fn plug_uart_task(r: crate::PlugUartResources) {
    let mut usarts = Usarts {
        usart3: r.usart3,
        usart6: r.usart6,
        tx_dma: r.tx_dma,
        rx3_dma: r.rx3_dma,
        rx6_dma: r.rx6_dma,
        rings: None,
    };
    let mut next = COMMAND.wait().await;
    loop {
        let held = !matches!(next, Command::Stop) && claim();
        next = match next {
            Command::Stop => {
                finish();
                COMMAND.wait().await
            }
            _ if !held => COMMAND.wait().await,
            Command::Port(p) => port(&mut usarts, p).await,
            Command::Monitor(line) => run_monitor(&mut usarts, line).await,
        };
        usarts.rings = None;
        // what was not sent is lost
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

/// After the last session: the path off, the pins given back, `sbu.function` changed.
fn finish() {
    RUNNING.store(RUN_NONE, Ordering::Relaxed);
    PARKED.store(false, Ordering::Relaxed);
    sbu_path::release(Holder::SbuUart);
    STOPPED.signal(());
}

fn plug_vbus() -> bool {
    power::state(power::Which::Plug) == VbusState::On
}

/// A pin of the path as an input without a pull, with `output` in its output register.
fn pin_input(output: Option<bool>) -> PinWrite {
    PinWrite {
        output,
        open_drain: false,
        pull: 0,
        af: None,
        mode: MODE_INPUT,
    }
}

/// A pin behind a translator as a USART's receiver. The pull-up counts while VIO is off and nothing drives the pin.
fn receiver_pin(af: u8) -> PinWrite {
    PinWrite {
        output: None,
        open_drain: false,
        pull: 1,
        af: Some(af),
        mode: MODE_ALTERNATE,
    }
}

/// Asks for `route`, sending `source`, for this UART.
fn set_route(route: Route, source: Source) {
    sbu_path::set_route(Holder::SbuUart, route, source);
}

/// Nothing drives the lines, pull-downs hold them: how a session starts, parks, listens and ends.
pub fn quiet_route() {
    PARKED.store(true, Ordering::Relaxed);
    pull_down();
    set_route(Route::OpenDrain, Source::Alternate(AF_USART3));
}

/// The MCU's pull-downs on the open-drain side.
pub fn pull_down() {
    let pull_down = PinWrite {
        pull: 2,
        ..pin_input(None)
    };
    sbu_path::write_pin(sbu::SBU1, pull_down);
    sbu_path::write_pin(sbu::SBU2, pull_down);
}

/// The route that sends on the TX line of orientation `o`.
fn line_route(o: Orientation) -> Route {
    let (sbu1, sbu2) = if o == Orientation::Swapped {
        (Direction::Receive, Direction::Transmit)
    } else {
        (Direction::Transmit, Direction::Receive)
    };
    Route::PushPull(Lines { sbu1, sbu2 })
}

/// The test mode's route: TX sends, RX only once the host set it, as the DUT's TX may drive that line.
fn test_route() -> Route {
    if TEST_RX.load(Ordering::Relaxed) {
        return Route::PushPull(Lines {
            sbu1: Direction::Transmit,
            sbu2: Direction::Transmit,
        });
    }
    line_route(if TEST_SWAP.load(Ordering::Relaxed) {
        Orientation::Swapped
    } else {
        Orientation::Normal
    })
}

/// The idle levels of SBU1 and SBU2 on [quiet_route], `None` until the path is there.
fn idle_levels() -> Option<(bool, bool)> {
    (sbu_path::status() == Status::Ready).then(sbu_path::levels)
}

/// No receiver got a byte or an error for [LOOK_QUIET].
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

/// What a session does once it knows the orientation.
#[derive(Copy, Clone, PartialEq, Eq)]
enum Work {
    Line(Orientation),
    Test(Orientation),
}

impl Work {
    const fn orientation(self) -> Orientation {
        match self {
            Self::Line(o) | Self::Test(o) => o,
        }
    }

    fn drive(self) {
        match self {
            Self::Line(o) => set_route(line_route(o), Source::Alternate(AF_USART3)),
            Self::Test(_) => set_route(test_route(), Source::Output),
        }
        PARKED.store(false, Ordering::Relaxed);
    }
}

/// Whether the target's level lets the port drive, by the VIO it was measured at.
#[derive(Default)]
struct LevelCheck {
    /// The level fits this VIO, mV, or none is known.
    passed: Option<u16>,
    /// The level is below this VIO, mV, measured then.
    refused: Option<(u16, Instant)>,
}

impl LevelCheck {
    fn passed_at(&self, vio_mv: u16) -> bool {
        self.passed == Some(vio_mv)
    }

    fn refused_at(&self, vio_mv: u16) -> bool {
        self.refused.is_some_and(|(mv, _)| mv == vio_mv)
    }

    /// A measurement is due: VIO is on, and none was made with it lately.
    fn due(&self, vio_mv: u16) -> bool {
        let lately = self
            .refused
            .is_some_and(|(mv, at)| mv == vio_mv && at.elapsed() < LEVEL_RETRY);
        vio_mv != 0 && !lately
    }

    /// Measures the level on the quiet route, `false` when that is not there.
    async fn measure(&mut self, vio_mv: u16) -> bool {
        struct Checking;
        impl Drop for Checking {
            fn drop(&mut self) {
                CHECKING.store(false, Ordering::Relaxed);
            }
        }
        // a level that was refused does not hold up the sender: its bytes are lost, as while parked
        CHECKING.store(!self.refused_at(vio_mv), Ordering::Relaxed);
        let _checking = Checking;
        let Some(fits) = target::fits(vio_mv).await else {
            return false;
        };
        self.passed = fits.then_some(vio_mv);
        self.refused = (!fits).then(|| (vio_mv, Instant::now()));
        true
    }
}

/// Switches between [quiet_route] and `work`'s route as `g` says ([sbu::UartGuard]), until `Auto` resolves to an
/// orientation other than `work`'s. Without `work` the session listens, and any resolution ends it. A line session
/// ends to listen when its orientation is lost, the test mode parks until a line idles high.
async fn guard(g: &mut sbu::UartGuard, work: Option<Work>) -> Reorient {
    // the session starts on the quiet route
    let mut now = sbu::Drive::Park;
    let mut level = LevelCheck::default();
    let mut polled = Instant::now();
    loop {
        let vio_mv = vio::line_mv();
        if matches!(now, sbu::Drive::Line(_)) && !level.passed_at(vio_mv) {
            // VIO changed: what was measured is about another one
            quiet_route();
            now = sbu::Drive::Park;
        }
        let levels = match now {
            // parked for long, and the DUT may talk: a start bit is no idle level
            sbu::Drive::Park if level.refused_at(vio_mv) => None,
            sbu::Drive::Park => idle_levels(),
            sbu::Drive::Listen if g.look_due(LOOK_ASKED.load(Ordering::Relaxed)) && rx_quiet() => {
                LOOK_ASKED.store(false, Ordering::Relaxed);
                idle_levels()
            }
            _ => None,
        };
        let elapsed_ms = polled.elapsed().as_millis() as u32;
        polled += Duration::from_millis(u64::from(elapsed_ms));
        let to = match (g.poll(elapsed_ms, plug_vbus(), levels), work) {
            (sbu::Drive::Listen, Some(Work::Line(_))) => return Reorient::Listen,
            (sbu::Drive::Listen, Some(Work::Test(_))) => sbu::Drive::Park,
            (sbu::Drive::Line(o), w) if w.map(Work::orientation) != Some(o) => {
                defmt::info!(
                    "uart[0]: DUT up, swapped now: {}",
                    o == Orientation::Swapped
                );
                return Reorient::To(o);
            }
            (to, _) => to,
        };
        if to == sbu::Drive::Park {
            // the DUT may come back with another level
            level.passed = None;
        }
        // only a session that drives gets here with a line
        let blocked = matches!(to, sbu::Drive::Line(_)) && !level.passed_at(vio_mv);
        if blocked && level.due(vio_mv) && level.measure(vio_mv).await {
            // the guard looks at the DUT's power again before the port drives
            continue;
        }
        LEVEL_LOW.store(blocked && level.refused_at(vio_mv), Ordering::Relaxed);
        let to = if blocked { sbu::Drive::Park } else { to };
        if to != now {
            match (to, work) {
                (sbu::Drive::Line(_), Some(w)) => w.drive(),
                _ => quiet_route(),
            }
            now = to;
        }
        let poll_ms = if now == sbu::Drive::Park {
            PARKED_POLL_MS
        } else {
            POLL_MS
        };
        Timer::after(Duration::from_millis(u64::from(poll_ms))).await;
    }
}

/// Runs a port session until the next command, which it returns.
async fn port(r: &mut Usarts, p: Port) -> Command {
    if p.mode == PortMode::HighZ {
        PARKED.store(true, Ordering::Relaxed);
        set_route(Route::Idle, Source::Output);
        return COMMAND.wait().await;
    }
    r.rings = Some(BUFFERS.lock().await);
    // why the last session ended, for the next one that starts at once without a settled look
    let mut found = None;
    loop {
        quiet_route();
        let resolved = match found {
            Some(Reorient::To(o)) => Some(o),
            Some(Reorient::Listen) => None,
            None => {
                if sbu_path::ready().await.is_err() {
                    // VIO went off just now: the guard goes on once it is back
                    cnt::cnt!(sbu_uart_no_path: u32, warn);
                }
                let (sbu1, sbu2) = idle_levels().unwrap_or_default();
                defmt::info!("uart[0]: SBU1 {} SBU2 {}", sbu1, sbu2);
                sbu::resolve(p.orientation, sbu1, sbu2)
            }
        };
        if resolved.is_none() {
            cnt::cnt!(sbu_uart_orientation_unknown: u32);
        }
        defmt::info!(
            "uart[0]: {} at {} Bd, swapped {}",
            p.mode,
            p.line.baudrate,
            resolved.map(|o| o == Orientation::Swapped)
        );
        let mut g = sbu::UartGuard::new(p.orientation, p.prevent_back_feed, resolved);
        let ended = if p.mode == PortMode::Test {
            // until `Auto` is resolved the port is parked, for `Normal`
            test(&mut g, resolved.unwrap_or(Orientation::Normal)).await
        } else {
            line(r, &mut g, p.line, resolved).await
        };
        match ended {
            Ok(c) => return c,
            Err(r) => found = Some(r),
        }
    }
}

/// The test mode until the next command (`Ok`) or a new orientation (`Err`): both outputs start high, a line's idle
/// level.
async fn test(g: &mut sbu::UartGuard, o: Orientation) -> Result<Command, Reorient> {
    TEST_SWAP.store(o == Orientation::Swapped, Ordering::Relaxed);
    TEST_RX.store(false, Ordering::Relaxed);
    sbu_path::write_pin(sbu::SBU1_PP, pin_input(Some(true)));
    sbu_path::write_pin(sbu::SBU2_PP, pin_input(Some(true)));
    let ended = match select(COMMAND.wait(), guard(g, Some(Work::Test(o)))).await {
        Either::First(c) => Ok(c),
        Either::Second(r) => Err(r),
    };
    quiet_route();
    ended
}

/// Both USARTs on the lines, receiving. The path is on [quiet_route] while it is made and while it is dropped, which
/// makes PB8 and PB9 analog.
struct Link<'a> {
    tx: UartTx<'a, Async>,
    /// The SBU1 line's.
    rx6: Receiver<'a>,
    /// The SBU2 line's.
    rx3: Receiver<'a>,
}

impl<'a> Link<'a> {
    /// `None` when a USART refused the setting, which the handler checked (`ww/uart.rs`).
    fn new(r: &'a mut Usarts, mut config: usart::Config, tags: (u8, u8)) -> Option<Self> {
        let rings = r.rings.as_deref_mut()?;
        config.rx_pull = Pull::Up;
        // embassy puts a TX pin on the USART at once, while the translator still drives it: open drain, an idle TX lets
        // go of the line. The path makes the pin push-pull once it sends.
        config.tx_config = OutputConfig::OpenDrain;
        let uart3 = Uart::new(
            r.usart3.reborrow(),
            // SAFETY: the claim table hands the SBU pins to one function at a time, and `Holder::SbuUart` holds them
            // until this session ended and the pins are analog again. The two USARTs share them by the writes below.
            unsafe { peripherals::PB8::steal() },
            // SAFETY: as PB8
            unsafe { peripherals::PB9::steal() },
            r.tx_dma.reborrow(),
            r.rx3_dma.reborrow(),
            Irqs,
            config,
        );
        // USART6 has its RX on PB9 only: swapped, it receives on PB8
        config.swap_rx_tx = true;
        let rx6 = UartRx::new(
            r.usart6.reborrow(),
            // SAFETY: as above
            unsafe { peripherals::PB9::steal() },
            r.rx6_dma.reborrow(),
            Irqs,
            config,
        );
        let (uart3, rx6) = match (uart3, rx6) {
            (Ok(uart3), Ok(rx6)) => (uart3, rx6),
            (Err(e), _) | (_, Err(e)) => {
                defmt::warn!("uart[0] config: {:?}", e);
                error();
                return None;
            }
        };
        sbu_path::write_pin(sbu::SBU1_PP, receiver_pin(AF_USART6));
        sbu_path::write_pin(sbu::SBU2_PP, receiver_pin(AF_USART3));
        let (tx, rx3) = uart3.split();
        Some(Self {
            tx,
            rx6: Receiver::new(rx6.into_ring_buffered(&mut rings.second[..]), tags.0),
            rx3: Receiver::new(rx3.into_ring_buffered(&mut rings.first[..]), tags.1),
        })
    }

    /// The sender and the receiver for orientation `o`. The other receiver stops, and the TX pin is an input until the
    /// path sends.
    fn ends(&mut self, o: Orientation) -> (&mut UartTx<'a, Async>, &mut Receiver<'a>) {
        if o == Orientation::Swapped {
            self.rx3.uart.stop();
            // first the pin: the translator still drives PB9, and the swap puts the TX on it
            sbu_path::write_pin(sbu::SBU2_PP, pin_input(None));
            swap_usart3();
            (&mut self.tx, &mut self.rx6)
        } else {
            self.rx6.uart.stop();
            sbu_path::write_pin(sbu::SBU1_PP, pin_input(None));
            (&mut self.tx, &mut self.rx3)
        }
    }
}

/// Moves the TX of USART3 to PB9, its receiver off: the RX would be PB8, USART6's.
/// PB9 must not be on the USART: its TX is push-pull.
fn swap_usart3() {
    let u = pac::USART3;
    // CR2 is written only with UE off; nothing is sent before the orientation is known
    u.cr1().modify(|w| w.set_ue(false));
    u.cr2().modify(|w| w.set_swap(true));
    u.cr1().modify(|w| {
        w.set_re(false);
        w.set_ue(true);
    });
}

/// The line session until the next command (`Ok`) or a new orientation (`Err`). Without a `resolved` orientation it
/// listens first and keeps the receiver that decoded, so it loses no byte.
async fn line(
    r: &mut Usarts,
    g: &mut sbu::UartGuard,
    config: usart::Config,
    resolved: Option<Orientation>,
) -> Result<Command, Reorient> {
    let Some(mut link) = Link::new(r, config, (TAG_RX, TAG_RX)) else {
        return Ok(COMMAND.wait().await);
    };
    let o = match resolved {
        Some(o) => o,
        None => {
            let o = match select4(
                COMMAND.wait(),
                guard(g, None),
                select(link.rx6.until_clean(), link.rx3.until_clean()),
                drop_tx(),
            )
            .await
            {
                Either4::First(c) => return Ok(c),
                Either4::Second(Reorient::To(o)) => o,
                // a listening guard ends only with an orientation
                Either4::Second(Reorient::Listen) => return Err(Reorient::Listen),
                Either4::Third(decoded) => {
                    let sbu1 = matches!(decoded, Either::First(()));
                    g.decoded(sbu1);
                    sbu::orientation_of_rx(sbu1)
                }
                Either4::Fourth(never) => match never {},
            };
            defmt::info!(
                "uart[0]: resolved while listening, swapped {}",
                o == Orientation::Swapped
            );
            o
        }
    };
    let (tx, rx) = link.ends(o);
    let ended = match select4(
        COMMAND.wait(),
        guard(g, Some(Work::Line(o))),
        send(tx),
        rx.forward(),
    )
    .await
    {
        Either4::First(c) => Ok(c),
        Either4::Second(r) => Err(r),
        Either4::Third(never) | Either4::Fourth(never) => match never {},
    };
    // before the USARTs let go of the pins
    quiet_route();
    ended
}

/// One line's receiver, into [RX].
struct Receiver<'a> {
    uart: RingBufferedUartRx<'a>,
    tag: u8,
    /// Line errors since the last chunk, for the next one.
    flags: u8,
    /// Bytes lost since the last slot filled.
    lost: u32,
}

impl<'a> Receiver<'a> {
    const fn new(uart: RingBufferedUartRx<'a>, tag: u8) -> Self {
        Self {
            uart,
            tag,
            flags: 0,
            lost: 0,
        }
    }

    /// Moves received bytes into [RX].
    async fn forward(&mut self) -> core::convert::Infallible {
        loop {
            self.chunk().await;
        }
    }

    /// Moves received bytes into [RX] until a chunk without a line error went.
    async fn until_clean(&mut self) {
        while !self.chunk().await {}
    }

    /// Waits for one chunk, or a line error, and moves it into [RX], or counts it as lost. Whether it came without a
    /// line error.
    async fn chunk(&mut self) -> bool {
        let mut head = [0; RX_HEAD];
        let got = self.uart.read(&mut head).await;
        LAST_RX_MS.store(Instant::now().as_millis() as u32, Ordering::Relaxed);
        let n = match got {
            Ok(n) => n,
            Err(e) => {
                self.flags |= error_flag(e);
                return false;
            }
        };
        let clean = self.flags == 0;
        // the slot is this receiver's until `fill`: with bytes in the ring `read` does not wait
        let Some(slot) = RX.free() else {
            self.lose(n);
            return clean;
        };
        slot.set(&head[..n], self.tag, core::mem::take(&mut self.flags));
        slot.lost = core::mem::take(&mut self.lost);
        while !slot.rest().is_empty() && self.uart.read_ready() == Ok(true) {
            match self.uart.read(slot.rest()).await {
                Ok(n) => slot.extend(n),
                Err(e) => {
                    self.flags |= error_flag(e);
                    break;
                }
            }
        }
        RX.fill();
        crate::uart::wake();
        clean
    }

    fn lose(&mut self, n: usize) {
        cnt::cnt!(sbu_uart_rx_lost: u32);
        self.lost = self.lost.saturating_add(n as u32);
    }
}

/// While `Auto` listens: what the host sends is lost, as while parked (its credit comes back), and asks the guard
/// for a look at the idle levels.
async fn drop_tx() -> core::convert::Infallible {
    let mut buf = [0u8; RX_HEAD];
    loop {
        let n = TX.read(&mut buf).await;
        cnt::cnt!(sbu_uart_tx_unresolved: u32);
        done(n as u32);
        LOOK_ASKED.store(true, Ordering::Relaxed);
    }
}

/// Sends what the `tx` sink queued, and the breaks asked for after it.
async fn send(tx: &mut UartTx<'_, Async>) -> core::convert::Infallible {
    let mut buf = [0u8; TX_CHUNK];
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
                sbu_path::hold_low(true);
                Timer::after_millis(u64::from(ms)).await;
                sbu_path::hold_low(false);
            }
            Either::Second(n) => write(tx, &buf[..n]).await,
        }
    }
}

async fn write(tx: &mut UartTx<'_, Async>, bytes: &[u8]) {
    let n = bytes.len() as u32;
    IN_FLIGHT.store(n, Ordering::Relaxed);
    while CHECKING.load(Ordering::Relaxed) {
        Timer::after_millis(1).await;
    }
    // on its way to sending; bytes for a path that cannot come up are lost, as while parked
    if sbu_path::ready().await.is_err() {
        cnt::cnt!(sbu_uart_tx_no_path: u32);
    }
    if tx.write(bytes).await.is_err() {
        error();
    }
    IN_FLIGHT.store(0, Ordering::Relaxed);
    done(n);
}

fn error_flag(e: usart::Error) -> u8 {
    cnt::cnt!(sbu_uart_rx_errors: u32);
    match e {
        usart::Error::Parity => RX_PARITY,
        usart::Error::Framing | usart::Error::Noise => RX_FRAMING,
        _ => RX_OVERRUN,
    }
}

/// Runs the monitor until the next command: USART6 on SBU1 (line A) and USART3 on SBU2 (line B).
async fn run_monitor(r: &mut Usarts, line: usart::Config) -> Command {
    r.rings = Some(BUFFERS.lock().await);
    quiet_route();
    defmt::info!("uart[0] monitor at {} Bd", line.baudrate);
    let Some(mut link) = Link::new(r, line, (TAG_LINE_A, TAG_LINE_B)) else {
        return COMMAND.wait().await;
    };
    match select3(COMMAND.wait(), link.rx6.forward(), link.rx3.forward()).await {
        Either3::First(c) => c,
        Either3::Second(never) | Either3::Third(never) => match never {},
    }
}
