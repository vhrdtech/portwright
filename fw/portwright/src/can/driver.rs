//! The FDCAN controllers (FW-36): one task per controller, the only one that calls canzone for it. Modelled on the USB
//! CAN adapter's firmware (B135), with byte queues in place of frame queues.
//!
//! The tasks run on an interrupt executor below the VBUS cut and the PD source and above everything in thread mode: the
//! controllers hold 3 received frames per FIFO, 150 us of short frames at 1 Mbit/s. A flash erase stops the CPU for
//! longer (22 ms). What is lost is counted at its place in the stream.

use canzone::config::{FdCanConfig, FrameTransmissionConfig, GlobalFilter, NonMatchingFilter};
use canzone::pac::message_ram::{Esi, FrameFormat};
use canzone::{
    BusMonitoringMode, ConfigMode, DataBitTiming, ErrorCounters, ExtendedFilter, ExtendedId,
    ExternalLoopbackMode, FdCan, FdCanInstance, FdCanInstances, FilterAction, FilterMatch, Id,
    InternalLoopbackMode, InterruptLine, Interrupts, NominalBitTiming, NormalOperationMode,
    RestrictedOperationMode, RxFifo, StandardFilter, StandardId, StatusReader,
    TransceiverDelayCompensation, TxFrameHeader,
};
use cnt::cnt;
use defmt::{info, unwrap, warn};
use embassy_executor::InterruptExecutor;
use embassy_futures::select::{Either4, select4};
use embassy_stm32::interrupt;
use embassy_stm32::interrupt::{InterruptExt, Priority};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_sync::once_lock::OnceLock;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use portable_atomic::{AtomicU32, Ordering};
use portwright_board::can::filter::{
    EXTENDED_FILTERS, HwAction, HwFilter, HwMatch, STANDARD_FILTERS,
};
use portwright_board::can::queue::{DATA_MAX, FrameMeta, Popped};
use portwright_board::can::{self as rules, HwConfig, HwState, Port, Recovery};
use portwright_board::per_port;
use portwright_board::per_port::PerPort;
use ww_can_bus::{Mode, ProtocolError, TxOutcome};

use super::{COUNT, RX, TX, free, note_change, set_state, with_filters};

/// How long the frames in the controller may take to go out before a new configuration drops them.
const TX_DRAIN: Duration = Duration::from_millis(20);
/// How often a bus-off with a delayed recovery is looked for.
const BUS_OFF_POLL: Duration = Duration::from_millis(10);
/// The error state changed, either way.
const STATE_EVENTS: Interrupts = Interrupts::WARNING_STATUS
    .union(Interrupts::ERROR_PASSIVE)
    .union(Interrupts::BUS_OFF);
/// What wakes the task on the bus: a received frame, a lost one, room for the next one to send, another error state.
const EVENTS: Interrupts = Interrupts::RX_FIFO0_NEW_MESSAGE
    .union(Interrupts::RX_FIFO1_NEW_MESSAGE)
    .union(Interrupts::RX_FIFO0_MESSAGE_LOST)
    .union(Interrupts::RX_FIFO1_MESSAGE_LOST)
    .union(Interrupts::TX_COMPLETED)
    .union(Interrupts::TX_CANCELLATION_FINISHED)
    .union(STATE_EVENTS);

/// What a driver is asked.
pub enum Command {
    /// Off the bus, set up as the configuration says with the lists of [`with_filters`], and into the mode.
    Configure(HwConfig, Mode),
    /// The filter lists changed.
    Filters,
    /// Bus-off recovery now.
    Recover,
    /// Drop every frame waiting.
    TxAbort,
}

/// The driver's answer.
pub enum Reply {
    Done,
    /// The controller did not take the configuration or the mode: it is off the bus.
    Failed,
    NotBusOff,
    /// Frames dropped.
    Aborted(u32),
}

