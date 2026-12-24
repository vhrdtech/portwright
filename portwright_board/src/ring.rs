//! A bounded queue between a firmware task and the API server: a full one drops the oldest entry and counts it, so the
//! `lost` of the stream says what a host missed.

/// A ring of `N` entries.
#[derive(Clone, Debug)]
pub struct Ring<T, const N: usize> {
    entries: [T; N],
    /// Index of the oldest entry.
    head: usize,
    len: usize,
    lost: u32,
}

impl<T: Copy, const N: usize> Ring<T, N> {
    /// An empty ring. `empty` fills the unset slots and is never read back.
    pub const fn new(empty: T) -> Self {
        Ring {
            entries: [empty; N],
            head: 0,
            len: 0,
            lost: 0,
        }
    }

    /// Adds `entry` as the newest one.
    pub fn push(&mut self, entry: T) {
        if self.len == N {
            self.head = (self.head + 1) % N;
            self.len -= 1;
            self.lost = self.lost.saturating_add(1);
        }
        self.entries[(self.head + self.len) % N] = entry;
        self.len += 1;
    }

    /// The oldest entry, with the entries dropped before it since the last call.
    pub fn pop(&mut self) -> Option<(T, u32)> {
        if self.len == 0 {
            return None;
        }
        let entry = self.entries[self.head];
        self.head = (self.head + 1) % N;
        self.len -= 1;
        Some((entry, core::mem::take(&mut self.lost)))
    }

    /// Drops every entry, uncounted.
    pub fn clear(&mut self) {
        self.head = 0;
        self.len = 0;
        self.lost = 0;
    }

    /// Entries waiting.
    pub fn len(&self) -> usize {
        self.len
    }

    /// No entry waits.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_the_oldest_and_counts() {
        let mut ring = Ring::<u8, 3>::new(0);
        assert!(ring.pop().is_none());
        for v in 0..5 {
            ring.push(v);
        }
        assert_eq!(ring.len(), 3);
        assert_eq!(ring.pop(), Some((2, 2)));
        assert_eq!(ring.pop(), Some((3, 0)));
        ring.push(9);
        assert_eq!(ring.pop(), Some((4, 0)));
        assert_eq!(ring.pop(), Some((9, 0)));
        assert!(ring.is_empty());
    }
}
