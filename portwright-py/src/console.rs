//! `uart.plug.open()`: a UART as a device's console (CORE-9) over [portwright_core::console::Console]. A wait runs on
//! the runtime as a task of its own, so Ctrl-C ends it within [SIGNAL_CHECK].

use std::num::NonZeroUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use portwright_core::console::expect::{ExpectOptions, ExpectOutcome, Pattern};
use portwright_core::console::{self as core_console, escape};
use pyo3::create_exception;
use pyo3::exceptions::{PyKeyboardInterrupt, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyBytes;

use crate::errors::{LinkError, PortwrightError, Timeout};
use crate::{Shared, runtime};

/// How often a wait gives Python the chance to raise `KeyboardInterrupt`.
const SIGNAL_CHECK: Duration = Duration::from_millis(100);

create_exception!(
    portwright,
    ExpectFailed,
    PortwrightError,
    "A console line matched one of `expect`'s `fail_on` patterns: `.pattern` is that pattern, `.line` the line."
);

/// A pattern given as `str` or `bytes`: bytes are matched as the text [escape] makes of them.
fn pattern_text(p: &Bound<'_, PyAny>) -> PyResult<String> {
    if let Ok(b) = p.cast::<PyBytes>() {
        return Ok(escape(b.as_bytes()));
    }
    p.extract::<String>()
        .map_err(|_| PyValueError::new_err("a pattern is a str or bytes"))
}

fn pattern(p: &Bound<'_, PyAny>, regex: bool) -> PyResult<Pattern> {
    let text = pattern_text(p)?;
    if regex {
        Pattern::regex(&text).map_err(|e| PyValueError::new_err(format!("{text}: {e}")))
    } else {
        Ok(Pattern::text(text))
    }
}

/// `str` as UTF-8, `bytes` as they are.
fn bytes_of(data: &Bound<'_, PyAny>) -> PyResult<Vec<u8>> {
    if let Ok(b) = data.cast::<PyBytes>() {
        return Ok(b.as_bytes().to_vec());
    }
    data.extract::<String>()
        .map(String::into_bytes)
        .map_err(|_| PyValueError::new_err("data is a str or bytes"))
}

/// Where the console is: idle, in a wait (on the runtime), or closed with what it had received.
enum Slot {
    Idle(Box<core_console::Console>),
    Busy,
    Closed(Kept),
}

/// What a closed console had received.
#[derive(Default)]
struct Kept {
    log: Vec<u8>,
    dropped: u64,
    lost: u64,
}

/// A UART kept open as the console of the device under test: it keeps what it receives, and `expect` waits for a
/// line, starting after the line the last `expect` matched, so a line that came before the call is found too.
#[pyclass(name = "Console", module = "portwright", frozen)]
pub(crate) struct Console {
    /// Keeps the dongle's link alive while the console is open.
    _shared: Arc<Shared>,
    slot: Mutex<Slot>,
}

impl Console {
    pub(crate) fn new(shared: &Arc<Shared>, console: core_console::Console) -> Self {
        Console {
            _shared: shared.clone(),
            slot: Mutex::new(Slot::Idle(Box::new(console))),
        }
    }

    /// Takes the console out for a call; it goes back with [Console::put].
    fn take(&self) -> PyResult<Box<core_console::Console>> {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        match std::mem::replace(&mut *slot, Slot::Busy) {
            Slot::Idle(c) => Ok(c),
            other => {
                let closed = matches!(other, Slot::Closed(_));
                *slot = other;
                Err(LinkError::new_err(if closed {
                    "the console was closed"
                } else {
                    "the console is in use by another thread"
                }))
            }
        }
    }

    fn put(&self, console: Box<core_console::Console>) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if matches!(*slot, Slot::Busy) {
            *slot = Slot::Idle(console);
        }
    }

    /// Runs `f` on the log, the dropped and the lost bytes, of the drained console or of the closed one.
    fn read<T>(&self, f: impl FnOnce(&[u8], u64, u64) -> T) -> PyResult<T> {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        match &mut *slot {
            Slot::Idle(c) => {
                c.drain().map_err(crate::errors::to_py)?;
                Ok(f(c.log(), c.dropped(), c.lost()))
            }
            Slot::Closed(k) => Ok(f(&k.log, k.dropped, k.lost)),
            Slot::Busy => Err(LinkError::new_err(
                "the console is in use by another thread",
            )),
        }
    }
}

