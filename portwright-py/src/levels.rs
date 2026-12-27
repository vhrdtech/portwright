//! The levels of a dongle as Python objects (`pw.power`, `pw.meter`, ...), each a thin layer over the typed facade
//! of `portwright_core::levels`: arguments in SI floats, results as the classes of [crate::values].

use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use portwright_core::api::{ButtonAction, DataPath, SwdPort, SwdSession, VbusMode};
use portwright_core::client::observe::{PowerMeterObserve, on_change, periodic};
use portwright_core::levels::Side;
use portwright_core::meter_readings::MeterReadings;
use portwright_core::names;
use portwright_core::usb::{UsbId, UsbWait, WaitResult};
use portwright_core::vbus;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::PyTuple;
use ww_si::Second;

use crate::Shared;
use crate::calls::{Face, Reply};
use crate::errors::to_py;
use crate::feed::{Source, iterator};
use crate::frame::Frame;
use crate::values::{
    Deadband, PyVbusMode, Reading, TargetLevel, Totals, UartConfig, VbusPulse, VbusStatus, amps,
    delay_of_trip, milli, volts,
};

/// A duration in s as a [Duration], refused when negative or not finite.
pub(crate) fn duration(s: f64, what: &str) -> PyResult<Duration> {
    Duration::try_from_secs_f64(s)
        .map_err(|_| PyValueError::new_err(format!("{what} must be a duration in s >= 0, not {s}")))
}

/// A duration in s as the firmware's integer-millisecond [Second].
fn seconds(s: f64, what: &str) -> PyResult<Second> {
    duration(s, what)?;
    milli(s, what)?;
    Ok(vbus::milliseconds(s))
}

/// A duration in s as whole microseconds, the unit of the timed cycles (FW-32).
fn micro_seconds(s: f64, what: &str) -> PyResult<Second> {
    duration(s, what)?;
    milli(s * 1000.0, what)?;
    Ok(vbus::microseconds(s))
}

/// The mode `on(max_voltage, trip, trip_delay)` asks for: `ForceOn`, or `Auto` with a current limit.
fn on_mode(max_voltage: f64, trip: Option<f64>, trip_delay: f64) -> PyResult<VbusMode> {
    milli(max_voltage, "max_voltage")?;
    let trip_delay = delay_of_trip(trip_delay)?;
    Ok(match trip {
        None if !trip_delay.is_zero() => {
            return Err(PyValueError::new_err("trip_delay needs trip"));
        }
        None => vbus::force_on(max_voltage),
        Some(max_current) => {
            milli(max_current, "trip")?;
            milli(max_voltage * max_current, "max_voltage x trip")?;
            vbus::auto_delayed(max_voltage, max_current, trip_delay)
        }
    })
}

