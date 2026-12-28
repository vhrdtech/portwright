//! `uart[]`: 0 = plug SBU (`src/sbu_uart.rs`), 1 = header H1 / H2 (`src/uart.rs`) (`ww_uart::Uart`, API-14).

use super::clients::{Servers, in_use_by_other, open_answer, owner_or_usb};
use super::{Context, ServerState};
use crate::rx_pool::{self, Port, RxSlot, Stream};
use crate::sbu_uart::{self, PortError, PortMode};
use crate::{pins, sbu_path, uart, vio};
use core::cell::Cell;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::Instant;
use portwright_api::{Cause, UartOwner};
use portwright_board::pins::Holder;
use static_cell::StaticCell;
use wire_weaver::prelude::*;
use wire_weaver::shrink_wrap::Error as SwError;
use ww_client_server::stream::{StreamCodec, StreamStatus};
use ww_stream::codec::Compressed;
use ww_stream::codec::CountedState;
use ww_stream::tx::Counted;
use ww_stream::{Opened, ResumeError, StreamCursor, StreamHead};
use ww_uart::RxChunk;

/// The IO level of both ports: VIO, 0 V while it is off (FW-81).
pub(super) fn io_level() -> ww_si::Volt {
    ww_si::Volt::milli(vio::line_mv())
}

/// Received bytes sent per turn of the server task: with the line faster than USB the receive slots never run empty,
/// and requests and the other tasks (`rx_task` first) still get their turn (FW-42).
const RX_BUDGET: usize = 2 * rx_pool::CHUNK_MAX;

/// The one LZ4 encoder of both UARTs with the stream it is for (WireWeaver API-55, FW-42): 1024 hash entries (2 KiB)
/// and 4 KiB of history and input, half of it kept when the buffer slides. The captures of `replay/` shrink 2.8 to
/// 4.0 times; the fastest line needs 1.2.
type Lz4 = Compressed<ww_lz4::Encoder<1024, 4096>>;
/// Set up in place: as a const it would keep its 6 KiB as an initializer in flash.
static LZ4: StaticCell<Lz4> = StaticCell::new();
/// The encoder while no stream has it.
static LZ4_FREE: Mutex<CriticalSectionRawMutex, Cell<Option<&'static mut Lz4>>> =
    Mutex::new(Cell::new(None));

/// State of a stream of received bytes, a `uart[].rx` or `uart[0].monitor`. Its port gets slots of the pool
/// (`src/rx_pool.rs`) while a host has it open. The stream whose host opens or resumes it first and takes LZ4 gets the
/// encoder until it closes; the others go plain, which each open and resume tells the host.
pub(super) struct RxState {
    /// `None`: what a client gets that may not have the stream, never open.
    stream: Option<Stream>,
    /// Positions and sessions, while the stream does not have the encoder.
    plain: Counted,
    lz4: Option<&'static mut Lz4>,
}

impl RxState {
    pub(super) const fn new(stream: Option<Stream>) -> Self {
        RxState {
            stream,
            plain: Counted::new(),
            lz4: None,
        }
    }

    /// Sets up the encoder; once only.
    pub(super) fn init_lz4() {
        let lz4 = Compressed::init(LZ4.uninit(), |c| ww_lz4::Encoder::init(c, 2048));
        LZ4_FREE.lock(|free| free.set(Some(lz4)));
    }

    /// Takes the encoder if it is free.
    fn take_lz4(&mut self) {
        if self.lz4.is_none() && self.stream.is_some() {
            self.lz4 = LZ4_FREE.lock(|free| free.take());
            if let Some(lz4) = &mut self.lz4 {
                lz4.stream = core::mem::replace(&mut self.plain, Counted::new());
            }
        }
    }

    /// Gives the encoder back if the stream has it.
    fn free_lz4(&mut self) {
        if let Some(lz4) = self.lz4.take() {
            self.plain = core::mem::replace(&mut lz4.stream, Counted::new());
            LZ4_FREE.lock(|free| free.set(Some(lz4)));
        }
    }

