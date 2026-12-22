//! What the iterators of both APIs share: `for x in ...` on a blocking dongle, `async for x in ...` on an asyncio
//! one, over the same [Source].

use pyo3::exceptions::PyStopAsyncIteration;
use pyo3::prelude::*;

use crate::calls::{Answer, Face, Reply, Stop, wait_for};
use crate::errors::LinkError;
use crate::slot::Slot;

/// Where an iterator's items come from.
pub(crate) trait Source: Send + 'static {
    type Item: Answer;

    /// The next item, `None` at the end. Cancel-safe: a dropped wait loses no item.
    fn next(&mut self) -> impl Future<Output = PyResult<Option<Self::Item>>> + Send;
}

/// The state of an iterator over an `S`.
pub(crate) struct Feed<S> {
    face: Face,
    slot: Slot<S, ()>,
    /// Asked by [Feed::close], for a call that waits meanwhile.
    closed: Stop,
}

impl<S: Source> Feed<S> {
    pub(crate) fn new(face: Face, source: S) -> Self {
        Feed {
            face,
            slot: Slot::new(source),
            closed: Stop::default(),
        }
    }

    /// The wait for the next item. After the end, an error or [Feed::close] there is none.
    fn next(&self) -> PyResult<impl Future<Output = PyResult<Option<S::Item>>> + Send + use<S>> {
        let held = self
            .slot
            .take()
            .map_err(|_in_use| LinkError::new_err("another call waits on this iterator"))?;
        let slot = self.slot.clone();
        let closed = self.closed.clone();
        Ok(async move {
            let Some(mut held) = held else {
                return Ok(None);
            };
            let item = tokio::select! {
                biased;
                () = closed.asked() => Ok(None),
                item = held.next() => item,
            };
            if !matches!(item, Ok(Some(_))) {
                slot.close(());
            }
            item
        })
    }

    /// `__iter__` and `__aiter__`: `needed` is the API of the form used.
    pub(crate) fn require(&self, needed: Face) -> PyResult<()> {
        self.face.require(needed, "for")
    }

    /// `__next__`.
    pub(crate) fn next_blocking(&self, py: Python<'_>) -> PyResult<Option<S::Item>> {
        self.require(Face::Blocking)?;
        wait_for(py, self.next()?)
    }

    /// `__anext__`.
    pub(crate) fn next_asyncio(&self, py: Python<'_>) -> Reply {
        self.require(Face::Asyncio)?;
        let next = self.next()?;
        self.face.wait(py, async move {
            next.await?
                .ok_or_else(|| PyStopAsyncIteration::new_err(()))
        })
    }

    /// Ends the iterator, also under a call that waits.
    pub(crate) fn close(&self) {
        self.slot.close(());
        self.closed.ask();
    }
}

/// An iterator class over a [Source]: `for` and `async for`, `close()` and `with`.
macro_rules! iterator {
    ($(#[$doc:meta])* $name:ident, $source:ty, $item:ty) => {
        $(#[$doc])*
        #[pyclass(module = "portwright", frozen, skip_from_py_object)]
        pub(crate) struct $name {
            /// Keeps the dongle's link alive while the iterator runs.
            _shared: std::sync::Arc<$crate::Shared>,
            feed: $crate::feed::Feed<$source>,
        }

        impl $name {
            pub(crate) fn new(shared: std::sync::Arc<$crate::Shared>, source: $source) -> Self {
                Self {
                    feed: $crate::feed::Feed::new(shared.face(), source),
                    _shared: shared,
                }
            }
        }

        #[pymethods]
        impl $name {
            fn __iter__(slf: Py<Self>) -> PyResult<Py<Self>> {
                slf.get().feed.require($crate::calls::Face::Blocking)?;
                Ok(slf)
            }

            fn __next__(&self, py: Python<'_>) -> PyResult<Option<$item>> {
                self.feed.next_blocking(py)
            }

            fn __aiter__(slf: Py<Self>) -> PyResult<Py<Self>> {
                slf.get().feed.require($crate::calls::Face::Asyncio)?;
                Ok(slf)
            }

            fn __anext__(&self, py: Python<'_>) -> $crate::calls::Reply {
                self.feed.next_asyncio(py)
            }

            /// Stops observing. A loop that waits for the next item ends.
            fn close(&self) {
                self.feed.close();
            }

            fn __enter__(slf: Py<Self>) -> Py<Self> {
                slf
            }

            #[pyo3(signature = (*_args))]
            fn __exit__(&self, _args: &Bound<'_, pyo3::types::PyTuple>) -> bool {
                self.close();
                false
            }
        }
    };
}
pub(crate) use iterator;