/// A level object of a dongle: a class that holds the [Shared] link and nothing else.
macro_rules! level {
    ($(#[$doc:meta])* $name:ident, $py:literal) => {
        $(#[$doc])*
        #[pyclass(name = $py, module = "portwright", frozen, skip_from_py_object)]
        pub(crate) struct $name {
            shared: std::sync::Arc<$crate::Shared>,
        }

        impl $name {
            pub(crate) fn new(shared: &std::sync::Arc<$crate::Shared>) -> Self {
                Self { shared: shared.clone() }
            }
        }
    };
}
pub(crate) use level;

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// Plug VBUS to the DUT (switch U601), as `pw power` drives it. `on`, `off` and `cycle` answer the state the switch
    /// ended up in: check `.on` (a trip or a fault is not an exception).
    Power,
    "Power"
);

#[pymethods]
impl Power {
    /// Switches VBUS on: `ForceOn` up to `max_voltage` (V), or with `trip` (A) `Auto`, cut above that current. For
    /// `trip_delay` s after each switch-on, 0 to 1, the current is not judged, so the input capacitors of the DUT do
    /// not trip a low limit. With `off_after` (s, 1 to 86400) the plug goes off by itself after that time, as
    /// `power.off_after` sets it; without it a time set earlier goes on. Answers once the firmware has judged the
    /// load, about 0.1 s after the delay.
    #[pyo3(signature = (max_voltage=vbus::DEFAULT_MAX_VOLTAGE_V, trip=None, trip_delay=0.0, off_after=None))]
    fn on(
        &self,
        py: Python<'_>,
        max_voltage: f64,
        trip: Option<f64>,
        trip_delay: f64,
        off_after: Option<f64>,
    ) -> Reply {
        let mode = on_mode(max_voltage, trip, trip_delay)?;
        let off_after = off_after.map(|s| duration(s, "off_after")).transpose()?;
        self.shared.run(py, move |d| async move {
            let plug = d.plug();
            let judged = match off_after {
                None => plug.switch_on(mode).await?,
                some => {
                    let set = plug.with_off_after(some, plug.switch_on(mode)).await?;
                    set.answer
                }
            };
            Ok(VbusStatus::from(judged))
        })
    }

    /// The time (s) until the plug goes off by itself, `None` for never. Set it to 1 to 86400 s to start or renew
    /// it, to `None` to end it. The dongle counts, so the plug also goes off when the program is gone. Then the PD
    /// source ends, VBUS goes off, and `state` is `"time_up"`. `off()` and a restart of the dongle end the time.
    #[getter]
    fn off_after(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            let left = d.plug().vbus_off_after().await?;
            Ok(left.map(|left| left.as_secs_f64()))
        })
    }

    /// Sets `off_after`: what an assignment does, as a call that asyncio can await.
    fn set_off_after(&self, py: Python<'_>, off_after: Option<f64>) -> Reply {
        let after = off_after.map(|s| duration(s, "off_after")).transpose()?;
        self.shared.act(py, move |d| async move {
            d.plug().set_vbus_off_after(after).await
        })
    }

    #[setter(off_after)]
    fn assign_off_after(&self, py: Python<'_>, off_after: Option<f64>) -> PyResult<()> {
        self.shared
            .assign("set_off_after", || self.set_off_after(py, off_after))
    }

    fn off(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.plug().set_vbus_mode(VbusMode::ForceOff).await?;
            d.plug().vbus().await.map(VbusStatus::from)
        })
    }

    /// Off for `off` s, then back to the mode it was in; `release_sbu` takes the SBU lines to Hi-Z first so nothing
    /// on them back-powers the DUT. With `after` the off edge comes that many s after the call, timed by the
    /// dongle (firmware with wire w2.2). Answers once VBUS is back and the firmware has judged the load, as `on`.
    #[pyo3(signature = (off=0.5, release_sbu=false, after=None))]
    fn cycle(&self, py: Python<'_>, off: f64, release_sbu: bool, after: Option<f64>) -> Reply {
        let off = seconds(off, "off")?;
        let after = after.map(|a| micro_seconds(a, "after")).transpose()?;
        self.shared.run(py, move |d| async move {
            d.plug()
                .cycle_judged(off, release_sbu, after)
                .await
                .map(VbusStatus::from)
        })
    }

    /// A VBUS dropout of `off` s, 10e-6 to 1, `after` s from the call, both edges from the dongle's timer. Answers
    /// once VBUS is back, with the edges as the timer counted them.
    #[pyo3(signature = (off=0.001, after=None))]
    fn pulse(&self, py: Python<'_>, off: f64, after: Option<f64>) -> Reply {
        let off = micro_seconds(off, "off")?;
        let after = after.map(|a| micro_seconds(a, "after")).transpose()?;
        self.shared.run(py, move |d| async move {
            d.plug().vbus_pulse(off, after).await.map(VbusPulse::from)
        })
    }

    /// The switch's state now.
    #[getter]
    fn state(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.plug().vbus().await.map(VbusStatus::from)
        })
    }

    /// The mode the firmware drives it in.
    #[getter]
    fn mode(&self, py: Python<'_>) -> Reply {
        self.shared.run(
            py,
            |d| async move { d.plug().vbus_mode().await.map(PyVbusMode) },
        )
    }

    /// Sets `mode`: what an assignment does, as a call that asyncio can await.
    fn set_mode(&self, py: Python<'_>, mode: PyVbusMode) -> Reply {
        self.shared.act(
            py,
            move |d| async move { d.plug().set_vbus_mode(mode.0).await },
        )
    }

    #[setter(mode)]
    fn assign_mode(&self, py: Python<'_>, mode: PyVbusMode) -> PyResult<()> {
        self.shared.assign("set_mode", || self.set_mode(py, mode))
    }
}

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// The power meter on the receptacle VBUS: voltage, current to the DUT, power, totals.
    Meter,
    "Meter"
);

