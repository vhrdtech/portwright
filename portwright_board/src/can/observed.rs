//! When the observers of `can[].status` are told (API-31).
//!
//! On a bus with errors the state can change back and forth hundreds of times a second. [`Teller`] tells the first
//! change at once and then at most one per [`TELL_PERIOD_US`]; what the state is by then goes out, so the newest one
//! is never lost.

/// Shortest time between two updates of a port's state, in µs.
pub const TELL_PERIOD_US: u64 = 100_000;

/// What the observers of one port were last told.
#[derive(Clone, Debug)]
pub struct Teller<K> {
    told: K,
    /// When, on the caller's clock.
    told_us: Option<u64>,
    /// When a change that came too early goes out.
    due_us: Option<u64>,
}

impl<K: PartialEq> Teller<K> {
    /// `state` needs no telling: an observer gets the value of the moment it starts with.
    pub const fn new(state: K) -> Self {
        Self {
            told: state,
            told_us: None,
            due_us: None,
        }
    }

    /// Whether the observers are to be told now, `state` being the port's.
    pub fn look(&mut self, now_us: u64, state: K) -> bool {
        self.due_us = None;
        if self.told == state {
            return false;
        }
        let from_us = self
            .told_us
            .map_or(0, |at| at.saturating_add(TELL_PERIOD_US));
        if now_us < from_us {
            self.due_us = Some(from_us);
            return false;
        }
        self.told = state;
        self.told_us = Some(now_us);
        true
    }

    /// When to look again without a new change; `None`: nothing waits.
    pub const fn due_us(&self) -> Option<u64> {
        self.due_us
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_change_goes_out_at_once() {
        let mut teller = Teller::new(0);
        assert!(!teller.look(5, 0));
        assert!(teller.look(6, 1));
        assert!(!teller.look(7, 1));
        assert_eq!(teller.due_us(), None);
    }

    #[test]
    fn a_flapping_state_goes_out_once_per_period() {
        let mut teller = Teller::new(0);
        // a change every ms for a second
        let told = (0..1_000).filter(|ms| teller.look(ms * 1_000, ms + 1));
        assert_eq!(told.count(), 10);
    }

    #[test]
    fn the_newest_state_goes_out_late() {
        let mut teller = Teller::new(0);
        assert!(teller.look(1_000, 1));
        assert!(!teller.look(2_000, 2));
        assert!(!teller.look(3_000, 3));
        let due = teller.due_us().unwrap();
        assert_eq!(due, 1_000 + TELL_PERIOD_US);
        assert!(teller.look(due, 3));
        assert_eq!(teller.due_us(), None);
    }

    #[test]
    fn a_state_that_came_back_is_not_told() {
        let mut teller = Teller::new(0);
        assert!(teller.look(1_000, 1));
        assert!(!teller.look(2_000, 2));
        assert!(!teller.look(3_000, 1));
        assert_eq!(teller.due_us(), None);
    }
}
