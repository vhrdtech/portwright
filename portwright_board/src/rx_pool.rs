//! The slots received UART bytes wait in for the host, one pool for both ports (FW-42), and who may take one.
//!
//! - A port has slots only while a host has one of its [`Stream`]s open. Alone it may take all `N`.
//! - While both ports are open each may hold `N / 2`, so neither takes the other's half.
//! - A port that opens while the other holds more gets its half as the other's slots drain: the other takes no new
//!   slot until it is below its half. Nothing received is thrown away for it.
//!
//! [`RxPool`] is only the rule and the order of the slots, by index. The firmware (`fw/portwright/src/rx_pool.rs`) and
//! the mock dongle keep the [`RxSlot`]s.

use crate::per_port::PerPort;

/// `ww_uart`'s limit as a buffer length: data bytes of one chunk received.
pub const CHUNK_MAX: usize = ww_uart::UART_CHUNK_MAX.get() as usize;
/// Slots of the pool.
pub const RX_SLOTS: usize = 16;

/// More bytes than an [`RxSlot`] has room for: none of them went in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NoRoom;

/// Received bytes, up to one chunk, and how many were lost on the way just before them.
///
/// Not a `heapless::Vec`: the receive tasks read from the DMA ring right into [`RxSlot::rest`], and without `unsafe` a
/// `Vec` takes only bytes that are somewhere else already. `len` is never above [`CHUNK_MAX`].
pub struct RxSlot {
    /// Bytes lost before these: received while the port got no slot.
    pub lost: u32,
    len: u16,
    /// What the bytes came from, the producer's own code (`fw/portwright/src/sbu_uart.rs`: `rx` or a monitor line).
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
    /// A slot without bytes.
    pub const EMPTY: RxSlot = RxSlot {
        lost: 0,
        len: 0,
        tag: 0,
        flags: 0,
        data: [0; CHUNK_MAX],
    };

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

    /// Empties the slot for bytes of `tag` with `flags`, `lost` bytes before them.
    pub fn start(&mut self, tag: u8, flags: u8, lost: u32) {
        self.lost = lost;
        self.len = 0;
        self.tag = tag;
        self.flags = flags;
    }

    /// Whether `n` more bytes of `tag` without a line error may go into the slot.
    pub fn takes(&self, tag: u8, n: usize) -> bool {
        self.tag == tag && self.flags == 0 && self.len as usize + n <= CHUNK_MAX
    }

    /// The part of the slot without bytes yet, for [RxSlot::extend].
    pub fn rest(&mut self) -> &mut [u8] {
        &mut self.data[self.len as usize..]
    }

    /// The first `n` bytes of [RxSlot::rest] were filled.
    pub fn extend(&mut self, n: usize) -> Result<(), NoRoom> {
        if n > CHUNK_MAX - usize::from(self.len) {
            return Err(NoRoom);
        }
        self.len += n as u16;
        Ok(())
    }

    /// Adds all of `bytes`, or nothing.
    pub fn push(&mut self, bytes: &[u8]) -> Result<(), NoRoom> {
        let Some((to, _)) = self.rest().split_at_mut_checked(bytes.len()) else {
            return Err(NoRoom);
        };
        to.copy_from_slice(bytes);
        self.extend(bytes.len())
    }
}

/// A UART of `uart[]`.
pub use crate::per_port::Port;

/// A stream of received bytes a host can open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Stream {
    /// `uart[0].rx`
    PlugRx = 0,
    /// `uart[0].monitor`
    PlugMonitor = 1,
    /// `uart[1].rx`
    HeaderRx = 2,
}

impl Stream {
    pub const fn port(self) -> Port {
        match self {
            Stream::PlugRx | Stream::PlugMonitor => Port::Plug,
            Stream::HeaderRx => Port::Header,
        }
    }
}

/// Answer of [`RxPool::take`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Take {
    /// The slot of this index is the port's to fill.
    Slot(u8),
    /// None for now: the host is slower than the line, the bytes are lost.
    Full,
    /// No host listens to the port.
    Closed,
}