#[pymethods]
impl Meter {
    /// One reading, averaged over the meter window.
    fn read(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.meter().reading().await.map(|r| Reading::new(&r, None))
        })
    }

    /// Readings as an iterator: one every `interval` s, or with `on_change` only when the reading moves beyond the
    /// deadband (at most one per `interval`), or with `samples` every ADC sample (~1.4 kHz, in batches at most
    /// `interval` old, each with its device time `t`). Stops after `count` readings, or never; `close()` it (or use
    /// `with`) to stop early. Ctrl-C works while it waits.
    #[pyo3(signature = (interval=0.5, count=None, on_change=false, samples=false))]
    fn watch(
        &self,
        py: Python<'_>,
        interval: f64,
        count: Option<u64>,
        on_change: bool,
        samples: bool,
    ) -> Reply {
        let interval = duration(interval, "interval")?;
        if on_change && samples {
            return Err(PyValueError::new_err(
                "on_change and samples don't go together",
            ));
        }
        let shared = self.shared.clone();
        self.shared.run(py, move |d| async move {
            let observer = if samples {
                d.meter().observe_samples(interval).await?
            } else {
                let mode = if on_change {
                    self::on_change(interval)
                } else {
                    periodic(interval)
                };
                d.meter()
                    .observe(PowerMeterObserve::default().reading(mode))
                    .await?
            };
            let source = WatchSource {
                readings: MeterReadings::new(observer),
                remaining: count,
            };
            Ok(MeterWatch::new(shared, source))
        })
    }

    /// Records `seconds` of readings as a `pandas.DataFrame` (needs the extra `portwright[pandas]`): one row per
    /// `interval` s, each the mean over it, or with `interval=0` every ADC sample (~1.4 kHz). Columns: `time` (s, by
    /// the dongle's clock, from 0), `voltage` (V), `current` (A), `power` (W). A lost link raises `LinkError`.
    #[pyo3(signature = (seconds, interval=0.1))]
    fn record(&self, py: Python<'_>, seconds: f64, interval: f64) -> Reply {
        let span = duration(seconds, "seconds")?;
        let every = duration(interval, "interval")?;
        // before the recording: a missing pandas must not cost its rows
        let data_frame = crate::frame::constructor(py)?;
        self.shared.wait(py, move |d| async move {
            let rows = d.meter().record(span, every).await?;
            Ok(Frame { data_frame, rows })
        })
    }

    /// Charge, energy and peak current since boot or `reset_totals()`.
    fn totals(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.meter().totals().await.map(|t| Totals::from(&t))
        })
    }

    /// Measures `duration` s of the meter's clock (a multiple of 0.1 s, at least that): zeroes the totals, waits and
    /// returns them. `since` is the measured time.
    fn measure(&self, py: Python<'_>, duration: f64) -> Reply {
        let span = self::duration(duration, "duration")?;
        self.shared.wait(py, move |d| async move {
            d.meter()
                .measure_for(span, MEASURE_TICK)
                .await
                .map(|m| Totals::from(&m))
        })
    }

    /// A measurement of what the `with` block does: `with meter.measuring() as m: ...`, then `m.result`. The totals
    /// are zeroed on entry (as `reset_totals()` does) and read on exit.
    fn measuring(&self) -> Measuring {
        Measuring {
            shared: self.shared.clone(),
            state: Mutex::new(MeasuringState::default()),
        }
    }

    // --8<-- [start:reset_totals]
    fn reset_totals(&self, py: Python<'_>) -> Reply {
        self.shared
            .act(py, |d| async move { d.meter().reset_totals().await })
    }
    // --8<-- [end:reset_totals]

    /// Board temperature in °C.
    fn temperature(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.meter()
                .temperature()
                .await
                .map(|t| t.raw() as f64 / 1000.0)
        })
    }

    /// VBUS at the plug, behind the switch, in V: above the receptacle's when the device under test feeds it.
    fn vbus_plug(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.meter().vbus_plug().await.map(|v| v.to_f64())
        })
    }

    /// Averaging window of a reading, in s (1 ms to 1 s); not kept over a reset, `settings.meter_window` is.
    #[getter]
    fn window(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.meter().window().await.map(|w| w.to_f64())
        })
    }

    /// Sets `window`: what an assignment does, as a call that asyncio can await.
    fn set_window(&self, py: Python<'_>, window: f64) -> Reply {
        let window = seconds(window, "window")?;
        self.shared.act(
            py,
            move |d| async move { d.meter().set_window(window).await },
        )
    }

    #[setter(window)]
    fn assign_window(&self, py: Python<'_>, window: f64) -> PyResult<()> {
        self.shared
            .assign("set_window", || self.set_window(py, window))
    }

    /// What counts as a change for `watch(on_change=True)`.
    #[getter]
    fn deadband(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.meter().deadband().await.map(|b| Deadband::from(&b))
        })
    }

    /// Sets `deadband`: what an assignment does, as a call that asyncio can await.
    fn set_deadband(&self, py: Python<'_>, deadband: Deadband) -> Reply {
        let deadband = deadband.to_api()?;
        self.shared.act(py, move |d| async move {
            d.meter().set_deadband(deadband).await
        })
    }

    #[setter(deadband)]
    fn assign_deadband(&self, py: Python<'_>, deadband: Deadband) -> PyResult<()> {
        self.shared
            .assign("set_deadband", || self.set_deadband(py, deadband))
    }
}

/// How often a measurement looks at the meter's clock.
const MEASURE_TICK: Duration = Duration::from_millis(100);

#[derive(Default)]
struct MeasuringState {
    open: Option<portwright_core::levels::Measuring>,
    result: Option<Totals>,
}