#[pymethods]
impl Console {
    /// Waits up to `timeout` s for a received line that contains `pattern` (a regular expression with `regex`) and
    /// answers it. A line matching one of `fail_on` first raises `ExpectFailed`; no match in time raises `Timeout`.
    /// Patterns are `str`, or `bytes` matched as text; a line's control characters read `\xNN`.
    #[pyo3(signature = (pattern, *, regex=false, fail_on=None, timeout=30.0))]
    fn expect(
        &self,
        py: Python<'_>,
        pattern: &Bound<'_, PyAny>,
        regex: bool,
        fail_on: Option<&Bound<'_, PyAny>>,
        timeout: f64,
    ) -> PyResult<String> {
        let timeout = Duration::try_from_secs_f64(timeout).map_err(|_| {
            PyValueError::new_err(format!(
                "timeout must be a duration in s >= 0, not {timeout}"
            ))
        })?;
        let fail_on = match fail_on {
            None => Vec::new(),
            Some(f) if f.is_instance_of::<PyBytes>() || f.extract::<String>().is_ok() => {
                vec![self::pattern(f, regex)?]
            }
            Some(f) => f
                .try_iter()?
                .map(|p| self::pattern(&p?, regex))
                .collect::<PyResult<_>>()?,
        };
        let options = ExpectOptions {
            pattern: self::pattern(pattern, regex)?,
            fail_on,
            timeout,
        };
        let rt = runtime()?;
        let mut console = self.take()?;
        let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
        let task_options = options.clone();
        let mut task = rt.spawn(async move {
            let stop = async {
                // a dropped sender is no stop
                if stop_rx.await.is_err() {
                    std::future::pending::<()>().await;
                }
            };
            let summary = console.expect(&task_options, stop).await;
            (console, summary)
        });
        let mut stop_tx = Some(stop_tx);
        let mut interrupted = None;
        let (console, summary) = loop {
            let done = py.detach(|| {
                rt.block_on(async { tokio::time::timeout(SIGNAL_CHECK, &mut task).await })
            });
            match done {
                Ok(Ok(result)) => break result,
                Ok(Err(e)) => {
                    // the task panicked or was cancelled: the console went with it
                    let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
                    *slot = Slot::Closed(Kept::default());
                    return Err(LinkError::new_err(format!("console wait: {e}")));
                }
                Err(_elapsed) => {
                    if interrupted.is_none()
                        && let Err(e) = py.check_signals()
                    {
                        interrupted = Some(e);
                        if let Some(tx) = stop_tx.take() {
                            _ = tx.send(());
                        }
                    }
                }
            }
        };
        self.put(console);
        if let Some(e) = interrupted {
            return Err(e);
        }
        let summary = summary.map_err(crate::errors::to_py)?;
        match summary.outcome {
            ExpectOutcome::Matched { line } => Ok(line),
            ExpectOutcome::FailedOn { index, line } => {
                let source = options
                    .fail_on
                    .get(index)
                    .map_or_else(String::new, |p| p.source().to_owned());
                let err = ExpectFailed::new_err(format!("`{source}` matched the line `{line}`"));
                let value = err.value(py);
                value.setattr("pattern", source)?;
                value.setattr("line", line)?;
                Err(err)
            }
            ExpectOutcome::Timeout => Err(Timeout::new_err(format!(
                "no line matched `{}` in {:.2} s",
                options.pattern.source(),
                options.timeout.as_secs_f64()
            ))),
            ExpectOutcome::Closed => {
                Err(LinkError::new_err("the dongle closed the console's stream"))
            }
            ExpectOutcome::Stopped => Err(PyKeyboardInterrupt::new_err(())),
        }
    }