    /// Counts what the port received while it was closed: into the position a host reads or resumes at.
    fn count_missed(&mut self) {
        if let Some(stream) = self.stream
            && !self.counted().is_attached()
        {
            let missed = rx_pool::take_missed(stream);
            if missed > 0 {
                // without a host there is no head, only the count
                _ = self.counted().head(u64::from(missed), None);
            }
        }
    }
}

impl CountedState for RxState {
    fn counted(&mut self) -> &mut Counted {
        match &mut self.lz4 {
            Some(lz4) => lz4.counted(),
            None => &mut self.plain,
        }
    }

    fn open_session(&mut self, session: u32, raw: bool) -> (Opened, Option<StreamCodec>) {
        self.count_missed();
        if raw {
            self.free_lz4();
        } else {
            self.take_lz4();
        }
        if let Some(stream) = self.stream {
            rx_pool::open(stream);
        }
        match &mut self.lz4 {
            Some(lz4) => lz4.open_session(session, raw),
            None => self.plain.open_session(session, raw),
        }
    }

    fn resume_session(
        &mut self,
        cursor: StreamCursor,
        raw: bool,
    ) -> Result<(Opened, Option<StreamCodec>), ResumeError<()>> {
        self.count_missed();
        if raw {
            self.free_lz4();
        } else {
            self.take_lz4();
        }
        let opened = match &mut self.lz4 {
            Some(lz4) => lz4.resume_session(cursor, raw),
            None => self.plain.resume_session(cursor, raw),
        };
        if opened.is_err() {
            // no session: the stream stays closed
            self.free_lz4();
        } else if let Some(stream) = self.stream {
            rx_pool::open(stream);
        }
        opened
    }

    fn detach(&mut self) {
        self.counted().detach();
        self.free_lz4();
        if let Some(stream) = self.stream {
            rx_pool::close(stream);
        }
    }

    fn status(&mut self) -> StreamStatus {
        self.count_missed();
        self.counted().status()
    }

    fn head(&mut self, units: u64, t: Option<ww_si::Second>) -> Option<StreamHead> {
        match &mut self.lz4 {
            Some(lz4) => lz4.head(units, t),
            None => self.plain.head(units, t),
        }
    }

    fn write_item(
        &mut self,
        buf: &mut [u8],
        item: impl FnOnce(&mut [u8]) -> Result<usize, SwError>,
    ) -> Result<usize, SwError> {
        match &mut self.lz4 {
            Some(lz4) => lz4.write_item(buf, item),
            None => item(buf),
        }
    }

    fn unsent(&mut self, head: &StreamHead) {
        match &mut self.lz4 {
            Some(lz4) => lz4.unsent(head),
            None => self.plain.unsent(head),
        }
    }
}

