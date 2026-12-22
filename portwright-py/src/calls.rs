//! How a call reaches Python (CORE-13): every method is written once as a future, and the [Face] of the dongle it
//! belongs to decides whether Python waits for it (the blocking API) or gets an `asyncio.Future` (`portwright.aio`).

use std::sync::Arc;
use std::time::Duration;

use pyo3::IntoPyObjectExt;
use pyo3::exceptions::{PyAttributeError, PyTypeError};
use pyo3::prelude::*;
use pyo3::types::{PyCFunction, PyDict, PyNone, PyTuple};
use tokio::sync::Notify;

use crate::errors::LinkError;
use crate::runtime;

/// How often a wait gives Python the chance to raise `KeyboardInterrupt`.
const SIGNAL_CHECK: Duration = Duration::from_millis(100);

/// How long cancelling an asyncio wait holds the event loop at most, until the wait has let go of what it used.
const STOP_MAX: Duration = Duration::from_secs(1);

/// What a pymethod answers: the value, or the awaitable of it.
pub(crate) type Reply = PyResult<Py<PyAny>>;

/// What a call can answer to Python from the runtime's threads.
pub(crate) trait Answer: for<'py> IntoPyObject<'py> + Send + 'static {}

impl<T: for<'py> IntoPyObject<'py> + Send + 'static> Answer for T {}

/// The answer of a call that has none: Python's `None` (pyo3 makes an empty tuple of `()`).
pub(crate) struct Nothing;

impl<'py> IntoPyObject<'py> for Nothing {
    type Target = PyNone;
    type Output = Borrowed<'py, 'py, PyNone>;
    type Error = std::convert::Infallible;

    fn into_pyobject(self, py: Python<'py>) -> Result<Self::Output, Self::Error> {
        Ok(PyNone::get(py))
    }
}

/// Which API a dongle was opened for. The objects reached from it have the same one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Face {
    /// `portwright.open()`: a call returns its value.
    Blocking,
    /// `portwright.aio.open()`: a call returns an awaitable of it, already started.
    Asyncio,
}

impl Face {
    /// Runs a short call. It always runs to its end: Ctrl-C waits for it, and cancelling the awaitable only drops
    /// its answer, so a device transaction is never cut in half.
    pub(crate) fn call<T: Answer>(
        self,
        py: Python<'_>,
        work: impl Future<Output = PyResult<T>> + Send + 'static,
    ) -> Reply {
        match self {
            Face::Blocking => {
                let rt = runtime()?;
                py.detach(|| rt.block_on(work))?.into_py_any(py)
            }
            Face::Asyncio => start(py, work, None),
        }
    }

    /// Runs a long wait, which Ctrl-C or cancelling the awaitable ends by dropping it.
    pub(crate) fn wait<T: Answer>(
        self,
        py: Python<'_>,
        work: impl Future<Output = PyResult<T>> + Send + 'static,
    ) -> Reply {
        self.wait_with(py, |stop| until_stopped(stop, work))
    }

    /// Runs a long wait that ends itself when `stop` is asked, so it can put back what it took.
    pub(crate) fn wait_with<T: Answer, W>(
        self,
        py: Python<'_>,
        work: impl FnOnce(Stop) -> W,
    ) -> Reply
    where
        W: Future<Output = PyResult<T>> + Send + 'static,
    {
        let stop = Stop::default();
        let work = work(stop.clone());
        match self {
            Face::Blocking => wait_blocking(py, stop, work)?.into_py_any(py),
            Face::Asyncio => start(py, work, Some(stop)),
        }
    }

    /// Refuses `what` (`"with"`, `"for"`) on the other API's object, naming the form that works there.
    pub(crate) fn require(self, needed: Face, what: &str) -> PyResult<()> {
        if self == needed {
            return Ok(());
        }
        Err(PyTypeError::new_err(match self {
            Face::Asyncio => format!("this dongle was opened for asyncio: use `async {what}`"),
            Face::Blocking => {
                format!("this dongle was opened for blocking calls: use a plain `{what}`")
            }
        }))
    }

    /// Runs an assignment to a property through `set`, the method `method`. Python cannot await an assignment, so
    /// on asyncio it is refused, naming that method.
    pub(crate) fn assign(self, method: &str, set: impl FnOnce() -> Reply) -> PyResult<()> {
        match self {
            Face::Blocking => set().map(drop),
            Face::Asyncio => Err(PyAttributeError::new_err(format!(
                "an assignment can't be awaited: call `{method}(value)` and await that"
            ))),
        }
    }
}

/// Asks a wait to end.
#[derive(Clone, Default)]
pub(crate) struct Stop(Arc<Notify>);

impl Stop {
    pub(crate) fn ask(&self) {
        self.0.notify_one();
    }