/// The slots of one port.
struct Slots<const N: usize> {
    /// The filled ones, oldest first, the first `len` valid.
    queue: [u8; N],
    len: u8,
    /// Slots the port has, the one it fills included.
    held: u8,
}

impl<const N: usize> Slots<N> {
    const NONE: Self = Slots {
        queue: [0; N],
        len: 0,
        held: 0,
    };
}

/// Which slots of the pool are free, and the filled ones of each port in the order they were filled.
pub struct RxPool<const N: usize> {
    ports: PerPort<Slots<N>>,
    /// Bit per slot in use.
    used: u32,
    /// Bit per open [`Stream`].
    open: u8,
    /// Bytes received while the stream was closed, by [`Stream`].
    missed: [u32; 3],
    /// The port [`RxPool::oldest`] answered last.
    last: Port,
}

impl<const N: usize> Default for RxPool<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> RxPool<N> {
    pub const fn new() -> Self {
        const { assert!(N >= 2 && N <= 32 && N.is_multiple_of(2)) };
        RxPool {
            ports: PerPort::new(Slots::NONE, Slots::NONE),
            used: 0,
            open: 0,
            missed: [0; 3],
            last: Port::Header,
        }
    }

    /// A host opened `stream`.
    pub fn open(&mut self, stream: Stream) {
        self.open |= 1 << stream as u8;
    }

    /// The host closed `stream`, or is gone. Chunks still queued stay until they are [released](Self::release).
    pub fn close(&mut self, stream: Stream) {
        self.open &= !(1 << stream as u8);
    }

    /// A host has a stream of `port` open.
    pub fn is_open(&self, port: Port) -> bool {
        [Stream::PlugRx, Stream::PlugMonitor, Stream::HeaderRx]
            .iter()
            .any(|s| s.port() == port && self.open & (1 << *s as u8) != 0)
    }

    /// Slots `port` may hold when it is open: all, or half while the other port is open too.
    pub fn limit(&self, port: Port) -> usize {
        if self.is_open(port.other()) { N / 2 } else { N }
    }

    /// A free slot for bytes of `stream`, handed over with [`RxPool::fill`]. Bytes missed before it are added to `lost`.
    pub fn take(&mut self, stream: Stream, lost: &mut u32) -> Take {
        let port = stream.port();
        if !self.is_open(port) {
            return Take::Closed;
        }
        let slot = self.used.trailing_ones();
        if usize::from(self.ports[port].held) >= self.limit(port) || slot as usize >= N {
            return Take::Full;
        }
        self.used |= 1 << slot;
        self.ports[port].held += 1;
        let missed = core::mem::take(&mut self.missed[stream as usize]);
        *lost = lost.saturating_add(missed);
        Take::Slot(slot as u8)
    }

    /// Queues `slot`, which [`RxPool::take`] gave `port`, for the host.
    pub fn fill(&mut self, port: Port, slot: u8) {
        let p = &mut self.ports[port];
        if let Some(end) = p.queue.get_mut(usize::from(p.len)) {
            *end = slot;
            p.len += 1;
        }
    }

    /// The slot filled last for the port of `stream`, for more bytes of the same kind, so a slow host finds full slots
    /// and not `N` slots of a few bytes. `None` when it is the oldest too, as the server may be sending that one, and
    /// when bytes were [missed](Self::miss) since.
    pub fn newest(&self, stream: Stream) -> Option<u8> {
        if self.missed[stream as usize] > 0 {
            return None;
        }
        let p = &self.ports[stream.port()];
        match usize::from(p.len) {
            0 | 1 => None,
            n => p.queue.get(n - 1).copied(),
        }
    }

    /// The next slot to send: the oldest of the port that did not have the last turn, else of the other. It stays
    /// queued until [`RxPool::release`].
    pub fn oldest(&mut self) -> Option<(Port, u8)> {
        let port = [self.last.other(), self.last]
            .into_iter()
            .find(|p| self.ports[*p].len > 0)?;
        self.last = port;
        Some((port, self.ports[port].queue[0]))
    }