static COMMANDS: PerPort<Channel<CriticalSectionRawMutex, Command, 1>> = per_port!(Channel::new());
static REPLIES: PerPort<Signal<CriticalSectionRawMutex, Reply>> = per_port!(Signal::new());
/// The port's task and the server both ask.
static ASKING: PerPort<Mutex<CriticalSectionRawMutex, ()>> = per_port!(Mutex::new(()));
static TX_READY: PerPort<Signal<CriticalSectionRawMutex, ()>> = per_port!(Signal::new());
static STATUS: PerPort<OnceLock<StatusReader>> = per_port!(OnceLock::new());
/// Reading the error counters clears `ECR.CEL`: collected here for `protocol_status`.
static ERROR_LOG: PerPort<AtomicU32> = per_port!(AtomicU32::new(0));

static EXECUTOR: InterruptExecutor = InterruptExecutor::new();

#[interrupt]
unsafe fn TIM15() {
    // SAFETY: this is the vector the executor was started on
    unsafe { EXECUTOR.on_interrupt() }
}

#[interrupt]
fn TIM16_FDCAN_IT0() {
    canzone::on_interrupt(FdCanInstance::FdCan1, InterruptLine::Line0);
    canzone::on_interrupt(FdCanInstance::FdCan2, InterruptLine::Line0);
}

#[interrupt]
fn TIM17_FDCAN_IT1() {
    canzone::on_interrupt(FdCanInstance::FdCan1, InterruptLine::Line1);
    canzone::on_interrupt(FdCanInstance::FdCan2, InterruptLine::Line1);
}

/// Starts both drivers. The controllers' clock is on and they are fresh from reset.
pub fn start() {
    let mut instances = unwrap!(FdCanInstances::new());
    interrupt::TIM15.set_priority(Priority::P2);
    let spawner = EXECUTOR.start(interrupt::TIM15);
    for port in Port::ALL {
        let instance = match port {
            Port::Plug => FdCanInstance::FdCan1,
            Port::Header => FdCanInstance::FdCan2,
        };
        let can = match unwrap!(instances.take(instance)).into_config_mode() {
            Ok(can) => can,
            Err((e, _)) => {
                cnt!(can_no_controller: u32, warn);
                warn!("{}: controller does not answer: {}", port, e);
                continue;
            }
        };
        if STATUS[port].init(can.status_reader()).is_err() {
            cnt!(can_started_twice: u32, warn);
        }
        spawner.spawn(unwrap!(driver_task(port, can)));
    }
    for irq in [interrupt::TIM16_FDCAN_IT0, interrupt::TIM17_FDCAN_IT1] {
        irq.set_priority(Priority::P2);
        // SAFETY: the handlers above only call canzone's, for controllers that are set up
        unsafe { irq.enable() };
    }
}

/// Asks the driver of `port` and waits for its answer. Not cancel-safe: the answer would be taken for the next one.
pub async fn command(port: Port, command: Command) -> Reply {
    if STATUS[port].try_get().is_none() {
        // no controller, no task
        return Reply::Failed;
    }
    let _asking = ASKING[port].lock().await;
    COMMANDS[port].send(command).await;
    REPLIES[port].wait().await
}

/// Frames were queued.
pub fn wake(port: Port) {
    TX_READY[port].signal(());
}

/// The controller on the bus.
enum Running {
    Normal(FdCan<NormalOperationMode>),
    Restricted(FdCan<RestrictedOperationMode>),
    ListenOnly(FdCan<BusMonitoringMode>),
    InternalLoopback(FdCan<InternalLoopbackMode>),
    ExternalLoopback(FdCan<ExternalLoopbackMode>),
}

/// `$body` with `$c` the controller, whatever its mode.
macro_rules! each {
    ($running:expr, $c:ident => $body:expr) => {
        match $running {
            Running::Normal($c) => $body,
            Running::Restricted($c) => $body,
            Running::ListenOnly($c) => $body,
            Running::InternalLoopback($c) => $body,
            Running::ExternalLoopback($c) => $body,
        }
    };
}

