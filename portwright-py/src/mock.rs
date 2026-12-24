//! `portwright.mock.MockDevice`: portwright-core's in-process mock (CORE-3) from Python, so scripts and their tests run
//! without a dongle. It answers with the firmware's rules (VBUS guard, settings, ...); the meter shows what the
//! test sets, or what a bench scene's device under test draws (CORE-17).

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use portwright_core::FirmwareVariant;
use portwright_core::mock::scene::{Scene, UnknownScene};
use pyo3::exceptions::PyValueError;

use portwright_core::api::{DataPath, MeterReading, MeterTotals, SwitchPosition};
use portwright_core::can::frame_text;
use portwright_core::levels::Side;
use portwright_core::mock::can::{CanFrame, Port as CanSide};
use portwright_core::mock::{self, MockDeviceExt as _};
use portwright_core::names;
use pyo3::prelude::*;
use ww_si::{Coulomb, Joule, Prefix, Second};

use crate::calls::{Face, Reply};
use crate::errors::to_py;
use crate::values::{PyVbusMode, amps, milli, volts};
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

    fn open_on(slf: Py<Self>, face: Face, py: Python<'_>, lock_wait: Option<f64>) -> Reply {
        let options = lock_wait
            .map(|wait| crate::lock::options(py, wait, None))
            .transpose()?;
        face.wait(py, async move {
            let inner = &slf.get().inner;
            let opened = match &options {
                None => inner.open().await,
                Some(options) => {
                    portwright_core::Dongle::open_entry_with(inner.entry(), options).await
                }
            };
            let dongle = opened.map_err(to_py)?;
            Ok(PyDongle::new(face, dongle, Some(slf.into_any())))
        })
    }
}