/// The context manager of `meter.measuring()`.
#[pyclass(module = "portwright", frozen, skip_from_py_object)]
pub(crate) struct Measuring {
    shared: Arc<Shared>,
    state: Mutex<MeasuringState>,
}

impl Measuring {
    fn state(&self) -> MutexGuard<'_, MeasuringState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Zeroes the totals and answers the context manager itself.
    fn enter(slf: Py<Self>, py: Python<'_>, needed: Face) -> Reply {
        let shared = slf.get().shared.clone();
        shared.face().require(needed, "with")?;
        shared.run(py, |d| async move {
            let open = d.meter().begin_measurement(MEASURE_TICK).await?;
            slf.get().state().open = Some(open);
            Ok(slf)
        })
    }

    /// Reads the totals. Answers `False`: an exception of the block goes on.
    fn exit(slf: Py<Self>, py: Python<'_>) -> Reply {
        let shared = slf.get().shared.clone();
        shared.run(py, |d| async move {
            let this = slf.get();
            let open = this.state().open.take();
            if let Some(open) = open {
                let measured = open.finish(&d.meter()).await?;
                this.state().result = Some(Totals::from(&measured));
            }
            Ok(false)
        })
    }
}

#[pymethods]
impl Measuring {
    fn __enter__(slf: Py<Self>, py: Python<'_>) -> Reply {
        Self::enter(slf, py, Face::Blocking)
    }

    #[pyo3(signature = (*_args))]
    fn __exit__(slf: Py<Self>, py: Python<'_>, _args: &Bound<'_, PyTuple>) -> Reply {
        Self::exit(slf, py)
    }

    fn __aenter__(slf: Py<Self>, py: Python<'_>) -> Reply {
        Self::enter(slf, py, Face::Asyncio)
    }

    #[pyo3(signature = (*_args))]
    fn __aexit__(slf: Py<Self>, py: Python<'_>, _args: &Bound<'_, PyTuple>) -> Reply {
        Self::exit(slf, py)
    }

    /// The totals of the block, once it has ended; `None` before.
    #[getter]
    fn result(&self) -> Option<Totals> {
        self.state().result.clone()
    }
}

/// The readings of a [MeterWatch], at most `remaining`.
pub(crate) struct WatchSource {
    readings: MeterReadings,
    /// `None`: until closed.
    remaining: Option<u64>,
}

impl Source for WatchSource {
    type Item = Reading;

    async fn next(&mut self) -> PyResult<Option<Reading>> {
        if self.remaining == Some(0) {
            return Ok(None);
        }
        let r = self.readings.next().await.map_err(to_py)?;
        if let Some(n) = self.remaining.as_mut() {
            *n -= 1;
        }
        Ok(Some(Reading::new(&r.reading, r.t_s)))
    }
}

iterator!(
    /// The iterator of `meter.watch()`.
    MeterWatch,
    WatchSource,
    Reading
);

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// USB data (D+/D-) to the DUT through switch U701, as `pw usb` drives it; VBUS is `power`.
    Usb,
    "Usb"
);

impl Usb {
    fn set(&self, py: Python<'_>, data: DataPath) -> Reply {
        self.shared.run(py, move |d| async move {
            d.plug().set_data(data).await?;
            Ok(matches!(d.plug().data().await?, DataPath::Connected))
        })
    }
}