impl ServerState {
    pub(super) fn valid_indices_root_uart(&mut self) -> ValidIndices<'_> {
        // without the header UART (feature `header-uart`) its index is gone: nothing reaches its handlers
        let last = if cfg!(feature = "header-uart") {
            Port::Header
        } else {
            Port::Plug
        };
        ValidIndices::range_u32(0..last.index() + 1)
    }

    // ww_uart::Uart at uart[]

    pub(super) fn uart_rx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        let Some(port) = port(index_chain) else {
            return Ready(Err(CommonError::Unsupported));
        };
        open_answer(self.owners.uart_rx[port].allows(self.active))
    }

    pub(super) fn close_uart_rx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 1],
    ) {
    }

    pub(super) fn stream_uart_rx(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> &mut RxState {
        match port(index_chain) {
            Some(port) if self.owners.uart_rx[port].allows(self.active) => &mut self.uart_rx[port],
            _ => &mut self.rx_refused,
        }
    }

    pub(super) fn credit_uart_tx(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> &mut ww_stream::sink::SinkCredit {
        match port(index_chain) {
            Some(port) if self.owners.uart_tx[port].allows(self.active) => {
                &mut self.uart_tx_credit[port]
            }
            _ => &mut self.tx_refused,
        }
    }

    pub(super) fn sideband_uart_tx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        sideband: ww_client_server::StreamSideband,
    ) -> Option<ww_client_server::StreamSideband> {
        // An open has no handler to refuse it: a client that opens the port another one writes to is told `Close`,
        // and its open is answered with a capacity of 0. Else the sink's sideband carries only the device's credit
        // acks: nothing to answer.
        let refused =
            port(index_chain).is_none_or(|port| !self.owners.uart_tx[port].allows(self.active));
        (refused && matches!(sideband, ww_client_server::StreamSideband::Open)).then(|| {
            cnt::cnt!(uart_tx_refused: u32);
            ww_client_server::StreamSideband::Close
        })
    }

    pub(super) fn write_uart_tx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        data: &wire_weaver::shrink_wrap::tail_bytes::TailBytes<'_>,
    ) {
        let written = match port(index_chain) {
            Some(Port::Plug) => sbu_uart::tx_write(data.0),
            Some(Port::Header) => uart::tx_write(data.0),
            None => 0,
        };
        if written < data.0.len() {
            // the host kept to its credit, the pipe holds all of it
            cnt::cnt!(uart_tx_overruns: u32, warn);
        }
    }

    pub(super) fn uart_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_uart::Capabilities<'_>> {
        let Some(port) = port(index_chain) else {
            return Unimplemented.into();
        };
        let plug = port == Port::Plug;
        self.uart_levels = [io_level()];
        Ready(ww_uart::Capabilities {
            // USART3 runs on PCLK as USART5 does
            min_baud_rate: ww_uart::Baud::base(uart::MIN_BAUD),
            max_baud_rate: ww_uart::Baud::base(uart::MAX_BAUD),
            io_levels: MaxLen::new_unchecked(RefVec::Slice {
                slice: &self.uart_levels,
            }),
            io_level_min: None,
            io_level_max: None,
            hw_flow_control: false,
            sw_flow_control: false,
            high_z_mode: plug,
            test_mode: plug,
            back_feed_detector: plug,
            rx_buffer: ww_si::Bytes::new(rx_pool::capacity(port) as u32),
            tx_buffer: ww_si::Bytes::new(uart::TX_BUF as u32),
        })
    }

    pub(super) fn uart_configure(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        config: ww_uart::UartConfig,
    ) -> RpcResult<Result<ww_uart::UartConfig, CommonError<'_, Cause>>> {
        let Some(port) = port(index_chain) else {
            return Ready(Err(CommonError::Unsupported));
        };
        let plug = port == Port::Plug;
        let Some((line, rate)) = line_config(&config, plug) else {
            return Ready(Err(CommonError::Unsupported));
        };
        if plug {
            let mode = match config.mode {
                ww_uart::Mode::HighZ => PortMode::HighZ,
                ww_uart::Mode::Test => PortMode::Test,
                // the others are refused by `line_config`
                _ => PortMode::Line,
            };
            if let Err(e) = take_plug() {
                return Ready(Err(e));
            }
            sbu_uart::open(
                UartOwner::WireWeaver,
                sbu_uart::Port {
                    line,
                    orientation: crate::swd::orientation(),
                    mode,
                    prevent_back_feed: config.prevent_back_feed,
                },
            );
        } else {
            uart::configure(line);
        }
        Ready(Ok(ww_uart::UartConfig {
            baud_rate: ww_uart::Baud::base(rate),
            io_level: Some(io_level()),
            // the receiver's IDLE flag: one character time
            idle_chars: ww_si::Fixed::new(1),
            ..config
        }))
    }

    pub(super) fn uart_set_pin_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        pin: ww_uart::Pin,
        is_high: bool,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        if port(index_chain) != Some(Port::Plug) {
            return Ready(Err(wrong_state(Cause::NoTestModeOnPort)));
        }
        // `Unsupported` is not in the method's error list
        if !matches!(pin, ww_uart::Pin::Tx | ww_uart::Pin::Rx) {
            return Ready(Err(wrong_state(Cause::TxRxOnly)));
        }
        if let Err(e) = check_port() {
            return Ready(Err(e));
        }
        Ready(sbu_uart::set_pin(pin, is_high).map_err(|e| port_error(e, Cause::TestModeOnly)))
    }

    pub(super) fn uart_send_break(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        duration: ww_si::Second,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        if port(index_chain) != Some(Port::Plug) {
            return Unimplemented.into();
        }
        let ms = duration
            .to_in::<u32>(
                ww_si::Prefix::Milli,
                ww_si::Rounding::Ceil,
                ww_si::Overflow::Checked,
            )
            .filter(|ms| *ms <= portwright_board::sbu::BREAK_MS_MAX);
        let Some(ms) = ms else {
            return Ready(Err(CommonError::Refused {
                reason: Detail::Typed(Cause::BreakUpTo5s),
            }));
        };
        if let Err(e) = check_port() {
            return Ready(Err(e));
        }
        Ready(sbu_uart::send_break(ms).map_err(|e| port_error(e, Cause::PortNotLineMode)))
    }

    pub(super) fn uart_tx_pending(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_si::Bytes<u32>> {
        if port(index_chain) != Some(Port::Plug) {
            return Unimplemented.into();
        }
        Ready(ww_si::Bytes::new(sbu_uart::tx_pending()))
    }

    // optional, can be left out with omit = ["uart.monitor"]
    pub(super) fn uart_monitor(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        config: ww_uart::MonitorConfig,
    ) -> RpcResult<Result<ww_uart::MonitorConfig, CommonError<'_, Cause>>> {
        // the header has one receive line
        if port(index_chain) != Some(Port::Plug) {
            return Ready(Err(CommonError::Unsupported));
        }
        if !self.owners.uart_monitor.allows(self.active) {
            return Ready(Err(in_use_by_other()));
        }
        let asked = ww_uart::UartConfig {
            baud_rate: config.baud_rate,
            data_bits: config.data_bits,
            parity: config.parity,
            stop_bits: config.stop_bits,
            mode: ww_uart::Mode::Asynchronous,
            prevent_back_feed: true,
            io_level: config.io_level,
            idle_chars: config.idle_chars,
        };
        let Some((line, rate)) = line_config(&asked, true) else {
            return Ready(Err(CommonError::Unsupported));
        };
        #[cfg(feature = "acm")]
        if sbu_uart::port_open() && sbu_uart::owner() == UartOwner::Acm {
            // the serial port's line stays: the monitor follows it
            sbu_uart::set_tap(true);
            return Ready(Ok(self.acm_monitor_config()));
        }
        if sbu_uart::port_open() {
            return Ready(Err(CommonError::InUse {
                by: Detail::Typed(Cause::UartPort),
            }));
        }
        if let Err(e) = take_plug() {
            return Ready(Err(e));
        }
        sbu_uart::monitor(line);
        Ready(Ok(ww_uart::MonitorConfig {
            baud_rate: ww_uart::Baud::base(rate),
            io_level: Some(io_level()),
            idle_chars: ww_si::Fixed::new(1),
            ..config
        }))
    }

    pub(super) fn close_uart_monitor(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) {
        if port(index_chain) == Some(Port::Plug) && self.owners.uart_monitor.allows(self.active) {
            sbu_uart::set_tap(false);
            if sbu_uart::monitoring() {
                // the task stops it and gives SBU back; `sbu.function` follows (`crate::pins`)
                sbu_uart::request_stop();
            }
        }
    }

    pub(super) fn stream_uart_monitor(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> &mut RxState {
        if port(index_chain) == Some(Port::Plug) && self.owners.uart_monitor.allows(self.active) {
            &mut self.uart_monitor
        } else {
            &mut self.rx_refused
        }
    }
}

