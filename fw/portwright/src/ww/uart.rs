//! `uart[]`: 0 = plug SBU (`src/sbu_uart.rs`), 1 = header IO7/IO8 (`src/uart.rs`) (`ww_uart::Uart`, API-14).

use super::ServerState;
use super::UsbServer;
use crate::sbu_uart::{self, PortError, PortMode};
use crate::{pins, uart};
use embassy_time::Instant;
use portwright_board::pins::Holder;
use portwright_board::vio;
#[cfg(feature = "header-uart")]
use static_cell::StaticCell;
use wire_weaver::prelude::*;
use wire_weaver::shrink_wrap::Error as SwError;
use ww_client_server::stream::{StreamCodec, StreamStatus};
#[cfg(feature = "header-uart")]
use ww_stream::codec::Compressed;
use ww_stream::codec::CountedState;
use ww_stream::tx::Counted;
use ww_stream::{Opened, ResumeError, StreamCursor, StreamHead};
use ww_uart::{RxChunk, UART_CHUNK_MAX};

/// `uart[]` index of the plug UART, on SBU.
const PLUG: usize = 0;
/// `uart[]` index of the header UART.
const HEADER: usize = 1;

/// The IO level of both ports: VIO, fixed at 3.3 V until the firmware drives rev B's DAC (FW-81).
const IO_LEVEL: ww_si::Volt = ww_si::Volt::from_parts(
    ww_si::Prefix::Milli,
    ww_si::ww_numeric::NumericValue::U32(vio::FIXED_MV as u32),
);

/// Received bytes sent per turn of the server task: with the line faster than USB the receive slots never run empty,
/// and requests and the other tasks (`rx_task` first) still get their turn (FW-42).
const RX_BUDGET: usize = 2 * UART_CHUNK_MAX;

/// Indices of `uart[]`: 0 = plug SBU, 1 = header.
pub(super) const COUNT: usize = 2;

/// `uart[1].rx` with its LZ4 encoder (WireWeaver API-55, FW-42): 4096 hash entries (8 KiB) and 12 KiB of history and
/// input, 4 KiB of it kept when the buffer slides. Compresses for hosts that offer LZ4, sends as is to the others.
#[cfg(feature = "header-uart")]
type HeaderRx = Compressed<ww_lz4::Encoder<4096, 12288>>;
/// Set up in place: as a const it would keep its 20 KiB as an initializer in flash.
#[cfg(feature = "header-uart")]
static HEADER_RX: StaticCell<HeaderRx> = StaticCell::new();

/// State of a `uart[].rx`: the header's compressed stream, or a plain one (the plug UART, and the header without
/// its feature, never opened then).
pub(super) enum RxState {
    Plain(Counted),
    #[cfg(feature = "header-uart")]
    Header(&'static mut HeaderRx),
}

impl RxState {
    /// The states of `uart[]`, by index; once only.
    pub(super) fn new() -> [RxState; COUNT] {
        [
            RxState::Plain(Counted::new()),
            #[cfg(feature = "header-uart")]
            RxState::Header(Compressed::init(HEADER_RX.uninit(), |c| {
                ww_lz4::Encoder::init(c, 4096)
            })),
            #[cfg(not(feature = "header-uart"))]
            RxState::Plain(Counted::new()),
        ]
    }
}

impl CountedState for RxState {
    fn counted(&mut self) -> &mut Counted {
        match self {
            RxState::Plain(s) => s,
            #[cfg(feature = "header-uart")]
            RxState::Header(s) => s.counted(),
        }
    }

    fn open_session(&mut self, session: u32, raw: bool) -> (Opened, Option<StreamCodec>) {
        match self {
            RxState::Plain(s) => s.open_session(session, raw),
            #[cfg(feature = "header-uart")]
            RxState::Header(s) => s.open_session(session, raw),
        }
    }