#[pymethods]
impl MockDevice {
    /// Starts a mock dongle in its state at boot, or with `scene` on its receptacle (`MockDevice.scenes()`: a
    /// charging phone, a booting board, an I2C sensor) as a board with a release firmware. `path` names it
    /// (each mock needs its own, one is made up). `variant` is its firmware: `standard`, or `lab`, which has CAN. `uptime` is
    /// how long it has run already, in s: the device times count from its start.
    #[new]
    #[pyo3(signature = (path=None, scene=None, variant="standard", uptime=0.0))]
    fn py_new(
        path: Option<String>,
        scene: Option<&str>,
        variant: &str,
        uptime: f64,
    ) -> PyResult<Self> {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = path.unwrap_or_else(|| format!("py/{}", NEXT.fetch_add(1, Ordering::Relaxed)));
        let firmware_variant = FirmwareVariant::from_name(variant).ok_or_else(|| {
            PyValueError::new_err(format!("no firmware variant {variant:?}: standard or lab"))
        })?;
        let uptime = Duration::try_from_secs_f64(uptime)
            .map_err(|e| PyValueError::new_err(format!("uptime: {e}")))?;
        let mut state = match scene {
            Some(name) => {
                let scene: Scene = name
                    .parse()
                    .map_err(|e: UnknownScene| PyValueError::new_err(e.to_string()))?;
                scene.state()
            }
            None => mock::MockState::default(),
        };
        if !uptime.is_zero() {
            state.set_uptime(uptime);
        }
        let inner = mock::MockDevice::start_with(
            &path,
            mock::MockState {
                firmware_variant,
                ..state
            },
        );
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
    fn open(slf: Py<Self>, py: Python<'_>, lock_wait: Option<f64>) -> Reply {
        Self::open_on(slf, Face::Blocking, py, lock_wait)
    }

    /// A `Dongle` for asyncio on this mock, as `portwright.aio.open` gives: `async with await mock.open_async() as pw`.
    #[pyo3(signature = (lock_wait=None))]
    fn open_async(slf: Py<Self>, py: Python<'_>, lock_wait: Option<f64>) -> Reply {
        Self::open_on(slf, Face::Asyncio, py, lock_wait)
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
            vbus_in: volts(voltage, "voltage")?,
            current: amps(current, "current")?,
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
            peak_current: amps(peak_current, "peak_current")?,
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

    /// A finger presses the button for `held` s, 0.06 or longer, and lets go of it.
    #[pyo3(signature = (held=0.1))]
    fn click_button(&self, py: Python<'_>, held: f64) -> PyResult<()> {
        let held_ms = u32::try_from(milli(held, "held")?)
            .map_err(|_| PyValueError::new_err(format!("held must be >= 0, not {held}")))?;
        self.with(py, move |s| s.click_button(held_ms))
    }

    /// A finger presses the button and stays on it, until `release_button()`.
    fn press_button(&self, py: Python<'_>) -> PyResult<()> {
        self.with(py, |s| s.press_button())
    }

    fn release_button(&self, py: Python<'_>) -> PyResult<()> {
        self.with(py, |s| s.release_button())
    }

    /// Moves the slide switch to `"A"` or `"B"`.
    fn move_switch(&self, py: Python<'_>, to: &str) -> PyResult<()> {
        let to = match to {
            "A" => SwitchPosition::A,
            "B" => SwitchPosition::B,
            _ => {
                return Err(PyValueError::new_err(format!(
                    "switch position \"A\" or \"B\", not {to:?}"
                )));
            }
        };
        self.with(py, move |s| s.move_switch(to))
    }

    /// The device under test puts the pin `pin` (`"sbu1"`, `"h0"`, ...) to a level. A plug pin needs VIO.
    fn drive_pin(&self, py: Python<'_>, pin: &str, high: bool) -> PyResult<()> {
        let banks = [mock::Bank::Plug, mock::Bank::Header];
        let pins = banks.into_iter().flat_map(|b| (0..4).map(move |i| (b, i)));
        let found = pins.filter(|(bank, i)| bank.pin(*i).is_some()).find(|at| {
            let side = match at.0 {
                mock::Bank::Plug => Side::Plug,
                mock::Bank::Header => Side::Header,
            };
            names::gpio_pin((side, at.1)) == pin
        });
        let Some((bank, index)) = found else {
            let why = format!("pin \"sbu1\", \"sbu2\" or \"h0\" to \"h3\", not {pin:?}");
            return Err(PyValueError::new_err(why));
        };
        self.with(py, move |s| s.drive_pin(bank, index, high))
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

    /// The second node on the bus of `port`, `"plug"` or `"header"`: `connected`, it acknowledges what the dongle sends;
    /// with `answers` it sends each data frame back on the next ID.
    #[pyo3(signature = (port, connected=true, answers=true))]
    fn set_can_node(
        &self,
        py: Python<'_>,
        port: &str,
        connected: bool,
        answers: bool,
    ) -> PyResult<()> {
        let port = can_port(port)?;
        self.with(py, move |s| {
            let node = &mut s.can[port as usize].node;
            (node.connected, node.answers) = (connected, answers);
        })
    }

    /// The second node on the bus of `port` sends `frame`, as `cansend` takes it.
    fn can_node_sends(&self, py: Python<'_>, port: &str, frame: &str) -> PyResult<()> {
        let port = can_port(port)?;
        let frame = frame_text::parse(frame).map_err(|e| PyValueError::new_err(e.to_string()))?;
        self.with(py, move |s| {
            let frame = CanFrame {
                id: frame.id,
                kind: frame.kind,
                data: frame.data.as_slice().to_vec(),
            };
            s.can_node_sends(port, frame, 0);
        })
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

fn can_port(name: &str) -> PyResult<CanSide> {
    match name {
        "plug" => Ok(CanSide::Plug),
        "header" => Ok(CanSide::Header),
        _ => Err(PyValueError::new_err(format!(
            "CAN port \"plug\" or \"header\", not {name:?}"
        ))),
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<MockDevice>()
}