    /// Resolves once the wait is to end, also when it was asked before.
    pub(crate) async fn asked(self) {
        self.0.notified().await;
    }
}

/// `work`, dropped when `stop` is asked. The error then is never seen: the interrupt or the cancellation is.
async fn until_stopped<T>(stop: Stop, work: impl Future<Output = PyResult<T>>) -> PyResult<T> {
    tokio::select! {
        biased;
        () = stop.asked() => Err(LinkError::new_err("the wait was stopped")),
        result = work => result,
    }
}

/// Blocks on `work`, dropping it when a signal handler raises (Ctrl-C), whose exception is the answer then.
pub(crate) fn wait_for<T: Send>(
    py: Python<'_>,
    work: impl Future<Output = PyResult<T>> + Send,
) -> PyResult<T> {
    let stop = Stop::default();
    wait_blocking(py, stop.clone(), until_stopped(stop, work))
}

/// Blocks on `work` with the GIL released. A signal handler that raises (Ctrl-C) stops it; its exception is the
/// answer once `work` has ended.
fn wait_blocking<T: Send>(
    py: Python<'_>,
    stop: Stop,
    work: impl Future<Output = PyResult<T>> + Send,
) -> PyResult<T> {
    let rt = runtime()?;
    let mut work = std::pin::pin!(work);
    loop {
        // the timer is made inside the runtime: it needs its time driver
        let waited = py.detach(|| {
            rt.block_on(async { tokio::time::timeout(SIGNAL_CHECK, work.as_mut()).await })
        });
        match waited {
            Ok(result) => return result,
            Err(_elapsed) => {
                if let Err(interrupt) = py.check_signals() {
                    stop.ask();
                    drop(py.detach(|| rt.block_on(work)));
                    return Err(interrupt);
                }
            }
        }
    }
}

/// Starts `work` on the runtime and answers its `asyncio.Future`, on the event loop that runs now. Cancelling it
/// asks `stop`; without one `work` runs to its end.
fn start<T: Answer>(
    py: Python<'_>,
    work: impl Future<Output = PyResult<T>> + Send + 'static,
    stop: Option<Stop>,
) -> Reply {
    let rt = runtime()?;
    let asyncio = py.import("asyncio")?;
    // outside a coroutine this raises asyncio's own "no running event loop", before anything is sent
    asyncio.call_method0("get_running_loop")?;
    let promise = py
        .import("concurrent.futures")?
        .getattr("Future")?
        .call0()?;
    let ended = Arc::new(Notify::new());
    if let Some(stop) = stop {
        promise.call_method1("add_done_callback", (on_cancel(py, stop, ended.clone())?,))?;
    }
    let task = rt.spawn(work);
    let settled = promise.clone().unbind();
    rt.spawn(async move {
        let result = match task.await {
            Ok(result) => result,
            Err(e) => Err(LinkError::new_err(format!("the call broke off: {e}"))),
        };
        ended.notify_one();
        // no interpreter any more: nobody waits for the answer
        _ = Python::try_attach(|py| {
            let promise = settled.bind(py);
            if let Err(e) = settle(promise, result) {
                e.write_unraisable(py, Some(promise));
            }
        });
    });
    asyncio
        .call_method1("wrap_future", (promise,))
        .map(Bound::unbind)
}

/// The callback of a `concurrent.futures.Future` that ends its wait when it was cancelled. It returns once the wait
/// has let go of what it used, so the next call finds the console or the iterator free.
fn on_cancel<'py>(
    py: Python<'py>,
    stop: Stop,
    ended: Arc<Notify>,
) -> PyResult<Bound<'py, PyCFunction>> {
    PyCFunction::new_closure(
        py,
        None,
        None,
        move |args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>| -> PyResult<()> {
            let py = args.py();
            if !args.get_item(0)?.call_method0("cancelled")?.is_truthy()? {
                return Ok(());
            }
            stop.ask();
            let rt = runtime()?;
            let let_go = py.detach(|| {
                rt.block_on(async { tokio::time::timeout(STOP_MAX, ended.notified()).await })
            });
            let_go.map_err(|_elapsed| {
                LinkError::new_err(format!(
                    "a cancelled wait did not end within {} s",
                    STOP_MAX.as_secs()
                ))
            })
        },
    )
}

/// Gives `result` to `promise`, unless it was cancelled.
fn settle<T: Answer>(promise: &Bound<'_, PyAny>, result: PyResult<T>) -> PyResult<()> {
    let py = promise.py();
    if !promise
        .call_method0("set_running_or_notify_cancel")?
        .is_truthy()?
    {
        return Ok(());
    }
    match result.and_then(|value| value.into_py_any(py)) {
        Ok(value) => promise.call_method1("set_result", (value,))?,
        Err(e) => promise.call_method1("set_exception", (e.into_value(py),))?,
    };
    Ok(())
}
