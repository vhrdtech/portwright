//! What both `uart[]` received on its way to the host: the firmware's pool of slots (`portwright_board::rx_pool`, FW-42),
//! so a host that does not read loses bytes at the same fill as on a dongle.

use super::server::{MockServer, UART_TX_BUF, api_impl};
use portwright_board::rx_pool::{CHUNK_MAX, NoRoom, Port, RX_SLOTS, RxPool, RxSlot, Stream, Take};
use wire_weaver::prelude::*;
use ww_si::Second;
use ww_stream::tx::Counted;

/// Received bytes that wait for the host.
pub(crate) struct RxQueue {
    pool: RxPool<RX_SLOTS>,
    slots: Box<[RxSlot; RX_SLOTS]>,
    /// Bytes that found no slot since the last one filled, by [Port].
    lost: [u32; 2],
}

/// [RxSlot::tag]: for `rx`.
const TO_RX: u8 = 1;
/// [RxSlot::tag]: for `uart[0].monitor`.
const TO_MONITOR: u8 = 2;
/// [RxSlot::tag]: of the monitor's line B.
const LINE_B: u8 = 4;

impl RxQueue {
    pub(crate) fn new() -> Self {
        RxQueue {
            pool: RxPool::new(),
            slots: Box::new([RxSlot::EMPTY; RX_SLOTS]),
            lost: [0; 2],
        }
    }

    /// Puts up to one chunk of `bytes` into a slot. `false`: no host listens to the port.
    fn put(&mut self, stream: Stream, tag: u8, bytes: &[u8]) -> bool {
        let port = stream.port();
        let lost = &mut self.lost[port as usize];
        if *lost == 0
            && let Some(slot) = self.pool.newest(stream)
            && self.slots[slot as usize].takes(tag, bytes.len())
        {
            count_unfit(self.slots[slot as usize].push(bytes), lost, bytes);
            return true;
        }
        match self.pool.take(stream, lost) {
            Take::Slot(slot) => {
                self.slots[slot as usize].start(tag, 0, core::mem::take(lost));
                count_unfit(self.slots[slot as usize].push(bytes), lost, bytes);
                self.pool.fill(port, slot);
            }
            Take::Full => *lost = lost.saturating_add(bytes.len() as u32),
            Take::Closed => return false,
        }
        true
    }
}

/// Bytes that did not fit their slot are lost before the next one.
fn count_unfit(pushed: Result<(), NoRoom>, lost: &mut u32, bytes: &[u8]) {
    if pushed.is_err() {
        *lost = lost.saturating_add(bytes.len() as u32);
    }
}

impl MockServer {
    /// Tells the pool which streams a host has open.
    fn rx_streams(&mut self) {
        for (stream, open) in [
            (Stream::PlugRx, self.plug_rx.is_attached()),
            (Stream::PlugMonitor, self.plug_monitor.is_attached()),
            (Stream::HeaderRx, self.uart_rx.is_attached()),
        ] {
            if open {
                self.rx_queue.pool.open(stream);
            } else {
                self.rx_queue.pool.close(stream);
            }
        }
    }

    /// `uart[].capabilities`: `(rx_buffer, tx_buffer)` of `port`, as the firmware answers.
    pub(crate) fn uart_buffers(&mut self, port: Port) -> (u32, u32) {
        self.rx_streams();
        (
            (self.rx_queue.pool.limit(port) * CHUNK_MAX) as u32,
            UART_TX_BUF,
        )
    }

    /// `bytes` from the line of `uart[1]`.
    pub(crate) async fn header_received(&mut self, bytes: &[u8], out: &mut impl EventOut) {
        self.received(Stream::HeaderRx, TO_RX, bytes, out).await;
    }

    /// `bytes` of `line` of the plug, for `uart[0].rx`, `uart[0].monitor` or both.
    pub(crate) async fn plug_received(
        &mut self,
        line: ww_uart::MonitorLine,
        rx: bool,
        monitor: bool,
        bytes: &[u8],
        out: &mut impl EventOut,
    ) {
        let mut tag = 0;
        if rx {
            tag |= TO_RX;
        }
        if monitor {
            tag |= TO_MONITOR;
        }
        if line == ww_uart::MonitorLine::B {
            tag |= LINE_B;
        }
        let stream = match (rx, monitor) {
            (true, _) => Stream::PlugRx,
            (false, true) => Stream::PlugMonitor,
            (false, false) => return,
        };
        self.received(stream, tag, bytes, out).await;
    }

    async fn received(&mut self, stream: Stream, tag: u8, bytes: &[u8], out: &mut impl EventOut) {
        self.rx_streams();
        for chunk in bytes.chunks(CHUNK_MAX) {
            if self.rx_queue.put(stream, tag, chunk) {
                self.send_received(out).await;
                continue;
            }
            // without a host there is no head, only the count
            let n = chunk.len() as u64;
            if stream == Stream::HeaderRx {
                _ = self.uart_rx.head(n, None);
            } else {
                for (to, state) in [
                    (TO_RX, &mut self.plug_rx),
                    (TO_MONITOR, &mut self.plug_monitor),
                ] {
                    if tag & to != 0 {
                        _ = state.head(n, None);
                    }
                }
            }
        }
    }

    /// Sends what waits, both ports in turn, unless the host does not read
    /// ([`uart_host_reads`](super::MockState::uart_host_reads)).
    pub(crate) async fn send_received(&mut self, out: &mut impl EventOut) {
        while self.state.uart_host_reads
            && let Some((port, slot)) = self.rx_queue.pool.oldest()
        {
            let slot = &self.rx_queue.slots[slot as usize];
            let (bytes, lost) = (slot.bytes(), u64::from(slot.lost));
            let n = bytes.len() as u64;
            let chunk = || ww_uart::RxChunk {
                end: None,
                flags: slot.rx_flags(),
                bytes: MaxLen::new_unchecked(RefVec::new_bytes(bytes)),
            };
            let count_lost = |state: &mut Counted| {
                if lost > 0 {
                    state.lost(lost);
                }
            };
            if slot.tag & TO_RX != 0 {
                let (state, t) = match port {
                    Port::Plug => (&mut self.plug_rx, Some(Second::micro(self.clock_us))),
                    Port::Header => (&mut self.uart_rx, None),
                };
                count_lost(state);
                _ = api_impl::stream_data_ser()
                    .uart(port as u32)
                    .rx_send(state, &chunk(), n, t, out)
                    .await;
            }
            if slot.tag & TO_MONITOR != 0 {
                let item = ww_uart::MonitorChunk {
                    line: if slot.tag & LINE_B != 0 {
                        ww_uart::MonitorLine::B
                    } else {
                        ww_uart::MonitorLine::A
                    },
                    chunk: chunk(),
                };
                count_lost(&mut self.plug_monitor);
                let t = Some(Second::micro(self.clock_us));
                _ = api_impl::stream_data_ser()
                    .uart(0)
                    .monitor_send(&mut self.plug_monitor, &item, n, t, out)
                    .await;
            }
            self.rx_queue.pool.release(port);
        }
    }
}