/// `$body` with `$c` the controller in a mode that sends, else `$otherwise`.
macro_rules! sending {
    ($running:expr, $c:ident => $body:expr, $otherwise:expr) => {
        match $running {
            Running::Normal($c) => $body,
            Running::InternalLoopback($c) => $body,
            Running::ExternalLoopback($c) => $body,
            Running::Restricted(_) | Running::ListenOnly(_) => $otherwise,
        }
    };
}

impl Running {
    fn start(
        can: FdCan<ConfigMode>,
        mode: Mode,
    ) -> Result<Running, (canzone::Error, FdCan<ConfigMode>)> {
        Ok(match mode {
            Mode::Normal => Running::Normal(can.into_normal()?),
            Mode::Restricted => Running::Restricted(can.into_restricted()?),
            Mode::InternalLoopback => Running::InternalLoopback(can.into_internal_loopback()?),
            Mode::ExternalLoopback => Running::ExternalLoopback(can.into_external_loopback()?),
            _ => Running::ListenOnly(can.into_bus_monitoring()?),
        })
    }

    /// Back to the configuration mode; frames still in the controller are dropped.
    fn stop(self) -> Result<FdCan<ConfigMode>, (canzone::Error, Running)> {
        match self {
            Running::Normal(c) => c
                .into_config_mode()
                .map_err(|(e, c)| (e, Running::Normal(c))),
            Running::Restricted(c) => c
                .into_config_mode()
                .map_err(|(e, c)| (e, Running::Restricted(c))),
            Running::ListenOnly(c) => c
                .into_config_mode()
                .map_err(|(e, c)| (e, Running::ListenOnly(c))),
            Running::InternalLoopback(c) => c
                .into_config_mode()
                .map_err(|(e, c)| (e, Running::InternalLoopback(c))),
            Running::ExternalLoopback(c) => c
                .into_config_mode()
                .map_err(|(e, c)| (e, Running::ExternalLoopback(c))),
        }
    }
}

/// A frame and its data.
type Queued = (FrameMeta, [u8; DATA_MAX]);

/// Frames in the controller's TX FIFO at most.
const TX_FIFO: usize = 3;

/// A frame in the controller.
struct InController {
    /// `stamp` is its credit.
    meta: FrameMeta,
    /// Its mark in the controller's TX events.
    seq: u8,
    outcome: TxOutcome,
}

/// What was taken out of [`TX`] and is not done on the bus.
struct Outbox {
    /// The controller had no room for it.
    waiting: Option<Queued>,
    /// Oldest first, without gaps.
    in_controller: [Option<InController>; TX_FIFO],
    seq: u8,
}

impl Outbox {
    const fn new() -> Self {
        Self {
            waiting: None,
            in_controller: [const { None }; TX_FIFO],
            seq: 0,
        }
    }

    fn next(&mut self, port: Port) -> Option<Queued> {
        self.waiting.take().or_else(|| next_queued(port))
    }

    fn entered(&mut self, meta: FrameMeta) {
        let entry = InController {
            meta,
            seq: self.seq,
            // until the controller says that it was sent
            outcome: TxOutcome::Failed,
        };
        self.seq = self.seq.wrapping_add(1);
        match self.in_controller.iter_mut().find(|f| f.is_none()) {
            Some(slot) => *slot = Some(entry),
            // the controller takes no fourth frame
            None => {
                cnt!(can_tx_fifo_over: u32, warn);
            }
        }
    }

    /// Reads the controller's TX events: the frames that went out. It has room for as many as for frames.
    fn collect(&mut self, can: &mut Running) {
        while let Ok(Some(event)) = each!(&mut *can, c => c.take_tx_event()) {
            let sent = self
                .in_controller
                .iter_mut()
                .flatten()
                .find(|f| f.seq == event.marker);
            match sent {
                Some(frame) => frame.outcome = TxOutcome::Sent,
                None => {
                    cnt!(can_tx_event_unknown: u32, warn);
                }
            }
        }
    }