    fn resume_session(
        &mut self,
        cursor: StreamCursor,
        raw: bool,
    ) -> Result<(Opened, Option<StreamCodec>), ResumeError<()>> {
        match self {
            RxState::Plain(s) => s.resume_session(cursor, raw),
            #[cfg(feature = "header-uart")]
            RxState::Header(s) => s.resume_session(cursor, raw),
        }
    }

    fn detach(&mut self) {
        match self {
            RxState::Plain(s) => CountedState::detach(s),
            #[cfg(feature = "header-uart")]
            RxState::Header(s) => s.detach(),
        }
    }

    fn status(&mut self) -> StreamStatus {
        match self {
            RxState::Plain(s) => CountedState::status(s),
            #[cfg(feature = "header-uart")]
            RxState::Header(s) => s.status(),
        }
    }

    fn head(&mut self, units: u64, t: Option<ww_si::Second>) -> Option<StreamHead> {
        match self {
            RxState::Plain(s) => CountedState::head(s, units, t),
            #[cfg(feature = "header-uart")]
            RxState::Header(s) => s.head(units, t),
        }
    }

    fn write_item(
        &mut self,
        buf: &mut [u8],
        item: impl FnOnce(&mut [u8]) -> Result<usize, SwError>,
    ) -> Result<usize, SwError> {
        match self {
            RxState::Plain(s) => s.write_item(buf, item),
            #[cfg(feature = "header-uart")]
            RxState::Header(s) => s.write_item(buf, item),
        }
    }

    fn unsent(&mut self, head: &StreamHead) {
        match self {
            RxState::Plain(s) => CountedState::unsent(s, head),
            #[cfg(feature = "header-uart")]
            RxState::Header(s) => s.unsent(head),
        }
    }
}

impl ServerState {
    pub(super) fn valid_indices_root_uart(&mut self) -> ValidIndices<'_> {
        // without the header UART (feature `header-uart`) its index is gone: nothing reaches its handlers
        ValidIndices::range_u32(
            0..if cfg!(feature = "header-uart") {
                COUNT
            } else {
                HEADER
            } as u32,
        )
    }

    // ww_uart::Uart at uart[]

    pub(super) fn uart_rx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<()> {
        Ready(())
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
        // the generated code checked the index against `valid_indices_root_uart`
        &mut self.uart_rx[(index_chain[0].get().0 as usize).min(COUNT - 1)]
    }