#[pymethods]
impl Usb {
    /// USB data reaches the DUT.
    #[getter]
    fn connected(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            Ok(matches!(d.plug().data().await?, DataPath::Connected))
        })
    }

    /// Sets `connected`: what an assignment does, as a call that asyncio can await.
    fn set_connected(&self, py: Python<'_>, connected: bool) -> Reply {
        let data = if connected {
            DataPath::Connected
        } else {
            DataPath::Cut
        };
        self.shared
            .act(py, move |d| async move { d.plug().set_data(data).await })
    }

    #[setter(connected)]
    fn assign_connected(&self, py: Python<'_>, connected: bool) -> PyResult<()> {
        self.shared
            .assign("set_connected", || self.set_connected(py, connected))
    }

    /// Connects USB data; answers `connected` as read back.
    fn connect(&self, py: Python<'_>) -> Reply {
        self.set(py, DataPath::Connected)
    }

    /// Cuts USB data without touching VBUS; answers `connected` as read back.
    fn disconnect(&self, py: Python<'_>) -> Reply {
        self.set(py, DataPath::Cut)
    }

    /// Cuts USB data for `off` s and connects it again, an unplug without touching the cable (CLI-26); `with_power`
    /// turns plug VBUS off for the same time too. With `wait_for` (`"1209:0001"`) it then waits up to `timeout` s
    /// until the OS lists that device again and answers the seconds it took, raising `Timeout` when it doesn't;
    /// without, it answers `None` once data is back.
    #[pyo3(signature = (off=0.5, with_power=false, wait_for=None, timeout=5.0))]
    fn cycle(
        &self,
        py: Python<'_>,
        off: f64,
        with_power: bool,
        wait_for: Option<&str>,
        timeout: f64,
    ) -> Reply {
        let off = duration(off, "off")?;
        let timeout = duration(timeout, "timeout")?;
        let wait = wait_for
            .map(|w| {
                w.parse::<UsbId>()
                    .map(|device| UsbWait { device, timeout })
                    .map_err(|e| PyValueError::new_err(format!("{w:?}: {e}")))
            })
            .transpose()?;
        self.shared.run(py, move |d| async move {
            let cycle = d.usb_cycle(off, with_power, wait).await?;
            match cycle.wait {
                None => Ok(None),
                Some(WaitResult {
                    listed_after: Some(after),
                    ..
                }) => Ok(Some(after.as_secs_f64())),
                Some(WaitResult {
                    device, timeout, ..
                }) => Err(portwright_core::Error::Timeout(format!(
                    "{device} not listed within {:.2} s",
                    timeout.as_secs_f64()
                ))),
            }
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// Header J701: its switched VBUS_SW and relay U101, as `pw header` drives them.
    Header,
    "Header"
);

#[pymethods]
impl Header {
    /// Relay U101 closed.
    #[getter]
    fn relay(&self, py: Python<'_>) -> Reply {
        self.shared
            .run(py, |d| async move { d.header().relay().await })
    }

    /// Sets `relay`: what an assignment does, as a call that asyncio can await.
    fn set_relay(&self, py: Python<'_>, closed: bool) -> Reply {
        self.shared.act(
            py,
            move |d| async move { d.header().set_relay(closed).await },
        )
    }

    #[setter(relay)]
    fn assign_relay(&self, py: Python<'_>, closed: bool) -> PyResult<()> {
        self.shared
            .assign("set_relay", || self.set_relay(py, closed))
    }

    /// VBUS_SW's state now.
    #[getter]
    fn vbus(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.header().vbus_sw().await.map(VbusStatus::from)
        })
    }

    #[getter]
    fn vbus_mode(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.header().vbus_sw_mode().await.map(PyVbusMode)
        })
    }

    /// Sets `vbus_mode`: what an assignment does, as a call that asyncio can await.
    fn set_vbus_mode(&self, py: Python<'_>, mode: PyVbusMode) -> Reply {
        self.shared.act(py, move |d| async move {
            d.header().set_vbus_sw_mode(mode.0).await
        })
    }

    #[setter(vbus_mode)]
    fn assign_vbus_mode(&self, py: Python<'_>, mode: PyVbusMode) -> PyResult<()> {
        self.shared
            .assign("set_vbus_mode", || self.set_vbus_mode(py, mode))
    }

    /// Switches VBUS_SW on, as `power.on` does the plug's.
    #[pyo3(signature = (max_voltage=vbus::DEFAULT_MAX_VOLTAGE_V, trip=None))]
    fn vbus_on(&self, py: Python<'_>, max_voltage: f64, trip: Option<f64>) -> Reply {
        let mode = on_mode(max_voltage, trip, 0.0)?;
        self.shared.run(py, move |d| async move {
            d.header().set_vbus_sw_mode(mode).await?;
            d.header().vbus_sw().await.map(VbusStatus::from)
        })
    }

    fn vbus_off(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.header().set_vbus_sw_mode(VbusMode::ForceOff).await?;
            d.header().vbus_sw().await.map(VbusStatus::from)
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// VIO, the signal level of the plug SBU lines and header H1..H3 (H0 stays 3.3 V), as `pw vio` sets it: 1.2 to
    /// 3.3 V, or 0 for off, as after a start unless the setting `vio_at_boot` gives a level.
    Vio,
    "Vio"
);

#[pymethods]
impl Vio {
    /// The level in V, 0 while it is off. Setting it returns once VIO is there and applies to every function on SBU and
    /// to H1..H3; 0 switches it off. A level outside `range`, or one VIO does not get to, raises `DeviceError`.
    #[getter]
    fn level(&self, py: Python<'_>) -> Reply {
        self.shared.run(
            py,
            |d| async move { d.vio().level().await.map(|v| v.to_f64()) },
        )
    }

    /// Sets `level`: what an assignment does, as a call that asyncio can await.
    fn set_level(&self, py: Python<'_>, volts: f64) -> Reply {
        milli(volts, "level")?;
        self.shared
            .act(py, move |d| async move { d.vio().set_volts(volts).await })
    }

    #[setter(level)]
    fn assign_level(&self, py: Python<'_>, volts: f64) -> PyResult<()> {
        self.shared
            .assign("set_level", || self.set_level(py, volts))
    }

