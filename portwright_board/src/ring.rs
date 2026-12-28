//! A bounded queue between a firmware task and the API server: a full one drops the oldest entry and counts it, so the
//! `lost` of the stream says what a host missed.

use heapless::Deque;

/// A ring of `N` entries.
#[derive(Clone, Debug)]
pub struct Ring<T, const N: usize> {
    entries: Deque<T, N>,
    lost: u32,
}

impl<T, const N: usize> Default for Ring<T, N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T, const N: usize> Ring<T, N> {
    /// An empty ring.
    pub const fn new() -> Self {
        Ring {
            entries: Deque::new(),
            lost: 0,
        }
    }

    /// Adds `entry` as the newest one.
    pub fn push(&mut self, entry: T) {
        if self.entries.is_full() && self.entries.pop_front().is_some() {
            self.lost = self.lost.saturating_add(1);
        }
        if self.entries.push_back(entry).is_err() {
            // a ring without room for one entry
            self.lost = self.lost.saturating_add(1);
        }
    }

    /// The oldest entry, with the entries dropped before it since the last call.
    pub fn pop(&mut self) -> Option<(T, u32)> {
        let entry = self.entries.pop_front()?;
        Some((entry, core::mem::take(&mut self.lost)))
    }

    /// Drops every entry, uncounted.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.lost = 0;
    }

    /// Entries waiting.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// No entry waits.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drops_the_oldest_and_counts() {
        let mut ring = Ring::<u8, 3>::new();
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