    pub(super) fn credit_uart_tx(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> &mut ww_stream::sink::SinkCredit {
        // the generated code checked the index against `valid_indices_root_uart`
        let i = (index_chain[0].get().0 as usize).min(COUNT - 1);
        &mut self.uart_tx_credit[i]
    }

    pub(super) fn sideband_uart_tx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 1],
        _sideband: ww_client_server::StreamSideband,
    ) -> Option<ww_client_server::StreamSideband> {
        // the sink's sideband carries only the device's credit acks: nothing to answer
        None
    }

    pub(super) fn write_uart_tx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        data: &wire_weaver::shrink_wrap::tail_bytes::TailBytes<'_>,
    ) {
        let written = if index_chain[0].get().0 as usize == PLUG {
            sbu_uart::tx_write(data.0)
        } else {
            uart::tx_write(data.0)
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
        let plug = index_chain[0].get().0 as usize == PLUG;
        let (rx_buffer, tx_buffer) = if plug {
            (sbu_uart::RX_BUF, sbu_uart::TX_BUF)
        } else {
            (uart::RX_BUF, uart::TX_BUF)
        };
        Ready(ww_uart::Capabilities {
            // USART3 runs on PCLK as USART5 does
            min_baud_rate: ww_uart::Baud::base(uart::MIN_BAUD),
            max_baud_rate: ww_uart::Baud::base(uart::MAX_BAUD),
            io_levels: MaxLen::new_unchecked(RefVec::Slice {
                slice: &const { [IO_LEVEL] },
            }),
            io_level_min: None,
            io_level_max: None,
            hw_flow_control: false,
            sw_flow_control: false,
            high_z_mode: plug,
            test_mode: plug,
            back_feed_detector: plug,
            rx_buffer: ww_si::Bytes::new(rx_buffer as u32),
            tx_buffer: ww_si::Bytes::new(tx_buffer as u32),
        })
    }

    pub(super) fn uart_configure(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        config: ww_uart::UartConfig,
    ) -> RpcResult<Result<ww_uart::UartConfig, CommonError<'_>>> {
        let plug = index_chain[0].get().0 as usize == PLUG;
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
            sbu_uart::open(sbu_uart::Port {
                line,
                orientation: crate::swd::orientation(),
                mode,
                prevent_back_feed: config.prevent_back_feed,
            });
        } else {
            uart::configure(line);
        }
        Ready(Ok(ww_uart::UartConfig {
            baud_rate: ww_uart::Baud::base(rate),
            io_level: Some(IO_LEVEL),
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
    ) -> RpcResult<Result<(), CommonError<'_>>> {
        if index_chain[0].get().0 as usize != PLUG {
            return Ready(Err(wrong_state("no test mode on this port")));
        }
        // `Unsupported` is not in the method's error list
        if !matches!(pin, ww_uart::Pin::Tx | ww_uart::Pin::Rx) {
            return Ready(Err(wrong_state("TX and RX only")));
        }
        Ready(sbu_uart::set_pin(pin, is_high).map_err(|e| port_error(e, "test mode only")))
    }

    pub(super) fn uart_send_break(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        duration: ww_si::Second,
    ) -> RpcResult<Result<(), CommonError<'_>>> {
        if index_chain[0].get().0 as usize != PLUG {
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
                reason: MaxLen::new_unchecked("a break of up to 5 s"),
            }));
        };
        Ready(
            sbu_uart::send_break(ms)
                .map_err(|e| port_error(e, "the port is not open in line mode")),
        )
    }

    pub(super) fn uart_tx_pending(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_si::Bytes<u32>> {
        if index_chain[0].get().0 as usize != PLUG {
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
    ) -> RpcResult<Result<ww_uart::MonitorConfig, CommonError<'_>>> {
        // the header has one receive line
        if index_chain[0].get().0 as usize != PLUG {
            return Ready(Err(CommonError::Unsupported));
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
        if sbu_uart::port_open() {
            return Ready(Err(CommonError::InUse {
                by: MaxLen::new_unchecked("uart[0] port"),
            }));
        }
        if let Err(e) = take_plug() {
            return Ready(Err(e));
        }
        sbu_uart::monitor(line);
        Ready(Ok(ww_uart::MonitorConfig {
            baud_rate: ww_uart::Baud::base(rate),
            io_level: Some(IO_LEVEL),
            idle_chars: ww_si::Fixed::new(1),
            ..config
        }))
    }

    pub(super) fn close_uart_monitor(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) {
        if index_chain[0].get().0 as usize == PLUG && sbu_uart::monitoring() {
            // the task stops it and gives SBU back; `sbu.function` follows (`crate::pins`)
            sbu_uart::request_stop();
        }
    }

    pub(super) fn stream_uart_monitor(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> &mut ww_stream::tx::Counted {
        if index_chain[0].get().0 as usize == PLUG {
            &mut self.uart_monitor
        } else {
            &mut self.unopened
        }
    }
}

/// Takes SBU for `uart[0]`: `InUse` while another function has it, or while the monitor runs (for a port).
fn take_plug() -> Result<(), CommonError<'static>> {
    if sbu_uart::monitoring() {
        return Err(CommonError::InUse {
            by: MaxLen::new_unchecked("uart[0] monitor"),
        });
    }
    pins::claim(Holder::SbuUart).map_err(|by| CommonError::InUse {
        by: MaxLen::new_unchecked(portwright_board::pins::holder_name(by)),
    })
}

fn wrong_state(reason: &'static str) -> CommonError<'static> {
    CommonError::WrongState {
        reason: MaxLen::new_unchecked(reason),
    }
}

fn port_error(e: PortError, wrong: &'static str) -> CommonError<'static> {
    match e {
        PortError::WrongState => wrong_state(wrong),
        PortError::NoPower => CommonError::NoPower {
            rail: MaxLen::new_unchecked("plug VBUS"),
        },
        PortError::Unsupported => CommonError::Unsupported,
    }
}

impl ServerState {
    /// The UARTs have something for the host: credit to give back for bytes sent on the line, bytes received.
    /// Called by the server task when [uart::wait_event] completes.
    pub(super) async fn uart_pump(&mut self, server: &mut UsbServer) {
        for (i, done) in [
            (PLUG, sbu_uart::take_tx_done()),
            (HEADER, uart::take_tx_done()),
        ] {
            if done == 0 {
                continue;
            }
            self.uart_tx_credit[i].free(done);
            if server.is_up()
                && let Some(ack) = self.uart_tx_credit[i].take_ack()
            {
                let mut out = server.sink();
                let r = super::server_impl::stream_data_ser()
                    .uart(i as u32)
                    .tx_sideband_send(ack, &mut out)
                    .await;
                if r.is_err() {
                    cnt::cnt!(uart_ack_errors: u32);
                }
            }
        }
        let mut budget = RX_BUDGET;
        for (i, chunk, release) in [
            (
                PLUG,
                sbu_uart::rx_chunk as fn() -> _,
                sbu_uart::rx_release as fn(),
            ),
            (HEADER, uart::rx_chunk, uart::rx_release),
        ] {
            while let Some(slot) = chunk() {
                if budget == 0 {
                    // more may be waiting: come back after the requests and the other tasks had their turn
                    uart::wake();
                    embassy_futures::yield_now().await;
                    return;
                }
                budget = budget.saturating_sub(slot.bytes().len());
                self.send_chunk(server, i, slot).await;
                release();
            }
        }
    }

    /// Sends one received chunk of `uart[i]`: on its `rx`, or on `monitor` for a tagged one of the plug.
    async fn send_chunk(&mut self, server: &mut UsbServer, i: usize, slot: &uart::RxSlot) {
        let bytes = slot.bytes();
        let n = bytes.len() as u64;
        // no host (or the link is down): the send counts the bytes as lost, the host sees how many it missed
        let chunk = RxChunk {
            // the DMA ring is read in turns, not when the last byte arrived: no time of its own
            end: None,
            flags: slot.rx_flags(),
            bytes: MaxLen::new_unchecked(RefVec::new_bytes(bytes)),
        };
        let first = Some(ww_si::Second::micro(Instant::now().as_micros() as u32));
        let mut out = server.sink();
        let line = match slot.tag {
            sbu_uart::TAG_LINE_A => Some(ww_uart::MonitorLine::A),
            sbu_uart::TAG_LINE_B => Some(ww_uart::MonitorLine::B),
            _ => None,
        };
        let r = if let Some(line) = line {
            if slot.lost > 0 {
                self.uart_monitor.lost(u64::from(slot.lost));
            }
            super::server_impl::stream_data_ser()
                .uart(i as u32)
                .monitor_send(
                    &mut self.uart_monitor,
                    &ww_uart::MonitorChunk { line, chunk },
                    n,
                    first,
                    &mut out,
                )
                .await
        } else {
            if slot.lost > 0 {
                self.uart_rx[i].counted().lost(u64::from(slot.lost));
            }
            super::server_impl::stream_data_ser()
                .uart(i as u32)
                .rx_send(&mut self.uart_rx[i], &chunk, n, first, &mut out)
                .await
        };
        if r.is_err() {
            cnt::cnt!(uart_rx_send_errors: u32);
        }
    }
}

/// The USART setting for `config` and the rate it runs at, `None` for what the port can't do: a rate outside
/// `MIN_BAUD..=MAX_BAUD`, 9 data bits (the pipes carry bytes) or fewer than 7, flow control, an IO level other than
/// 3.3 V. Only the plug UART (`plug`) has the high-Z and test modes and the back-feed guard.
fn line_config(config: &ww_uart::UartConfig, plug: bool) -> Option<(uart::LineConfig, u32)> {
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
        ) != Some(u32::from(vio::FIXED_MV))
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