    /// Sends `data` on TX: `str` as UTF-8, `bytes` as they are.
    fn send(&self, py: Python<'_>, data: &Bound<'_, PyAny>) -> PyResult<()> {
        let bytes = bytes_of(data)?;
        self.send_bytes(py, bytes)
    }

    /// Sends `line` and then `eol`.
    #[pyo3(signature = (line, eol="\n"))]
    fn sendline(&self, py: Python<'_>, line: &Bound<'_, PyAny>, eol: &str) -> PyResult<()> {
        let mut bytes = bytes_of(line)?;
        bytes.extend_from_slice(eol.as_bytes());
        self.send_bytes(py, bytes)
    }

    /// What the console received, as text without `\r`: bytes that are not UTF-8 read U+FFFD. The oldest bytes go
    /// once it holds more than `log_max` of `open()`: `dropped` counts them.
    #[getter]
    fn log(&self) -> PyResult<String> {
        self.read(|log, _, _| String::from_utf8_lossy(log).replace('\r', ""))
    }

    /// What the console received, as bytes.
    #[getter]
    fn log_bytes<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyBytes>> {
        let bytes = self.read(|log, _, _| log.to_vec())?;
        Ok(PyBytes::new(py, &bytes))
    }

    /// Bytes taken off the front of `log` to keep it within `log_max`.
    #[getter]
    fn dropped(&self) -> PyResult<u64> {
        self.read(|_, dropped, _| dropped)
    }

    /// Bytes received but lost on the way (the dongle's or the host's buffer was full).
    #[getter]
    fn lost(&self) -> PyResult<u64> {
        self.read(|_, _, lost| lost)
    }

    /// Closes the UART's streams; `log` stays readable. Closing twice is fine.
    fn close(&self) {
        let mut slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        if let Slot::Idle(console) = &mut *slot {
            // what arrived before the close stays in the log; a failed link has nothing more to give
            _ = console.drain();
            let kept = Kept {
                log: console.log().to_vec(),
                dropped: console.dropped(),
                lost: console.lost(),
            };
            *slot = Slot::Closed(kept);
        }
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    #[pyo3(signature = (*_args))]
    fn __exit__(&self, _args: &Bound<'_, pyo3::types::PyTuple>) -> bool {
        self.close();
        false
    }

    fn __repr__(&self) -> String {
        let slot = self.slot.lock().unwrap_or_else(|e| e.into_inner());
        match &*slot {
            Slot::Idle(c) => format!("Console(received={}, lost={})", c.received(), c.lost()),
            Slot::Busy => "Console(waiting)".to_owned(),
            Slot::Closed(_) => "Console(closed)".to_owned(),
        }
    }
}

impl Console {
    fn send_bytes(&self, py: Python<'_>, bytes: Vec<u8>) -> PyResult<()> {
        let rt = runtime()?;
        let mut console = self.take()?;
        let sent = py.detach(|| rt.block_on(console.send(&bytes)));
        self.put(console);
        sent.map_err(crate::errors::to_py)
    }
}

/// Opens `side` as a console: the line from [portwright_core::levels::Uart::line] with `baud` and `framing` over
/// it, keeping the last `log_max` bytes.
pub(crate) fn open(
    py: Python<'_>,
    shared: &Arc<Shared>,
    side: portwright_core::levels::Side,
    baud: Option<u32>,
    framing: Option<&str>,
    log_max: usize,
) -> PyResult<Console> {
    let framing = framing
        .map(portwright_core::console::line::parse_framing)
        .transpose()
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let log_max = NonZeroUsize::new(log_max)
        .ok_or_else(|| PyValueError::new_err("log_max must be at least 1 byte"))?;
    let console = shared.run(py, async move |d| {
        let uart = d.uart(side);
        let line = uart.line(baud, framing).await?;
        let (_, port) = uart.open(line).await?;
        Ok(core_console::Console::new(port, log_max))
    })?;
    Ok(Console::new(shared, console))
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Console>()?;
    m.add("ExpectFailed", m.py().get_type::<ExpectFailed>())?;
    Ok(())
}
