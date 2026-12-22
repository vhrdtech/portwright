//! `portwright.mock.MockDevice`: portwright-core's in-process mock (CORE-3) from Python, so scripts and their tests run
//! without a dongle. It answers with the firmware's rules (VBUS guard, settings, ...); the meter shows what the
//! test sets, or what a bench scene's device under test draws (CORE-17).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use portwright_core::mock::scene::{Scene, UnknownScene};
use pyo3::exceptions::PyValueError;

use portwright_core::api::{DataPath, MeterReading, MeterTotals};
use portwright_core::mock;
use pyo3::prelude::*;
use ww_si::{Ampere, Coulomb, Joule, Prefix, Second, Volt};

use crate::values::{PyVbusMode, milli};
use crate::{PyDongle, block_on};

/// A mock dongle in this process, running until it and the dongles opened on it are garbage-collected. `open()`
/// gives a `Dongle` on it.
#[pyclass(
    name = "MockDevice",
    module = "portwright.mock",
    frozen,
    skip_from_py_object
)]
pub(crate) struct MockDevice {
    inner: mock::MockDevice,
}

impl MockDevice {
    fn with<R: Send + 'static>(
        &self,
        py: Python<'_>,
        f: impl FnOnce(&mut mock::MockState) -> R + Send + 'static,
    ) -> PyResult<R> {
        block_on(py, async { Ok(self.inner.with(f).await) })
    }
}

