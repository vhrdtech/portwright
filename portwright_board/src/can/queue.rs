//! Queue of CAN frames between the controller's interrupt side and the API server (FW-36): a byte ring of records as
//! long as their data, so that classic frames don't pay for the 64 bytes of FD ones. Frames that find it full are
//! counted at their place in the order.

use ww_can_bus::TxOutcome;

/// A frame but for its data.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct FrameMeta {
    pub id: u32,
    pub extended: bool,
    pub remote: bool,
    pub fd: bool,
    pub brs: bool,
    pub esi: bool,
    /// Length on the bus, at most [`DATA_MAX`]: of the data, or the DLC of a remote frame, which has none.
    pub len: u8,
    /// Filter element that took a received frame.
    pub filter: Option<u8>,
    /// Received: time in µs. To send: stream credit the frame gives back.
    pub stamp: u32,
    /// To send: the host's mark, for the outcome it asks for.
    pub marker: Option<u32>,
}

/// What became of a sent frame. It goes through a [`FrameQueue`] of its own as a frame without data.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Outcome {
    pub marker: u32,
    pub id: u32,
    pub extended: bool,
    /// When, in µs.
    pub at_us: u32,
    pub outcome: TxOutcome,
}

/// By their number in the queue.
const OUTCOMES: [TxOutcome; 4] = [
    TxOutcome::Sent,
    TxOutcome::Aborted,
    TxOutcome::Failed,
    TxOutcome::Rejected,
];

impl Outcome {
    pub fn to_meta(self) -> FrameMeta {
        FrameMeta {
            id: self.id,
            extended: self.extended,
            remote: true,
            fd: false,
            brs: false,
            esi: false,
            // an outcome the table lacks reads back as none
            len: OUTCOMES
                .iter()
                .position(|o| *o == self.outcome)
                .unwrap_or(OUTCOMES.len()) as u8,
            filter: None,
            stamp: self.at_us,
            marker: Some(self.marker),
        }
    }

    /// `None` for a frame no host marked.
    pub fn of(meta: &FrameMeta) -> Option<Self> {
        Some(Outcome {
            marker: meta.marker?,
            id: meta.id,
            extended: meta.extended,
            at_us: meta.stamp,
            outcome: *OUTCOMES.get(usize::from(meta.len))?,
        })
    }
}

impl FrameMeta {
    fn data_len(&self) -> usize {
        if self.remote {
            0
        } else {
            usize::from(self.len).min(DATA_MAX)
        }
    }
}

/// What [`FrameQueue::pop`] takes out.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Popped {
    /// A frame; its data is in the buffer.
    Frame(FrameMeta),
    /// This many frames were lost here.
    Lost(u32),
}

/// Data bytes of the longest frame.
pub const DATA_MAX: usize = 64;
/// Bytes of a record in front of the data: flags, length, filter, stamp, ID.
const HEADER: usize = 11;
/// Bytes of the marker behind the header of a frame that has one.
const MARKER: usize = 4;
/// Bytes of the longest record of a received frame.
pub const RECORD_MAX: usize = HEADER + DATA_MAX;
/// Bytes of the shortest record of a marked frame.
pub const MARKED_MIN: usize = HEADER + MARKER;

const EXTENDED: u8 = 1 << 0;
const REMOTE: u8 = 1 << 1;
const FD: u8 = 1 << 2;
const BRS: u8 = 1 << 3;
const ESI: u8 = 1 << 4;
const FILTER: u8 = 1 << 5;
/// Not a frame: `stamp` counts lost ones.
const LOST: u8 = 1 << 6;
const MARKED: u8 = 1 << 7;

/// A ring of `N` bytes.
pub struct FrameQueue<const N: usize> {
    bytes: [u8; N],
    /// Index of the oldest record.
    head: usize,
    used: usize,
    /// Lost since the last record went in.
    lost: u32,
}

impl<const N: usize> Default for FrameQueue<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> FrameQueue<N> {
    /// Frames of the longest kind that fit.
    pub const FRAMES_MIN: u16 = (N / RECORD_MAX) as u16;

