//! `meter.record()` as a `pandas.DataFrame`. pandas is an optional extra of the package: only this asks for it.

use portwright_core::meter_readings::RecordedReading;
use portwright_core::reading_power_w;
use pyo3::exceptions::PyImportError;
use pyo3::prelude::*;
use pyo3::types::PyDict;

/// `pandas.DataFrame`, or an `ImportError` that names the extra.
pub(crate) fn constructor(py: Python<'_>) -> PyResult<Py<PyAny>> {
    let pandas = py.import("pandas").map_err(|e| {
        if !e.is_instance_of::<PyImportError>(py) {
            return e;
        }
        let missing = PyImportError::new_err(format!(
            "meter.record() needs pandas: install `portwright[pandas]` ({e})"
        ));
        missing.set_cause(py, Some(e));
        missing
    })?;
    pandas.getattr("DataFrame").map(Bound::unbind)
}

/// A recording on its way to Python, where it becomes a data frame.
pub(crate) struct Frame {
    pub(crate) data_frame: Py<PyAny>,
    pub(crate) rows: Vec<RecordedReading>,
}

impl<'py> IntoPyObject<'py> for Frame {
    type Target = PyAny;
    type Output = Bound<'py, PyAny>;
    type Error = PyErr;

    fn into_pyobject(self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        let column = |value: fn(&RecordedReading) -> f64| -> Vec<f64> {
            self.rows.iter().map(value).collect()
        };
        let columns = PyDict::new(py);
        columns.set_item("time", column(|r| r.time_s))?;
        columns.set_item("voltage", column(|r| r.reading.vbus_in.to_f64()))?;
        columns.set_item("current", column(|r| r.reading.current.to_f64()))?;
        columns.set_item("power", column(|r| reading_power_w(&r.reading)))?;
        self.data_frame.bind(py).call1((columns,))
    }
}