    /// Frees the oldest slot of `port`, sent or dropped.
    pub fn release(&mut self, port: Port) {
        let p = &mut self.ports[port];
        if p.len == 0 {
            return;
        }
        self.used &= !(1 << p.queue[0]);
        p.queue.copy_within(1.., 0);
        p.len -= 1;
        p.held -= 1;
    }

    /// `n` bytes for `stream` came while its port was [closed](Take::Closed).
    pub fn miss(&mut self, stream: Stream, n: u32) {
        let missed = &mut self.missed[stream as usize];
        *missed = missed.saturating_add(n);
    }

    /// The bytes [missed](Self::miss) since the last call. None while the port still has older bytes in slots: the next
    /// slot it takes counts them then, so they stay behind those.
    pub fn take_missed(&mut self, stream: Stream) -> u32 {
        if self.ports[stream.port()].held > 0 {
            return 0;
        }
        core::mem::take(&mut self.missed[stream as usize])
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    type Pool = RxPool<RX_SLOTS>;

    fn take(pool: &mut Pool, port: Port) -> Take {
        let stream = match port {
            Port::Plug => Stream::PlugRx,
            Port::Header => Stream::HeaderRx,
        };
        pool.take(stream, &mut 0)
    }

    /// Fills slots of `port` until it gets no more; how many.
    fn fill_up(pool: &mut Pool, port: Port) -> usize {
        let mut n = 0;
        while let Take::Slot(slot) = take(pool, port) {
            pool.fill(port, slot);
            n += 1;
        }
        n
    }

    #[test]
    fn a_port_alone_fills_the_pool() {
        for (stream, port) in [
            (Stream::HeaderRx, Port::Header),
            (Stream::PlugRx, Port::Plug),
            (Stream::PlugMonitor, Port::Plug),
        ] {
            let mut pool = Pool::new();
            pool.open(stream);
            assert_eq!(pool.limit(port), RX_SLOTS);
            assert_eq!(fill_up(&mut pool, port), RX_SLOTS);
            assert_eq!(take(&mut pool, port), Take::Full);
        }
    }

    #[test]
    fn a_closed_port_takes_nothing() {
        let mut pool = Pool::new();
        assert_eq!(take(&mut pool, Port::Header), Take::Closed);
        pool.miss(Stream::HeaderRx, 100);
        pool.open(Stream::PlugRx);
        assert_eq!(take(&mut pool, Port::Header), Take::Closed);
        assert_eq!(fill_up(&mut pool, Port::Plug), RX_SLOTS);
        assert_eq!(pool.take_missed(Stream::HeaderRx), 100);
        assert_eq!(pool.take_missed(Stream::HeaderRx), 0);
    }

    #[test]
    fn two_ports_get_half_each_in_either_order() {
        for first in [Port::Plug, Port::Header] {
            let mut pool = Pool::new();
            pool.open(Stream::HeaderRx);
            pool.open(Stream::PlugRx);
            assert_eq!(fill_up(&mut pool, first), RX_SLOTS / 2);
            assert_eq!(fill_up(&mut pool, first.other()), RX_SLOTS / 2);
            pool.release(first);
            assert_eq!(take(&mut pool, first.other()), Take::Full);
            assert_eq!(fill_up(&mut pool, first), 1);
        }
    }

    #[test]
    fn second_port_gets_its_half_as_the_full_one_drains() {
        let mut pool = Pool::new();
        pool.open(Stream::HeaderRx);
        assert_eq!(fill_up(&mut pool, Port::Header), RX_SLOTS);
        pool.open(Stream::PlugRx);
        assert_eq!(take(&mut pool, Port::Plug), Take::Full);
        for _ in 0..RX_SLOTS / 2 {
            pool.release(Port::Header);
            assert_eq!(take(&mut pool, Port::Header), Take::Full);
            assert_eq!(fill_up(&mut pool, Port::Plug), 1);
        }
        assert_eq!(take(&mut pool, Port::Plug), Take::Full);
        pool.release(Port::Header);
        assert_eq!(fill_up(&mut pool, Port::Header), 1);
        // the header's half again, all of it once the plug's port closes and drains
        pool.close(Stream::PlugRx);
        while pool.newest(Stream::PlugRx).is_some() {
            pool.release(Port::Plug);
        }
        pool.release(Port::Plug);
        assert_eq!(fill_up(&mut pool, Port::Header), RX_SLOTS / 2);
    }

    #[test]
    fn the_plug_is_open_while_one_of_its_streams_is() {
        let mut pool = Pool::new();
        pool.open(Stream::PlugRx);
        pool.open(Stream::PlugMonitor);
        pool.close(Stream::PlugRx);
        assert_eq!(pool.limit(Port::Header), RX_SLOTS / 2);
        pool.close(Stream::PlugMonitor);
        assert_eq!(pool.limit(Port::Header), RX_SLOTS);
    }

    #[test]
    fn slots_go_out_in_order_and_the_ports_take_turns() {
        let mut pool = Pool::new();
        pool.open(Stream::HeaderRx);
        pool.open(Stream::PlugRx);
        let mut filled = [Vec::new(), Vec::new()];
        for port in [Port::Header, Port::Header, Port::Plug, Port::Header] {
            let Take::Slot(slot) = take(&mut pool, port) else {
                panic!("a slot is free");
            };
            pool.fill(port, slot);
            filled[port as usize].push(slot);
        }
        let mut sent = [Vec::new(), Vec::new()];
        let mut turns = Vec::new();
        while let Some((port, slot)) = pool.oldest() {
            sent[port as usize].push(slot);
            turns.push(port);
            pool.release(port);
        }
        assert_eq!(sent, filled);
        use Port::{Header, Plug};
        assert_eq!(turns, [Plug, Header, Header, Header]);
    }

    #[test]
    fn newest_is_never_the_slot_being_sent() {
        let mut pool = Pool::new();
        pool.open(Stream::HeaderRx);
        assert_eq!(pool.newest(Stream::HeaderRx), None);
        pool.fill(Port::Header, 0);
        assert_eq!(pool.newest(Stream::HeaderRx), None);
        pool.fill(Port::Header, 1);
        assert_eq!(pool.newest(Stream::HeaderRx), Some(1));
    }

    #[test]
    fn a_slot_takes_more_bytes_of_its_kind_until_full() {
        let mut slot = RxSlot::EMPTY;
        slot.start(3, 0, 7);
        assert_eq!(slot.push(&[1; CHUNK_MAX - 2]), Ok(()));
        assert!(slot.takes(3, 2) && !slot.takes(3, 3) && !slot.takes(0, 1));
        assert_eq!(slot.push(&[2; 3]), Err(NoRoom));
        assert_eq!(slot.extend(3), Err(NoRoom));
        assert_eq!(slot.bytes().len(), CHUNK_MAX - 2, "nothing went in");
        assert_eq!(slot.push(&[2; 2]), Ok(()));
        assert!(slot.rest().is_empty());
        assert_eq!((slot.push(&[]), slot.push(&[3])), (Ok(()), Err(NoRoom)));
        assert_eq!(slot.extend(usize::MAX), Err(NoRoom));
        assert_eq!((slot.bytes().len(), slot.lost), (CHUNK_MAX, 7));
        slot.start(3, RX_PARITY, 0);
        assert!(!slot.takes(3, 1));
        assert!(slot.rx_flags().is_some_and(|f| f.parity_error));
    }

    #[test]
    fn missed_bytes_stay_behind_the_slots_before_them() {
        let mut pool = Pool::new();
        pool.open(Stream::HeaderRx);
        fill_up(&mut pool, Port::Header);
        pool.close(Stream::HeaderRx);
        pool.miss(Stream::HeaderRx, 50);
        // the host is back before the queued slots went out
        pool.open(Stream::HeaderRx);
        assert_eq!(pool.newest(Stream::HeaderRx), None);
        assert_eq!(pool.take_missed(Stream::HeaderRx), 0);
        pool.release(Port::Header);
        let mut lost = 3;
        assert!(matches!(
            pool.take(Stream::HeaderRx, &mut lost),
            Take::Slot(_)
        ));
        assert_eq!(lost, 53);
    }
}