    /// The lowest and highest level this board takes, in V.
    #[getter]
    fn range(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.vio()
                .range()
                .await
                .map(|r| (r.min.to_f64(), r.max.to_f64()))
        })
    }

    /// Measures the level the target holds the plug SBU lines at and sets VIO to it. Without a clear level `level` of
    /// the result is `None`, `state` says why, and VIO stays as it was. The target has to be powered. Raises
    /// `DeviceError` while a function uses the SBU lines, or I2C or GPIO the header lines H1..H3.
    fn detect(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.vio().detect().await.map(TargetLevel::from)
        })
    }

    /// The last measurement, by `detect()` or by the plug UART before it sends; `None` when there is none.
    #[getter]
    fn target(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            let target = d.vio().target().await?;
            Ok(target.and_then(TargetLevel::measured))
        })
    }
}

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// SWD for a debugger over CMSIS-DAP, on the plug's SBU lines or header J701, as `pw swd` sets it.
    Swd,
    "Swd"
);

#[pymethods]
impl Swd {
    /// Where the next session starts: `"plug"` (SBU1 / SBU2, the default) or `"header"` (H1 = SWCLK, H2 = SWDIO, H3 =
    /// the target's reset). The dongle keeps it. Setting it while a session runs on the other port raises
    /// `DeviceError`.
    #[getter]
    fn port(&self, py: Python<'_>) -> Reply {
        self.shared.run(
            py,
            |d| async move { d.swd().port().await.map(names::swd_port) },
        )
    }

    /// Sets `port`: what an assignment does, as a call that asyncio can await.
    fn set_port(&self, py: Python<'_>, port: &str) -> Reply {
        let port = match port {
            "plug" => SwdPort::Plug,
            "header" => SwdPort::Header,
            other => {
                return Err(PyValueError::new_err(format!(
                    "port \"plug\" or \"header\", not {other:?}"
                )));
            }
        };
        self.shared
            .act(py, move |d| async move { d.swd().set_port(port).await })
    }

    #[setter(port)]
    fn assign_port(&self, py: Python<'_>, port: &str) -> PyResult<()> {
        self.shared.assign("set_port", || self.set_port(py, port))
    }

    /// SWCLK of the debugger's session in Hz, `None` without a session.
    #[getter]
    fn clock(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            Ok(match d.swd().session().await? {
                SwdSession::Connected { clock, .. } => Some(clock.to_f64()),
                _ => None,
            })
        })
    }

    /// Ends the session and lets go of the lines. On the plug every function on the SBU lines ends.
    fn release(&self, py: Python<'_>) -> Reply {
        self.shared
            .act(py, |d| async move { d.swd().release().await })
    }
}

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// The UARTs: `plug` on the SBU lines (TX/RX flip by orientation) and `header` on H1/H2.
    Uarts,
    "Uarts"
);

#[pymethods]
impl Uarts {
    #[getter]
    fn plug(&self) -> UartPort {
        UartPort {
            shared: self.shared.clone(),
            side: Side::Plug,
        }
    }

    #[getter]
    fn header(&self) -> UartPort {
        UartPort {
            shared: self.shared.clone(),
            side: Side::Header,
        }
    }
}

/// One UART.
#[pyclass(module = "portwright", frozen, skip_from_py_object)]
pub(crate) struct UartPort {
    shared: Arc<Shared>,
    side: Side,
}

#[pymethods]
impl UartPort {
    /// Sets the line up and answers what was set: the baud rate the divider settled on, the idle time, the IO level.
    #[pyo3(signature = (baud=115_200, data_bits=8, parity="none".to_string(), stop_bits=1, flow="none".to_string(),
        prevent_back_feed=false, io_level=None, idle_chars=ww_uart::IDLE_CHARS_DEFAULT))]
    #[expect(
        clippy::too_many_arguments,
        reason = "one keyword argument of the Python call each"
    )]
    fn configure(
        &self,
        py: Python<'_>,
        baud: u32,
        data_bits: u8,
        parity: String,
        stop_bits: u8,
        flow: String,
        prevent_back_feed: bool,
        io_level: Option<f64>,
        idle_chars: u8,
    ) -> Reply {
        let config = UartConfig::py_new(
            baud,
            data_bits,
            parity,
            stop_bits,
            flow,
            prevent_back_feed,
            io_level,
            idle_chars,
        )?;
        self.apply(py, config)
    }

    /// Opens the UART as a console that keeps what it receives (`Console`): the plug at `settings.uart_plug`, the
    /// header at 115200 8N1, with `baud` and `framing` (`"8N1"`) over that. It keeps the last `log_max` bytes.
    #[pyo3(signature = (baud=None, framing=None, log_max=portwright_core::console::LOG_MAX_BYTES_DEFAULT.get()))]
    fn open(
        &self,
        py: Python<'_>,
        baud: Option<u32>,
        framing: Option<&str>,
        log_max: usize,
    ) -> Reply {
        crate::console::open(py, &self.shared, self.side, baud, framing, log_max)
    }

    /// Like `configure`, with a `UartConfig` (e.g. `settings.uart_plug`).
    fn apply(&self, py: Python<'_>, config: UartConfig) -> Reply {
        let config = config.to_api()?;
        let side = self.side;
        self.shared.run(py, move |d| async move {
            d.uart(side)
                .configure(config)
                .await
                .map(|c| UartConfig::from(&c))
        })
    }

    fn __repr__(&self) -> String {
        format!("UartPort({:?})", self.side)
    }
}

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// Settings kept in flash; a write applies at once where the setting has a live counterpart and persists it.
    /// `reset()` takes every setting and the label back to defaults.
    Settings,
    "Settings"
);