    /// The frames in the controller are cancelled; one on the bus may still go out.
    fn cancelled(&mut self) {
        for frame in self.in_controller.iter_mut().flatten() {
            if frame.outcome == TxOutcome::Failed {
                frame.outcome = TxOutcome::Aborted;
            }
        }
    }

    /// All but the newest `left` frames in the controller are done: acknowledged, cancelled, or failed in one-shot
    /// mode. Their credit goes back.
    fn settle(&mut self, port: Port, left: usize) {
        let done = self
            .in_controller
            .iter()
            .flatten()
            .count()
            .saturating_sub(left);
        for slot in self.in_controller.iter_mut().take(done) {
            if let Some(frame) = slot.take() {
                finish(port, &frame.meta, frame.outcome);
            }
        }
        self.in_controller.rotate_left(done);
    }
}

/// A frame is done: its credit goes back, and its outcome to the host if it asked.
fn finish(port: Port, meta: &FrameMeta, outcome: TxOutcome) {
    free(port, meta.stamp);
    super::done(port, meta, outcome);
}

#[embassy_executor::task(pool_size = COUNT)]
async fn driver_task(port: Port, mut can: FdCan<ConfigMode>) {
    let mut hw = HwConfig::OFF;
    let mut mode = Mode::Off;
    let mut outbox = Outbox::new();
    let mut is_first = true;
    loop {
        let mut reply = if apply(port, &mut can, &hw) {
            Reply::Done
        } else {
            mode = Mode::Off;
            Reply::Failed
        };
        let command = if rules::mode_runs(mode) {
            match Running::start(can, mode) {
                Ok(mut running) => {
                    set_state(port, hw, mode);
                    REPLIES[port].signal(reply);
                    let command = run(port, &mut running, &hw, &mut outbox).await;
                    drain(&running).await;
                    outbox.collect(&mut running);
                    outbox.cancelled();
                    can = stop(running).await;
                    outbox.settle(port, 0);
                    command
                }
                Err((e, c)) => {
                    warn!("{}: can't go on the bus: {}", port, e);
                    cnt!(can_start_errors: u32, warn);
                    can = c;
                    reply = Reply::Failed;
                    set_state(port, hw, Mode::Off);
                    REPLIES[port].signal(reply);
                    off_bus(port, &mut outbox).await
                }
            }
        } else {
            set_state(port, hw, mode);
            // nobody asked for the state after boot
            if !core::mem::take(&mut is_first) {
                REPLIES[port].signal(reply);
            }
            off_bus(port, &mut outbox).await
        };
        is_first = false;
        if let Command::Configure(new, new_mode) = command {
            (hw, mode) = (new, new_mode);
        }
    }
}

/// Setting INIT does not fail on a controller with a clock; if it does, it is tried again.
async fn stop(mut running: Running) -> FdCan<ConfigMode> {
    loop {
        match running.stop() {
            Ok(can) => return can,
            Err((e, r)) => {
                warn!("CAN: can't leave the bus: {}", e);
                cnt!(can_stop_errors: u32, warn);
                running = r;
                Timer::after_millis(1).await;
            }
        }
    }
}

/// On the bus until a command needs the controller off it.
async fn run(port: Port, can: &mut Running, hw: &HwConfig, outbox: &mut Outbox) -> Command {
    let (commands, tx_ready) = (&COMMANDS[port], &TX_READY[port]);
    let replies = &REPLIES[port];
    let sends = sending!(&*can, _c => true, false);
    let mut bus_off_since: Option<Instant> = None;
    loop {
        receive(port, can);
        if sends {
            send(port, can, outbox);
        } else {
            drop_queued(port, outbox);
        }
        let tick = async {
            match hw.recovery {
                Recovery::AfterMs(_) if sends => Timer::after(BUS_OFF_POLL).await,
                _ => core::future::pending().await,
            }
        };
        let woken = select4(
            commands.receive(),
            async { each!(&mut *can, c => c.wait_interrupts(EVENTS).await) },
            tx_ready.wait(),
            tick,
        )
        .await;
        match woken {
            Either4::First(Command::Recover) => replies.signal(recover(can)),
            Either4::First(Command::TxAbort) => {
                let queued = abort_queued(port, outbox);
                let in_controller = sending!(&mut *can, c => c.cancel_pending(), 0);
                outbox.cancelled();
                replies.signal(Reply::Aborted(queued + in_controller));
            }
            Either4::First(command) => return command,
            Either4::Second(flags) => {
                count_overruns(port, flags);
                if flags.intersects(STATE_EVENTS) {
                    note_change(port);
                }
            }
            Either4::Third(()) => {}
            Either4::Fourth(()) => {
                if let Recovery::AfterMs(ms) = hw.recovery {
                    recover_after(can, ms, &mut bus_off_since);
                }
            }
        }
    }
}