    pub const fn new() -> Self {
        FrameQueue {
            bytes: [0; N],
            head: 0,
            used: 0,
            lost: 0,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.used == 0 && self.lost == 0
    }

    /// Counts frames lost before they came here.
    pub fn lost(&mut self, frames: u32) {
        self.lost = self.lost.saturating_add(frames);
    }

    /// Puts a frame in. Without room it is counted as lost and the answer is `false`.
    pub fn push(&mut self, meta: &FrameMeta, data: &[u8]) -> bool {
        let data = data.get(..meta.data_len()).unwrap_or(data);
        let gap = if self.lost > 0 { HEADER } else { 0 };
        let marker = if meta.marker.is_some() { MARKER } else { 0 };
        if gap + HEADER + marker + data.len() > N - self.used {
            self.lost(1);
            return false;
        }
        if self.lost > 0 {
            let lost = core::mem::take(&mut self.lost);
            self.write(&header(LOST, 0, 0, lost, 0));
        }
        let flags = [
            (meta.extended, EXTENDED),
            (meta.remote, REMOTE),
            (meta.fd, FD),
            (meta.brs, BRS),
            (meta.esi, ESI),
            (meta.filter.is_some(), FILTER),
            (meta.marker.is_some(), MARKED),
        ]
        .iter()
        .filter(|(on, _)| *on)
        .fold(0, |flags, (_, bit)| flags | bit);
        // the length the reader takes the data by
        let len = if meta.remote {
            meta.len
        } else {
            data.len() as u8
        };
        self.write(&header(
            flags,
            len,
            meta.filter.unwrap_or(0),
            meta.stamp,
            meta.id,
        ));
        if let Some(marker) = meta.marker {
            self.write(&marker.to_le_bytes());
        }
        self.write(data);
        true
    }

    /// Takes the oldest entry out, a frame's data into the front of `data`.
    pub fn pop(&mut self, data: &mut [u8; DATA_MAX]) -> Option<Popped> {
        if self.used == 0 {
            let lost = core::mem::take(&mut self.lost);
            return (lost > 0).then_some(Popped::Lost(lost));
        }
        let mut head = [0; HEADER];
        self.read(&mut head);
        let [flags, len, filter, s0, s1, s2, s3, i0, i1, i2, i3] = head;
        let stamp = u32::from_le_bytes([s0, s1, s2, s3]);
        if flags & LOST != 0 {
            return Some(Popped::Lost(stamp));
        }
        let marker = (flags & MARKED != 0).then(|| {
            let mut bytes = [0; MARKER];
            self.read(&mut bytes);
            u32::from_le_bytes(bytes)
        });
        let meta = FrameMeta {
            id: u32::from_le_bytes([i0, i1, i2, i3]),
            extended: flags & EXTENDED != 0,
            remote: flags & REMOTE != 0,
            fd: flags & FD != 0,
            brs: flags & BRS != 0,
            esi: flags & ESI != 0,
            len,
            filter: (flags & FILTER != 0).then_some(filter),
            stamp,
            marker,
        };
        if let Some(data) = data.get_mut(..meta.data_len()) {
            self.read(data);
        }
        Some(Popped::Frame(meta))
    }

    /// Appends bytes; the caller checked the room.
    fn write(&mut self, from: &[u8]) {
        let at = wrapped::<N>(self.head + self.used);
        let first = from.len().min(N - at);
        let (a, b) = from.split_at(first);
        if let Some(to) = self.bytes.get_mut(at..at + a.len()) {
            to.copy_from_slice(a);
        }
        if let Some(to) = self.bytes.get_mut(..b.len()) {
            to.copy_from_slice(b);
        }
        self.used += from.len();
    }

    /// Takes the oldest bytes out; the caller knows that they are there.
    fn read(&mut self, to: &mut [u8]) {
        let len = to.len();
        let first = len.min(N - self.head);
        let (a, b) = to.split_at_mut(first);
        if let Some(from) = self.bytes.get(self.head..self.head + a.len()) {
            a.copy_from_slice(from);
        }
        if let Some(from) = self.bytes.get(..b.len()) {
            b.copy_from_slice(from);
        }
        self.head = wrapped::<N>(self.head + len);
        self.used = self.used.saturating_sub(len);
    }
}

/// An index less than two rings long, back in the ring: no division, the core has none.
fn wrapped<const N: usize>(at: usize) -> usize {
    if at >= N { at - N } else { at }
}

fn header(flags: u8, len: u8, filter: u8, stamp: u32, id: u32) -> [u8; HEADER] {
    let [s0, s1, s2, s3] = stamp.to_le_bytes();
    let [i0, i1, i2, i3] = id.to_le_bytes();
    [flags, len, filter, s0, s1, s2, s3, i0, i1, i2, i3]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: u32, len: u8) -> FrameMeta {
        FrameMeta {
            id,
            extended: id > 0x7FF,
            remote: false,
            fd: len > 8,
            brs: false,
            esi: false,
            len,
            filter: None,
            stamp: id ^ 0xA5A5_5A5A,
            marker: id.is_multiple_of(3).then_some(!id),
        }
    }