/// The port a request is for. The generated code refused every other index before
/// (`valid_indices_root_uart`), so `None` answers a host that can't be there.
fn port(index_chain: [ww_client_server::ResourceIndex; 1]) -> Option<Port> {
    Port::from_index(index_chain[0].get().0)
}

/// Refuses while the serial port has `uart[0]`.
fn check_owner() -> Result<(), CommonError<'static, Cause>> {
    if sbu_uart::owner() == UartOwner::Acm {
        return Err(CommonError::InUse {
            by: Detail::Typed(Cause::UartAcm),
        });
    }
    Ok(())
}

/// Refuses a request to the open port while the serial port has it or its lines have no supply.
fn check_port() -> Result<(), CommonError<'static, Cause>> {
    check_owner()?;
    if sbu_uart::port_open() {
        sbu_path::check_supplies()?;
    }
    Ok(())
}

/// Takes SBU for `uart[0]`: `InUse` while another function or the serial port has it, or while the monitor runs (for a
/// port).
fn take_plug() -> Result<(), CommonError<'static, Cause>> {
    check_owner()?;
    if sbu_uart::monitoring() {
        return Err(CommonError::InUse {
            by: Detail::Typed(Cause::UartMonitor),
        });
    }
    sbu_path::check_supplies()?;
    pins::claim(Holder::SbuUart).map_err(super::debug::common_error)
}