/// Off the bus: nothing is sent.
async fn off_bus(port: Port, outbox: &mut Outbox) -> Command {
    let (commands, tx_ready) = (&COMMANDS[port], &TX_READY[port]);
    let replies = &REPLIES[port];
    loop {
        drop_queued(port, outbox);
        match embassy_futures::select::select(commands.receive(), tx_ready.wait()).await {
            embassy_futures::select::Either::First(Command::Recover) => {
                replies.signal(Reply::NotBusOff);
            }
            embassy_futures::select::Either::First(Command::TxAbort) => {
                replies.signal(Reply::Aborted(abort_queued(port, outbox)));
            }
            embassy_futures::select::Either::First(command) => return command,
            embassy_futures::select::Either::Second(()) => {}
        }
    }
}

/// Moves the frames of both FIFOs into [`RX`]. The FIFOs hold 6 frames and fill slower than this empties them.
fn receive(port: Port, can: &mut Running) {
    let mut data = [0; DATA_MAX];
    let mut has_frames = false;
    for fifo in [RxFifo::Fifo0, RxFifo::Fifo1] {
        loop {
            let header = match each!(&mut *can, c => c.receive_fifo(fifo, &mut data)) {
                Ok(Some((header, _))) => header,
                Ok(None) => break,
                Err(e) => {
                    warn!("{}: receive: {}", port, e);
                    cnt!(can_rx_errors: u32, warn);
                    break;
                }
            };
            let (id, extended) = match header.id {
                Id::Standard(id) => (u32::from(id.as_raw()), false),
                Id::Extended(id) => (id.as_raw(), true),
            };
            let meta = FrameMeta {
                id,
                extended,
                remote: header.rtr,
                fd: matches!(header.frame_format, FrameFormat::FD),
                brs: header.bit_rate_switching,
                esi: header.error_passive,
                len: header.len,
                filter: header.filter_index,
                stamp: Instant::now().as_micros() as u32,
                marker: None,
            };
            if !RX[port].lock(|q| q.borrow_mut().push(&meta, &data)) {
                cnt!(can_rx_queue_full: u32);
            }
            has_frames = true;
        }
    }
    if has_frames {
        crate::ww::OBSERVE.wake();
    }
}

/// A frame came while a FIFO was full: one lost at least, the controller has no count.
fn count_overruns(port: Port, flags: Interrupts) {
    for fifo in [RxFifo::Fifo0, RxFifo::Fifo1] {
        if flags.intersects(Interrupts::rx_fifo_message_lost(fifo)) {
            cnt!(can_rx_fifo_overruns: u32);
            RX[port].lock(|q| q.borrow_mut().lost(1));
            crate::ww::OBSERVE.wake();
        }
    }
}

/// Takes the next frame to send out of the queue.
fn next_queued(port: Port) -> Option<Queued> {
    let mut data = [0; DATA_MAX];
    loop {
        match TX[port].lock(|q| q.borrow_mut().pop(&mut data))? {
            Popped::Frame(meta) => return Some((meta, data)),
            // the server gave the credit of a frame without room back
            Popped::Lost(_) => {}
        }
    }
}

