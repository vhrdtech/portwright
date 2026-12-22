//! `uart.plug.open()`: a UART as a device's console (CORE-9) over [portwright_core::console::Console]. A call takes
//! the console out of its [Slot] and puts it back, also when it is stopped.

use std::num::NonZeroUsize;
use std::sync::Arc;

use portwright_core::console::expect::{ExpectOptions, ExpectOutcome, Pattern};
use portwright_core::console::{self as core_console, escape};
use pyo3::create_exception;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBytes, PyTuple};

use crate::Shared;
use crate::calls::{Nothing, Reply};
use crate::errors::{LinkError, PortwrightError, Timeout, to_py};
use crate::slot::{Held, Slot, State};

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

/// What a closed console had received.
pub(crate) struct Kept {
    log: Vec<u8>,
    dropped: u64,
    lost: u64,
}

/// A UART kept open as the console of the device under test: it keeps what it receives, and `expect` waits for a
/// line, starting after the line the last `expect` matched, so a line that came before the call is found too.
#[pyclass(name = "Console", module = "portwright", frozen)]
pub(crate) struct Console {
    /// The dongle it runs on, whose link it keeps alive.
    shared: Arc<Shared>,
    slot: Slot<core_console::Console, Kept>,
}

fn in_use() -> PyErr {
    LinkError::new_err("the console is in use by another call")
}

impl Console {
    /// Takes the console out for a call.
    fn take(&self) -> PyResult<Held<core_console::Console, Kept>> {
        self.slot
            .take()
            .map_err(|_in_use| in_use())?
            .ok_or_else(|| LinkError::new_err("the console was closed"))
    }

    /// Runs `f` on the log, the dropped and the lost bytes, of the drained console or of the closed one.
    fn read<T>(&self, f: impl FnOnce(&[u8], u64, u64) -> T) -> PyResult<T> {
        self.slot.with(|state| match state {
            State::Idle(c) => {
                c.drain().map_err(to_py)?;
                Ok(f(c.log(), c.dropped(), c.lost()))
            }
            State::Closed(k) => Ok(f(&k.log, k.dropped, k.lost)),
            State::Busy => Err(in_use()),
        })
    }

    fn send_bytes(&self, py: Python<'_>, bytes: Vec<u8>) -> Reply {
        let mut console = self.take()?;
        self.shared.face().call(py, async move {
            console.send(&bytes).await.map_err(to_py)?;
            Ok(Nothing)
        })
    }
}

/// The line `expect` waited for, or the exception that says why there is none.
fn matched(outcome: ExpectOutcome, options: &ExpectOptions) -> PyResult<String> {
    match outcome {
        ExpectOutcome::Matched { line } => Ok(line),
        ExpectOutcome::FailedOn { index, line } => {
            let source = options
                .fail_on
                .get(index)
                .map_or_else(String::new, |p| p.source().to_owned());
            let err = ExpectFailed::new_err(format!("`{source}` matched the line `{line}`"));
            Python::attach(|py| {
                let value = err.value(py);
                value.setattr("pattern", source)?;
                value.setattr("line", line)
            })?;
            Err(err)
        }
        ExpectOutcome::Timeout => Err(Timeout::new_err(format!(
            "no line matched `{}` in {:.2} s",
            options.pattern.source(),
            options.timeout.as_secs_f64()
        ))),
        ExpectOutcome::Closed => Err(LinkError::new_err("the dongle closed the console's stream")),
        // never seen: the interrupt or the cancellation that stopped the wait is
        ExpectOutcome::Stopped => Err(LinkError::new_err("the wait was stopped")),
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
    ) -> Reply {
        let timeout = crate::levels::duration(timeout, "timeout")?;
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
        let mut console = self.take()?;
        self.shared.face().wait_with(py, |stop| async move {
            let summary = console.expect(&options, stop.asked()).await;
            matched(summary.map_err(to_py)?.outcome, &options)
        })
    }

    /// Sends `data` on TX: `str` as UTF-8, `bytes` as they are.
    fn send(&self, py: Python<'_>, data: &Bound<'_, PyAny>) -> Reply {
        let bytes = bytes_of(data)?;
        self.send_bytes(py, bytes)
    }

    /// Sends `line` and then `eol`.
    #[pyo3(signature = (line, eol="\n"))]
    fn sendline(&self, py: Python<'_>, line: &Bound<'_, PyAny>, eol: &str) -> Reply {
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
        self.slot.with(|state| {
            if let State::Idle(console) = state {
                // what arrived before the close stays in the log; a failed link has nothing more to give
                _ = console.drain();
                *state = State::Closed(Kept {
                    log: console.log().to_vec(),
                    dropped: console.dropped(),
                    lost: console.lost(),
                });
            }
        });
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    #[pyo3(signature = (*_args))]
    fn __exit__(&self, _args: &Bound<'_, PyTuple>) -> bool {
        self.close();
        false
    }

    fn __repr__(&self) -> String {
        self.slot.with(|state| match state {
            State::Idle(c) => format!("Console(received={}, lost={})", c.received(), c.lost()),
            State::Busy => "Console(waiting)".to_owned(),
            State::Closed(_) => "Console(closed)".to_owned(),
        })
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
) -> Reply {
    let framing = framing
        .map(portwright_core::console::line::parse_framing)
        .transpose()
        .map_err(|e| PyValueError::new_err(e.to_string()))?;
    let log_max = NonZeroUsize::new(log_max)
        .ok_or_else(|| PyValueError::new_err("log_max must be at least 1 byte"))?;
    let opened_on = shared.clone();
    shared.run(py, move |d| async move {
        let uart = d.uart(side);
        let line = uart.line(baud, framing).await?;
        let (_, port) = uart.open(line).await?;
        Ok(Console {
            shared: opened_on,
            slot: Slot::new(core_console::Console::new(port, log_max)),
        })
    })
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Console>()?;
    m.add("ExpectFailed", m.py().get_type::<ExpectFailed>())?;
    Ok(())
}