fn wrong_state(reason: Cause) -> CommonError<'static, Cause> {
    CommonError::WrongState {
        reason: Detail::Typed(reason),
    }
}

fn port_error(e: PortError, wrong: Cause) -> CommonError<'static, Cause> {
    match e {
        PortError::WrongState => wrong_state(wrong),
        PortError::NoPower => CommonError::NoPower {
            rail: Detail::Typed(Cause::PlugVbus),
        },
        PortError::TargetLevel => wrong_state(Cause::TargetLevel),
        PortError::Unsupported => CommonError::Unsupported,
    }
}

impl ServerState {
    /// The UARTs have something for the host: credit to give back for bytes sent on the line, bytes received.
    /// Called by the server task when [uart::wait_event] completes.
    pub(super) async fn uart_pump(&mut self, servers: &mut Servers) {
        for (port, done) in [
            (Port::Plug, sbu_uart::take_tx_done()),
            (Port::Header, uart::take_tx_done()),
        ] {
            if done == 0 {
                continue;
            }
            self.uart_tx_credit[port].free(done);
            let client = owner_or_usb(&self.owners.uart_tx[port]);
            if servers.is_up(client)
                && let Some(ack) = self.uart_tx_credit[port].take_ack()
            {
                let stream = super::server_impl::stream_data_ser().uart(port.index());
                let mut ser = |buf: &mut [u8]| Ok(stream.tx_sideband(ack, buf)?.len());
                if servers.send_event(client, None, &mut ser).await.is_err() {
                    cnt::cnt!(uart_ack_errors: u32);
                }
            }
        }
        let mut budget = RX_BUDGET;
        while budget > 0 {
            let Some((port, slot)) = rx_pool::next() else {
                return;
            };
            budget = budget.saturating_sub(slot.bytes().len());
            self.send_chunk(servers, port, slot).await;
            rx_pool::release(port);
        }
        // more may be waiting: come back after the requests and the other tasks had their turn
        uart::wake();
        embassy_futures::yield_now().await;
    }

    /// Sends one chunk of `uart[]`: on its `rx`, on `monitor` for one of a monitor line, and on both while the
    /// monitor follows the serial port.
    async fn send_chunk(&mut self, servers: &mut Servers, port: Port, slot: &RxSlot) {
        use sbu_uart::{TAG_LINE_A, TAG_LINE_B, TAG_RX_B};
        use ww_uart::MonitorLine;
        // the header's slots carry no tag
        let (rx, line) = match slot.tag {
            TAG_LINE_A => (false, MonitorLine::A),
            TAG_LINE_B => (false, MonitorLine::B),
            TAG_RX_B => (true, MonitorLine::B),
            _ => (true, MonitorLine::A),
        };
        if rx {
            self.send_rx(servers, port, slot).await;
        }
        if !rx || (port == Port::Plug && sbu_uart::tapped()) {
            self.send_monitor(servers, line, slot).await;
        }
    }