/// Gives back the credit of the frames done on the bus, and fills the controller.
fn send(port: Port, can: &mut Running, outbox: &mut Outbox) {
    let room = sending!(&*can, c => usize::from(c.tx_fifo_free_level()), TX_FIFO);
    // after the room was read: a frame that left has its event
    outbox.collect(can);
    outbox.settle(port, TX_FIFO.saturating_sub(room));
    while let Some((meta, data)) = outbox.next(port) {
        let Some(header) = tx_header(&meta, outbox.seq) else {
            // `tx_plan` checked the ID
            cnt!(can_tx_bad_id: u32, warn);
            finish(port, &meta, TxOutcome::Rejected);
            continue;
        };
        let Some(bytes) = data.get(..usize::from(meta.len)) else {
            // `tx_plan` made the length from the data
            cnt!(can_tx_bad_length: u32, warn);
            finish(port, &meta, TxOutcome::Rejected);
            continue;
        };
        let result = sending!(&mut *can, c => c.transmit(header, bytes).map(|_| ()), Err(canzone::Error::TxQueueFull));
        match result {
            Ok(()) => {
                outbox.entered(meta);
                continue;
            }
            Err(canzone::Error::TxQueueFull) => {
                outbox.waiting = Some((meta, data));
                return;
            }
            Err(e) => {
                // `tx_plan` checked the frame
                warn!("{}: transmit: {}", port, e);
                cnt!(can_tx_errors: u32, warn);
            }
        }
        finish(port, &meta, TxOutcome::Rejected);
    }
}

fn tx_header(meta: &FrameMeta, seq: u8) -> Option<TxFrameHeader> {
    let id = if meta.extended {
        Id::Extended(ExtendedId::new(meta.id)?)
    } else {
        Id::Standard(StandardId::new(u16::try_from(meta.id).ok()?)?)
    };
    Some(TxFrameHeader {
        frame_format: if meta.fd {
            FrameFormat::FD
        } else {
            FrameFormat::Classic
        },
        id,
        bit_rate_switching: meta.brs,
        error_state: Esi::EsiDependsOnErrorPassive,
        remote: meta.remote,
        marker: Some(seq),
    })
}

/// Drops what waits for a controller that does not send.
fn drop_queued(port: Port, outbox: &mut Outbox) {
    let dropped = empty_queue(port, outbox, TxOutcome::Rejected);
    if dropped > 0 {
        cnt!(can_tx_dropped_not_sending: u32 += dropped);
    }
}

fn abort_queued(port: Port, outbox: &mut Outbox) -> u32 {
    empty_queue(port, outbox, TxOutcome::Aborted)
}

fn empty_queue(port: Port, outbox: &mut Outbox, outcome: TxOutcome) -> u32 {
    let mut dropped = 0;
    while let Some((meta, _)) = outbox.next(port) {
        finish(port, &meta, outcome);
        dropped += 1;
    }
    dropped
}

fn recover_after(can: &mut Running, ms: u32, since: &mut Option<Instant>) {
    if !each!(&*can, c => c.is_bus_off()) {
        *since = None;
        return;
    }
    let at = *since.get_or_insert_with(Instant::now);
    if at.elapsed() >= Duration::from_millis(u64::from(ms)) {
        *since = None;
        cnt!(can_bus_off_recoveries: u32);
        recover(can);
    }
}

/// Clearing INIT starts the recovery: 129 times 11 recessive bits.
fn recover(can: &mut Running) -> Reply {
    match sending!(&mut *can, c => c.recover_from_bus_off(), Ok(false)) {
        Ok(true) => Reply::Done,
        Ok(false) => Reply::NotBusOff,
        Err(e) => {
            warn!("CAN: recovery: {}", e);
            cnt!(can_recovery_errors: u32, warn);
            Reply::Failed
        }
    }
}

/// Lets the frames in the controller go out, for a while.
async fn drain(can: &Running) {
    let start = Instant::now();
    while !sending!(can, c => c.is_idle(), true) {
        if start.elapsed() >= TX_DRAIN {
            cnt!(can_tx_dropped_reconfigure: u32);
            return;
        }
        Timer::after_micros(200).await;
    }
}