#[pymethods]
impl MockDevice {
    /// Starts a mock dongle in its state at boot, or with `scene` on its receptacle (`MockDevice.scenes()`: a
    /// charging phone, a booting board, an I2C sensor) as a board with a release firmware. `path` names it
    /// (each mock needs its own, one is made up).
    #[new]
    #[pyo3(signature = (path=None, scene=None))]
    fn py_new(path: Option<String>, scene: Option<&str>) -> PyResult<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = path.unwrap_or_else(|| format!("py/{}", NEXT.fetch_add(1, Ordering::Relaxed)));
        let inner = match scene {
            Some(name) => {
                let scene: Scene = name
                    .parse()
                    .map_err(|e: UnknownScene| PyValueError::new_err(e.to_string()))?;
                mock::MockDevice::start_scene(&path, scene)
            }
            None => mock::MockDevice::start(&path),
        };
        Ok(MockDevice { inner })
    }

    /// The names of the bench scenes.
    #[staticmethod]
    fn scenes() -> Vec<&'static str> {
        Scene::ALL.iter().map(|s| s.name()).collect()
    }

    /// The scene on the receptacle, `None` for a mock without one.
    #[getter]
    fn scene(&self, py: Python<'_>) -> PyResult<Option<&'static str>> {
        self.with(py, |s| s.scene.as_ref().map(|sc| sc.scene.name()))
    }

    /// Moves the scene on by `seconds`, as if the bench sat that long: the device under test draws, the totals
    /// count, a board boots. The scene clock moves only so, or while a host observes; a mock without a scene stays.
    fn advance(&self, py: Python<'_>, seconds: f64) -> PyResult<()> {
        let by = Duration::try_from_secs_f64(seconds)
            .map_err(|e| PyValueError::new_err(format!("seconds: {e}")))?;
        block_on(py, async {
            self.inner.advance(by).await;
            Ok(())
        })
    }

    /// A `Dongle` on this mock; it keeps the mock running while it is open.
    ///
    /// A mock is not locked unless `lock_wait` (seconds) is given: then it is opened as `portwright.open` does,
    /// waiting that long for a job holding it (`lock()`) and raising `Locked` after.
    #[pyo3(signature = (lock_wait=None))]
    fn open(slf: &Bound<'_, Self>, lock_wait: Option<f64>) -> PyResult<PyDongle> {
        let py = slf.py();
        let inner = &slf.get().inner;
        let dongle = match lock_wait {
            None => block_on(py, inner.open())?,
            Some(wait) => {
                let options = crate::lock::options(py, wait, None)?;
                block_on(
                    py,
                    portwright_core::Dongle::open_entry_with(inner.entry(), &options),
                )?
            }
        };
        Ok(PyDongle::new(dongle, Some(slf.clone().into_any().unbind())))
    }

    /// Holds this mock for a job, as `portwright.lock()` holds a dongle: `with mock.lock(): ...`. Raises `Locked` after
    /// `wait` seconds when another lock holds it.
    #[pyo3(signature = (wait=0.0, label=None))]
    fn lock(
        &self,
        py: Python<'_>,
        wait: f64,
        label: Option<String>,
    ) -> PyResult<crate::lock::PyLock> {
        let options = crate::lock::options(py, wait, label)?;
        crate::lock::PyLock::take(py, self.inner.entry(), options)
    }

    /// What the meter reads from now on: VBUS_IN in V, current in A.
    fn set_reading(&self, py: Python<'_>, voltage: f64, current: f64) -> PyResult<()> {
        let reading = MeterReading {
            vbus_in: Volt::milli(milli(voltage, "voltage")?),
            current: Ampere::milli(milli(current, "current")?),
        };
        self.with(py, move |s| s.reading = reading)
    }

    /// The meter's totals: charge in C, energy in J, peak current in A, over `since` s.
    fn set_totals(
        &self,
        py: Python<'_>,
        charge: f64,
        energy: f64,
        peak_current: f64,
        since: f64,
    ) -> PyResult<()> {
        let totals = MeterTotals {
            charge: Coulomb::new(Prefix::Milli, milli(charge, "charge")?),
            energy: Joule::new(Prefix::Milli, milli(energy, "energy")?),
            peak_current: Ampere::milli(milli(peak_current, "peak_current")?),
            since: Second::milli(milli(since, "since")?),
        };
        self.with(py, move |s| s.totals = totals)
    }

    /// Makes the next settings write (or `reset`) fail as the real store does: code 1 flash failure, 2 a newer
    /// firmware's record, 3 a record too big; `None` clears it.
    #[pyo3(signature = (code=None))]
    fn set_settings_fault(&self, py: Python<'_>, code: Option<u32>) -> PyResult<()> {
        self.with(py, move |s| s.settings_fault = code)
    }

    /// The voltages in V the target holds SBU1 and SBU2 at, over what the scene's board does.
    fn set_target_level(&self, py: Python<'_>, sbu1: f64, sbu2: f64) -> PyResult<()> {
        let mv = |volts: f64, what: &str| {
            u16::try_from(milli(volts, what)?)
                .map_err(|_| PyValueError::new_err(format!("{what} out of range: {volts}")))
        };
        let lines_mv = [mv(sbu1, "sbu1")?, mv(sbu2, "sbu2")?];
        self.with(py, move |s| s.target.lines_mv = Some(lines_mv))
    }

    /// The plug VBUS mode the mock holds.
    #[getter]
    fn plug_vbus_mode(&self, py: Python<'_>) -> PyResult<PyVbusMode> {
        self.with(py, |s| PyVbusMode(s.plug_vbus_mode.clone()))
    }

    /// Plug VBUS switched off and on by `vbus_cycle` so far.
    #[getter]
    fn vbus_cycles(&self, py: Python<'_>) -> PyResult<u32> {
        self.with(py, |s| s.vbus_cycles)
    }

    /// Plug VBUS dropouts by `pulse` so far.
    #[getter]
    fn vbus_pulses(&self, py: Python<'_>) -> PyResult<u32> {
        self.with(py, |s| s.vbus_pulses)
    }

    #[getter]
    fn data_connected(&self, py: Python<'_>) -> PyResult<bool> {
        self.with(py, |s| matches!(s.plug_data, DataPath::Connected))
    }

    #[getter]
    fn relay(&self, py: Python<'_>) -> PyResult<bool> {
        self.with(py, |s| s.relay)
    }

    /// `leds.identify` calls so far.
    #[getter]
    fn identified(&self, py: Python<'_>) -> PyResult<u32> {
        self.with(py, |s| s.identified)
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<MockDevice>()
}
