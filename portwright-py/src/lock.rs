//! `portwright.lock()`: the host lock of a dongle (CORE-8) for a job, and the options every `open` takes it with.

use std::sync::Mutex;
use std::time::Duration;

use portwright_core::DeviceEntry;
use portwright_core::lock::{self, DongleLock, LockOptions};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyAny;

use crate::block_on;

/// What the lock of `wait` seconds is called to the ones it keeps out: `label`, or the script's command line.
pub(crate) fn options(py: Python<'_>, wait: f64, label: Option<String>) -> PyResult<LockOptions> {
    let wait = Duration::try_from_secs_f64(wait)
        .map_err(|e| PyValueError::new_err(format!("wait: {e}")))?;
    let label = match label {
        Some(label) => label,
        None => {
            let argv: Vec<String> = py.import("sys")?.getattr("argv")?.extract()?;
            format!("python {}", argv.join(" "))
        }
    };
    Ok(LockOptions::new(wait, label))
}

/// A dongle held for a job: nobody else opens it until `release()` or the end of the `with` block. Scripts and `pw`
/// commands the job starts know they run under it.
#[pyclass(name = "Lock", module = "portwright", frozen)]
pub(crate) struct PyLock {
    held: Mutex<Option<DongleLock>>,
    serial: String,
    /// `PORTWRIGHT_LOCKED` before this lock set it, to put back.
    outer_env: Option<String>,
}

impl PyLock {
    /// Takes the job lock of `entry`; the process's environment says it runs under the lock from now on.
    pub(crate) fn take(
        py: Python<'_>,
        entry: DeviceEntry,
        options: LockOptions,
    ) -> PyResult<PyLock> {
        let held = block_on(py, async move {
            DongleLock::acquire_job(&entry, &options).await
        })?;
        let environ = py.import("os")?.getattr("environ")?;
        let outer_env: Option<String> =
            environ.call_method1("get", (lock::ENV_HELD,))?.extract()?;
        environ.set_item(lock::ENV_HELD, lock::env_held_with(held.key()))?;
        Ok(PyLock {
            serial: held.key().to_owned(),
            held: Mutex::new(Some(held)),
            outer_env,
        })
    }
}

#[pymethods]
impl PyLock {
    /// The key the dongle is locked under: its serial number.
    #[getter]
    fn serial(&self) -> String {
        self.serial.clone()
    }

    /// Lets go of the dongle. Releasing twice is fine.
    fn release(&self, py: Python<'_>) -> PyResult<()> {
        let held = self.held.lock().unwrap_or_else(|e| e.into_inner()).take();
        if held.is_none() {
            return Ok(());
        }
        drop(held);
        let environ = py.import("os")?.getattr("environ")?;
        match &self.outer_env {
            Some(outer) => environ.set_item(lock::ENV_HELD, outer)?,
            None => _ = environ.call_method1("pop", (lock::ENV_HELD, py.None()))?,
        }
        Ok(())
    }

    fn __enter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    #[pyo3(signature = (*_args))]
    fn __exit__(&self, py: Python<'_>, _args: &Bound<'_, pyo3::types::PyTuple>) -> PyResult<bool> {
        self.release(py)?;
        Ok(false)
    }

    fn __repr__(&self) -> String {
        format!("Lock(serial={:?})", self.serial)
    }
}

/// Holds a dongle for a job: `with portwright.lock(): ...`. The dongle is the only one connected, or the one
/// `selector` picks (as `open` takes it). Waits up to `wait` seconds while another job holds it, then raises `Locked`.
#[pyfunction]
#[pyo3(name = "lock", signature = (selector=None, wait=0.0, label=None))]
pub(crate) fn lock_dongle(
    py: Python<'_>,
    selector: Option<&Bound<'_, PyAny>>,
    wait: f64,
    label: Option<String>,
) -> PyResult<PyLock> {
    let selector = crate::selector(selector)?;
    let options = options(py, wait, label)?;
    let entry = block_on(py, async move {
        let entries = portwright_core::device::list().await?;
        portwright_core::device::select(&entries, selector.as_ref()).cloned()
    })?;
    PyLock::take(py, entry, options)
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyLock>()?;
    m.add_function(wrap_pyfunction!(lock_dongle, m)?)?;
    Ok(())
}