/// Sets the controller up. `false`: it did not take it.
fn apply(port: Port, can: &mut FdCan<ConfigMode>, hw: &HwConfig) -> bool {
    let config = match config(port, hw) {
        Ok(c) => c,
        Err(e) => {
            // checked by the board rules against the same limits
            warn!("{}: bit timing refused: {}", port, e);
            cnt!(can_config_errors: u32, warn);
            return false;
        }
    };
    let mut is_ok = can.apply_config(config).is_ok();
    // one element at a time: the lists are too large for this stack
    for i in 0..STANDARD_FILTERS {
        let filter = with_filters(port, |f| f.standard.get(i).copied().flatten());
        let element = filter.as_ref().and_then(standard_filter);
        is_ok &= can.set_standard_filter(i as u8, element).is_ok();
    }
    for i in 0..EXTENDED_FILTERS {
        let filter = with_filters(port, |f| f.extended.get(i).copied().flatten());
        let element = filter.as_ref().and_then(extended_filter);
        is_ok &= can.set_extended_filter(i as u8, element).is_ok();
    }
    if is_ok {
        info!("{}: {} bit/s", port, rules::bit_rate(&hw.nominal));
    } else {
        cnt!(can_config_errors: u32, warn);
    }
    is_ok
}

fn config(port: Port, hw: &HwConfig) -> Result<FdCanConfig, canzone::BitTimingError> {
    let n = &hw.nominal;
    let mut config = FdCanConfig::default()
        .set_nominal_bit_timing(NominalBitTiming::new(
            n.prescaler.get(),
            n.seg1.get(),
            n.seg2.get(),
            n.sjw.get(),
        )?)
        .set_frame_transmit(FrameTransmissionConfig::ClassicCanOnly)
        .set_non_iso_mode(false);
    if let Some(d) = &hw.data {
        let t = &d.timing;
        // `DATA`: both at most 32
        let mut timing = DataBitTiming::new(
            t.prescaler.get() as u8,
            t.seg1.get() as u8,
            t.seg2.get(),
            t.sjw.get(),
        )?;
        if let Some((offset, window)) = d.tdc {
            timing = timing.with_tdc(TransceiverDelayCompensation::new(offset, window)?)?;
        }
        config = config
            .set_data_bit_timing(timing)
            .set_frame_transmit(FrameTransmissionConfig::AllowFdCanAndBRS)
            .set_non_iso_mode(!d.iso);
    }
    let (standard, extended, reject_remote) = with_filters(port, |f| {
        (
            f.non_matching_standard,
            f.non_matching_extended,
            f.reject_remote,
        )
    });
    Ok(config
        .set_automatic_retransmit(!hw.one_shot)
        .set_transmit_pause(hw.tx_pause)
        // off for good: ES0548 2.15.1, a wrong frame can be received with it
        .set_edge_filtering(false)
        .set_protocol_exception_handling(hw.protocol_exception)
        // `recover_after` does it, after the time the host chose
        .set_automatic_bus_off_recovery(false)
        .set_interrupts(EVENTS)
        .set_global_filter(GlobalFilter {
            handle_standard_frames: non_matching(standard),
            handle_extended_frames: non_matching(extended),
            reject_remote_standard_frames: reject_remote,
            reject_remote_extended_frames: reject_remote,
        }))
}

fn non_matching(fifo: Option<u8>) -> NonMatchingFilter {
    match fifo {
        Some(0) => NonMatchingFilter::IntoRxFifo0,
        Some(_) => NonMatchingFilter::IntoRxFifo1,
        None => NonMatchingFilter::Reject,
    }
}

fn action(a: HwAction) -> FilterAction {
    match a {
        HwAction::Reject => FilterAction::Reject,
        HwAction::Fifo { fifo, priority } => match (fifo, priority) {
            (0, false) => FilterAction::StoreInFifo0,
            (_, false) => FilterAction::StoreInFifo1,
            (0, true) => FilterAction::SetPriorityAndStoreInFifo0,
            (_, true) => FilterAction::SetPriorityAndStoreInFifo1,
        },
    }
}