pub(crate) fn action_name(a: ButtonAction) -> &'static str {
    match a {
        ButtonAction::Off => "off",
        ButtonAction::ToggleVbus => "toggle_vbus",
        ButtonAction::CycleVbus => "cycle_vbus",
        ButtonAction::ToggleData => "toggle_data",
        _ => "unknown",
    }
}

fn action(name: &str) -> PyResult<ButtonAction> {
    Ok(match name {
        "off" => ButtonAction::Off,
        "toggle_vbus" => ButtonAction::ToggleVbus,
        "cycle_vbus" => ButtonAction::CycleVbus,
        "toggle_data" => ButtonAction::ToggleData,
        _ => {
            return Err(PyValueError::new_err(format!(
                "button action \"off\", \"toggle_vbus\", \"cycle_vbus\" or \"toggle_data\", not {name:?}"
            )));
        }
    })
}

#[pymethods]
impl Settings {
    /// What plug VBUS does at power-on.
    #[getter]
    fn plug_vbus_at_boot(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.device()
                .settings()
                .plug_vbus_at_boot()
                .await
                .map(PyVbusMode)
        })
    }

    /// Sets `plug_vbus_at_boot`: what an assignment does, as a call that asyncio can await.
    fn set_plug_vbus_at_boot(&self, py: Python<'_>, mode: PyVbusMode) -> Reply {
        self.shared.act(py, move |d| async move {
            d.device().settings().set_plug_vbus_at_boot(mode.0).await
        })
    }

    #[setter(plug_vbus_at_boot)]
    fn assign_plug_vbus_at_boot(&self, py: Python<'_>, mode: PyVbusMode) -> PyResult<()> {
        self.shared.assign("set_plug_vbus_at_boot", || {
            self.set_plug_vbus_at_boot(py, mode)
        })
    }

    /// What the button does: `"off"`, `"toggle_vbus"`, `"cycle_vbus"`, `"toggle_data"`.
    #[getter]
    fn button_action(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.device().settings().button_action().await.map(action_name)
        })
    }

    /// Sets `button_action`: what an assignment does, as a call that asyncio can await.
    fn set_button_action(&self, py: Python<'_>, name: &str) -> Reply {
        let a = action(name)?;
        self.shared.act(py, move |d| async move {
            d.device().settings().set_button_action(a).await
        })
    }

    #[setter(button_action)]
    fn assign_button_action(&self, py: Python<'_>, name: &str) -> PyResult<()> {
        self.shared
            .assign("set_button_action", || self.set_button_action(py, name))
    }

    /// The meter's averaging window in s.
    #[getter]
    fn meter_window(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.device()
                .settings()
                .meter_window()
                .await
                .map(|w| w.to_f64())
        })
    }

    /// Sets `meter_window`: what an assignment does, as a call that asyncio can await.
    fn set_meter_window(&self, py: Python<'_>, window: f64) -> Reply {
        let window = seconds(window, "meter_window")?;
        self.shared.act(py, move |d| async move {
            d.device().settings().set_meter_window(window).await
        })
    }

    #[setter(meter_window)]
    fn assign_meter_window(&self, py: Python<'_>, window: f64) -> PyResult<()> {
        self.shared
            .assign("set_meter_window", || self.set_meter_window(py, window))
    }

    #[getter]
    fn meter_deadband(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.device()
                .settings()
                .meter_deadband()
                .await
                .map(|b| Deadband::from(&b))
        })
    }

    /// Sets `meter_deadband`: what an assignment does, as a call that asyncio can await.
    fn set_meter_deadband(&self, py: Python<'_>, deadband: Deadband) -> Reply {
        let deadband = deadband.to_api()?;
        self.shared.act(py, move |d| async move {
            d.device().settings().set_meter_deadband(deadband).await
        })
    }

    #[setter(meter_deadband)]
    fn assign_meter_deadband(&self, py: Python<'_>, deadband: Deadband) -> PyResult<()> {
        self.shared.assign("set_meter_deadband", || {
            self.set_meter_deadband(py, deadband)
        })
    }

    /// The plug UART's line settings at boot.
    #[getter]
    fn uart_plug(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.device()
                .settings()
                .uart_plug()
                .await
                .map(|c| UartConfig::from(&c))
        })
    }

    /// Sets `uart_plug`: what an assignment does, as a call that asyncio can await.
    fn set_uart_plug(&self, py: Python<'_>, config: UartConfig) -> Reply {
        let config = config.to_api()?;
        self.shared.act(py, move |d| async move {
            d.device().settings().set_uart_plug(config).await
        })
    }

    #[setter(uart_plug)]
    fn assign_uart_plug(&self, py: Python<'_>, config: UartConfig) -> PyResult<()> {
        self.shared
            .assign("set_uart_plug", || self.set_uart_plug(py, config))
    }

    /// The current to the device in A at which the hardware cuts plug VBUS, in any mode.
    #[getter]
    fn plug_vbus_cut_current(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.device()
                .settings()
                .plug_vbus_cut_current()
                .await
                .map(|a| a.to_f64())
        })
    }

    /// Sets `plug_vbus_cut_current`: what an assignment does, as a call that asyncio can await.
    fn set_plug_vbus_cut_current(&self, py: Python<'_>, current: f64) -> Reply {
        let current = amps(current, "plug_vbus_cut_current")?;
        self.shared.act(py, move |d| async move {
            d.device()
                .settings()
                .set_plug_vbus_cut_current(current)
                .await
        })
    }

    #[setter(plug_vbus_cut_current)]
    fn assign_plug_vbus_cut_current(&self, py: Python<'_>, current: f64) -> PyResult<()> {
        self.shared.assign("set_plug_vbus_cut_current", || {
            self.set_plug_vbus_cut_current(py, current)
        })
    }

    /// VIO after every start in V, 1.2 to 3.3 V; 0: it stays off. `pw.vio` itself does not change now.
    #[getter]
    fn vio_at_boot(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.device()
                .settings()
                .vio_at_boot()
                .await
                .map(|v| v.to_f64())
        })
    }

    /// Sets `vio_at_boot`.
    fn set_vio_at_boot(&self, py: Python<'_>, level: f64) -> Reply {
        let level = volts(level, "vio_at_boot")?;
        self.shared.act(py, move |d| async move {
            d.device().settings().set_vio_at_boot(level).await
        })
    }

    #[setter(vio_at_boot)]
    fn assign_vio_at_boot(&self, py: Python<'_>, level: f64) -> PyResult<()> {
        self.shared
            .assign("set_vio_at_boot", || self.set_vio_at_boot(py, level))
    }

    /// How far the device may have plug VBUS above the computer's, in V, before plug VBUS is cut, in any mode.
    #[getter]
    fn plug_vbus_reverse_margin(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.device()
                .settings()
                .plug_vbus_reverse_margin()
                .await
                .map(|v| v.to_f64())
        })
    }

    /// Sets `plug_vbus_reverse_margin`: what an assignment does, as a call that asyncio can await.
    fn set_plug_vbus_reverse_margin(&self, py: Python<'_>, margin: f64) -> Reply {
        let margin = volts(margin, "plug_vbus_reverse_margin")?;
        self.shared.act(py, move |d| async move {
            d.device()
                .settings()
                .set_plug_vbus_reverse_margin(margin)
                .await
        })
    }

    #[setter(plug_vbus_reverse_margin)]
    fn assign_plug_vbus_reverse_margin(&self, py: Python<'_>, margin: f64) -> PyResult<()> {
        self.shared.assign("set_plug_vbus_reverse_margin", || {
            self.set_plug_vbus_reverse_margin(py, margin)
        })
    }

    /// Every setting and the label back to defaults; factory data stays.
    fn reset(&self, py: Python<'_>) -> Reply {
        self.shared
            .act(py, |d| async move { d.device().settings().reset().await })
    }
}

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// The power and status LEDs.
    Leds,
    "Leds"
);

#[pymethods]
impl Leds {
    /// Blinks the LEDs for `seconds` so the dongle can be found on a bench.
    #[pyo3(signature = (seconds=5.0))]
    fn identify(&self, py: Python<'_>, seconds: f64) -> Reply {
        let duration = self::seconds(seconds, "seconds")?;
        self.shared.act(
            py,
            move |d| async move { d.leds().identify(duration).await },
        )
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Power>()?;
    m.add_class::<Meter>()?;
    m.add_class::<MeterWatch>()?;
    m.add_class::<Measuring>()?;
    m.add_class::<Usb>()?;
    m.add_class::<Header>()?;
    m.add_class::<Vio>()?;
    m.add_class::<Swd>()?;
    m.add_class::<Uarts>()?;
    m.add_class::<UartPort>()?;
    m.add_class::<Settings>()?;
    m.add_class::<Leds>()?;
    Ok(())
}