    fn data(id: u32) -> [u8; DATA_MAX] {
        core::array::from_fn(|i| (id as u8).wrapping_mul(7).wrapping_add(i as u8))
    }

    #[test]
    fn frames_come_out_as_they_went_in_across_the_wrap() {
        let mut queue = FrameQueue::<200>::new();
        let lens = [0, 1, 8, 64, 12, 48];
        for n in 0..500_u32 {
            let len = lens[n as usize % lens.len()];
            for id in [n, 0x1000_0000 + n] {
                assert!(queue.push(&frame(id, len), &data(id)));
            }
            for id in [n, 0x1000_0000 + n] {
                let mut out = [0; DATA_MAX];
                assert_eq!(queue.pop(&mut out), Some(Popped::Frame(frame(id, len))));
                assert_eq!(out[..len as usize], data(id)[..len as usize]);
            }
            assert!(queue.is_empty());
        }
    }

    #[test]
    fn every_flag_survives() {
        let mut queue = FrameQueue::<64>::new();
        let remote = FrameMeta {
            remote: true,
            filter: Some(0),
            ..frame(0x123, 8)
        };
        let fd = FrameMeta {
            fd: true,
            brs: true,
            esi: true,
            filter: Some(27),
            ..frame(0x1FFF_FFFF, 3)
        };
        assert!(queue.push(&remote, &[]));
        assert!(queue.push(&fd, &[1, 2, 3]));
        let mut out = [0; DATA_MAX];
        assert_eq!(queue.pop(&mut out), Some(Popped::Frame(remote)));
        assert_eq!(queue.pop(&mut out), Some(Popped::Frame(fd)));
        assert_eq!(out[..3], [1, 2, 3]);
        assert_eq!(queue.pop(&mut out), None);
    }

    #[test]
    fn outcomes_survive() {
        let mut queue = FrameQueue::<64>::new();
        let mut out = [0; DATA_MAX];
        for outcome in OUTCOMES {
            let sent = Outcome {
                marker: 7,
                id: 0x1234_5678,
                extended: true,
                at_us: 99,
                outcome,
            };
            assert!(queue.push(&sent.to_meta(), &[]));
            let Some(Popped::Frame(meta)) = queue.pop(&mut out) else {
                panic!("nothing in the queue");
            };
            assert_eq!(Outcome::of(&meta), Some(sent));
        }
        assert_eq!(Outcome::of(&frame(1, 0)), None);
    }

    #[test]
    fn lost_frames_are_counted_at_their_place() {
        let mut queue = FrameQueue::<100>::new();
        let mut out = [0; DATA_MAX];
        assert!(queue.push(&frame(1, 64), &data(1)));
        assert!(!queue.push(&frame(2, 64), &data(2)));
        queue.lost(3);
        // room for the frame alone, not for the count in front of it
        assert!(!queue.push(&frame(3, 8), &data(3)));
        assert_eq!(queue.pop(&mut out), Some(Popped::Frame(frame(1, 64))));
        assert!(queue.push(&frame(4, 8), &data(4)));
        assert!(!queue.push(&frame(5, 64), &data(5)));
        assert_eq!(queue.pop(&mut out), Some(Popped::Lost(5)));
        assert_eq!(queue.pop(&mut out), Some(Popped::Frame(frame(4, 8))));
        assert_eq!(queue.pop(&mut out), Some(Popped::Lost(1)));
        assert_eq!(queue.pop(&mut out), None);
    }
}