fn matching<I: Copy>(m: HwMatch, id: impl Fn(u32) -> Option<I>) -> Option<FilterMatch<I>> {
    Some(match m {
        HwMatch::Range { from, to } => FilterMatch::Range {
            from: id(from)?,
            to: id(to)?,
        },
        HwMatch::Exact(one) => FilterMatch::Dual(id(one)?, id(one)?),
        HwMatch::Mask { id: value, mask } => FilterMatch::Mask {
            id: id(value)?,
            mask: id(mask)?,
        },
    })
}

fn standard_filter(f: &HwFilter) -> Option<StandardFilter> {
    let id = |raw: u32| StandardId::new(u16::try_from(raw).ok()?);
    Some(StandardFilter {
        matching: matching(f.matching, id)?,
        action: action(f.action),
    })
}

fn extended_filter(f: &HwFilter) -> Option<ExtendedFilter> {
    Some(ExtendedFilter {
        matching: matching(f.matching, ExtendedId::new)?,
        action: action(f.action),
    })
}

/// What a controller says about the bus.
pub struct Snapshot {
    pub state: HwState,
    /// Since the last read.
    pub last_error: Option<ProtocolError>,
    pub last_data_error: Option<ProtocolError>,
    pub activity: ww_can_bus::Activity,
    /// ESI and BRS of the last FD frame received.
    pub fd_frame: Option<(bool, bool)>,
    pub protocol_exception: bool,
    pub tdc_value: u8,
}

/// Reads the error counters of `port`'s controller. That clears its error log, which is kept for `protocol_status`.
fn error_counters(port: Port, reader: &StatusReader) -> ErrorCounters {
    let counters = reader.error_counters();
    ERROR_LOG[port].fetch_add(u32::from(counters.error_logging), Ordering::Relaxed);
    counters
}

/// The error state of `port`'s controller, `None` when it did not start. Unlike [`status`] it leaves the last errors
/// for the next reader.
pub fn error_state(port: Port) -> Option<HwState> {
    let reader = STATUS[port].try_get()?;
    let e = error_counters(port, reader);
    Some(HwState::of_counters(
        reader.is_bus_off(),
        e.transmit,
        e.receive,
        e.receive_error_passive,
    ))
}

/// Reads the status of `port`'s controller, `None` when it did not start.
pub fn status(port: Port) -> Option<Snapshot> {
    let reader = STATUS[port].try_get()?;
    let p = reader.protocol_status();
    let e = error_counters(port, reader);
    Some(Snapshot {
        state: HwState {
            bus_off: p.bus_off,
            passive: p.error_passive,
            warning: p.error_warning,
            tec: e.transmit,
            rec: e.receive,
        },
        last_error: rules::protocol_error(error_code(p.last_error)),
        last_data_error: rules::protocol_error(error_code(p.data_last_error)),
        activity: rules::activity(match p.activity {
            canzone::Activity::Synchronizing => 0,
            canzone::Activity::Idle => 1,
            canzone::Activity::Receiver => 2,
            canzone::Activity::Transmitter => 3,
        }),
        fd_frame: p.received_fd.then_some((p.received_esi, p.received_brs)),
        protocol_exception: p.protocol_exception,
        tdc_value: p.tdc_value,
    })
}

/// Bus errors since the last call, 255 at most as in the register.
pub fn take_error_log(port: Port) -> u8 {
    ERROR_LOG[port].swap(0, Ordering::Relaxed).min(255) as u8
}

/// `PSR.LEC` as the register has it.
fn error_code(code: canzone::LastErrorCode) -> u8 {
    use canzone::LastErrorCode as L;
    match code {
        L::NoError => 0,
        L::Stuff => 1,
        L::Form => 2,
        L::Ack => 3,
        L::Bit1 => 4,
        L::Bit0 => 5,
        L::Crc => 6,
        L::NoChange => 7,
    }
}
