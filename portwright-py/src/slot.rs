//! Something one call at a time uses across a wait (a console, an observer): the call takes it out of its [Slot] and
//! it goes back when the call ends or is dropped, so no lock is held while waiting.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex};

/// Where the value is.
pub(crate) enum State<T, C> {
    Idle(Box<T>),
    /// A call has it.
    Busy,
    /// Closed, with what stays readable.
    Closed(C),
}

/// The place a `T` is taken from, shared with the call that has it.
pub(crate) struct Slot<T, C>(Arc<Mutex<State<T, C>>>);

impl<T, C> Clone for Slot<T, C> {
    fn clone(&self) -> Self {
        Slot(self.0.clone())
    }
}

/// Another call has the value.
#[derive(Debug)]
pub(crate) struct InUse;

impl<T, C> Slot<T, C> {
    pub(crate) fn new(value: T) -> Self {
        Slot(Arc::new(Mutex::new(State::Idle(Box::new(value)))))
    }

    /// Runs `f` on the state. `f` must not wait: the slot is locked meanwhile.
    pub(crate) fn with<R>(&self, f: impl FnOnce(&mut State<T, C>) -> R) -> R {
        f(&mut self.0.lock().unwrap_or_else(|e| e.into_inner()))
    }

    /// Takes the value out for a call; `None` once closed.
    pub(crate) fn take(&self) -> Result<Option<Held<T, C>>, InUse> {
        self.with(|state| match std::mem::replace(state, State::Busy) {
            State::Idle(value) => Ok(Some(Held {
                slot: self.clone(),
                value: Some(value),
            })),
            State::Busy => Err(InUse),
            closed @ State::Closed(_) => {
                *state = closed;
                Ok(None)
            }
        })
    }

    /// Closes the slot, also under a call that has the value: it is dropped when that call ends.
    pub(crate) fn close(&self, closed: C) {
        let before = self.with(|state| std::mem::replace(state, State::Closed(closed)));
        drop(before);
    }
}

/// The value while a call has it. Dropped, it puts the value back.
pub(crate) struct Held<T, C> {
    slot: Slot<T, C>,
    /// `None` only while dropping.
    value: Option<Box<T>>,
}

impl<T, C> Deref for Held<T, C> {
    type Target = T;

    fn deref(&self) -> &T {
        self.value.as_ref().expect("taken only by drop")
    }
}

impl<T, C> DerefMut for Held<T, C> {
    fn deref_mut(&mut self) -> &mut T {
        self.value.as_mut().expect("taken only by drop")
    }
}

impl<T, C> Drop for Held<T, C> {
    fn drop(&mut self) {
        let Some(value) = self.value.take() else {
            return;
        };
        self.slot.with(|state| {
            if matches!(state, State::Busy) {
                *state = State::Idle(value);
            }
        });
    }
}