    async fn send_rx(&mut self, servers: &mut Servers, port: Port, slot: &RxSlot) {
        if slot.lost > 0 {
            self.uart_rx[port].counted().lost(u64::from(slot.lost));
        }
        let mut out = servers.out(owner_or_usb(&self.owners.uart_rx[port]));
        let r = super::server_impl::stream_data_ser()
            .uart(port.index())
            .rx_send(
                &mut self.uart_rx[port],
                &rx_item(slot),
                slot.bytes().len() as u64,
                now(),
                &mut out,
            )
            .await;
        if r.is_err() {
            cnt::cnt!(uart_rx_send_errors: u32);
        }
    }

    async fn send_monitor(
        &mut self,
        servers: &mut Servers,
        line: ww_uart::MonitorLine,
        slot: &RxSlot,
    ) {
        if slot.lost > 0 {
            self.uart_monitor.counted().lost(u64::from(slot.lost));
        }
        let mut out = servers.out(owner_or_usb(&self.owners.uart_monitor));
        let r = super::server_impl::stream_data_ser()
            .uart(Port::Plug.index())
            .monitor_send(
                &mut self.uart_monitor,
                &ww_uart::MonitorChunk {
                    line,
                    chunk: rx_item(slot),
                },
                slot.bytes().len() as u64,
                now(),
                &mut out,
            )
            .await;
        if r.is_err() {
            cnt::cnt!(uart_rx_send_errors: u32);
        }
    }
}

/// The bytes and errors of `slot` for the host. Without a host (or with the link down) the send counts the bytes as
/// lost, and the host sees how many it missed.
fn rx_item(slot: &RxSlot) -> RxChunk<'_> {
    RxChunk {
        // the DMA ring is read in turns, not when the last byte arrived: no time of its own
        end: None,
        flags: slot.rx_flags(),
        bytes: MaxLen::new_unchecked(RefVec::new_bytes(slot.bytes())),
    }
}

fn now() -> Option<ww_si::Second> {
    Some(ww_si::Second::micro(Instant::now().as_micros() as u32))
}

/// The USART setting for `config` and the rate it runs at, `None` for what the port can't do: a rate outside
/// `MIN_BAUD..=MAX_BAUD`, 9 data bits (the pipes carry bytes) or fewer than 7, flow control, an IO level other than
/// VIO's. Only the plug UART (`plug`) has the high-Z and test modes and the back-feed guard.
pub(super) fn line_config(
    config: &ww_uart::UartConfig,
    plug: bool,
) -> Option<(uart::LineConfig, u32)> {
    use embassy_stm32::usart;
    use ww_uart::{DataBits, Mode, Parity, StopBits};
    let baud = config.baud_rate.to_in::<u32>(
        ww_si::Prefix::Unit,
        ww_si::Rounding::Truncate,
        ww_si::Overflow::Checked,
    )?;
    let rate = uart::rate_for(baud)?;
    let mode_ok = match config.mode {
        Mode::Asynchronous => true,
        Mode::HighZ | Mode::Test => plug,
        _ => false,
    };
    if !mode_ok || (config.prevent_back_feed && !plug) {
        return None;
    }
    if let Some(level) = &config.io_level
        && level.to_in::<u32>(
            ww_si::Prefix::Milli,
            ww_si::Rounding::Truncate,
            ww_si::Overflow::Checked,
        ) != Some(u32::from(vio::line_mv()))
    {
        return None;
    }
    let mut line = usart::Config::default();
    line.baudrate = baud;
    line.data_bits = match config.data_bits {
        DataBits::Eight => usart::DataBits::DataBits8,
        DataBits::Seven => usart::DataBits::DataBits7,
        _ => return None,
    };
    line.parity = match config.parity {
        Parity::None => usart::Parity::ParityNone,
        Parity::Even => usart::Parity::ParityEven,
        Parity::Odd => usart::Parity::ParityOdd,
        _ => return None,
    };
    line.stop_bits = match config.stop_bits {
        StopBits::Stop1 => usart::StopBits::STOP1,
        StopBits::Stop2 => usart::StopBits::STOP2,
    };
    Some((line, rate))
}
