//! Python bindings of portwright-core (CORE-4): the `portwright` package, with SI values as floats (V, A, W, s, C, J).
//! Every call runs on one tokio runtime of the process with the GIL released; logic stays in portwright-core, this
//! crate only converts arguments and results. The blocking API and the asyncio one (`portwright.aio`) are the same
//! classes: [calls] says how an answer reaches Python.
//!
//! ```python
//! import portwright
//! pw = portwright.open()            # the only dongle, or by label, serial, index or USB path
//! pw.power.on()
//! for r in pw.meter.watch(interval=0.5, count=10):
//!     print(r.voltage, r.current)
//! ```

use std::sync::{Arc, OnceLock, RwLock};

use portwright_core::api::Orientation;
use portwright_core::{Dongle, Selector};
use pyo3::prelude::*;
use pyo3::types::PyTuple;

mod calls;
mod can;
mod console;
mod errors;
mod feed;
mod frame;
mod inputs;
mod levels;
mod lock;
#[cfg(feature = "mock")]
mod mock;
mod pd;
mod pins;
mod slot;
mod values;

use calls::{Answer, Face, Nothing, Reply};
use errors::to_py;
use values::{DeviceInfo, Info};

/// The runtime every call blocks on: the WireWeaver client runs its event loop there, so it lives as long as the
/// process.
fn runtime() -> PyResult<&'static tokio::runtime::Runtime> {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    if let Some(rt) = RUNTIME.get() {
        return Ok(rt);
    }
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("portwright")
        .enable_all()
        .build()
        .map_err(|e| errors::LinkError::new_err(format!("starting the async runtime: {e}")))?;
    Ok(RUNTIME.get_or_init(|| rt))
}

/// Runs `f` to completion with the GIL released, for what has no asyncio form: the host lock and the mock itself.
fn block_on<T: Send>(
    py: Python<'_>,
    f: impl Future<Output = portwright_core::Result<T>> + Send,
) -> PyResult<T> {
    let rt = runtime()?;
    py.detach(|| rt.block_on(f)).map_err(to_py)
}

/// An open dongle, shared by the level objects (`pw.power`, `pw.meter`, ...); `None` once closed.
pub(crate) struct Shared {
    dongle: RwLock<Option<Arc<Dongle>>>,
    face: Face,
}

impl Shared {
    pub(crate) fn face(&self) -> Face {
        self.face
    }

    fn dongle(&self) -> PyResult<Arc<Dongle>> {
        let guard = self.dongle.read().unwrap_or_else(|e| e.into_inner());
        guard.clone().ok_or_else(errors::closed)
    }

    /// Runs `work` on the open dongle as a short call, see [Face::call].
    pub(crate) fn run<T: Answer, W>(
        &self,
        py: Python<'_>,
        work: impl FnOnce(Arc<Dongle>) -> W,
    ) -> Reply
    where
        W: Future<Output = portwright_core::Result<T>> + Send + 'static,
    {
        let work = work(self.dongle()?);
        self.face.call(py, async move { work.await.map_err(to_py) })
    }

    /// As [Shared::run], for a call without an answer.
    pub(crate) fn act<W>(&self, py: Python<'_>, work: impl FnOnce(Arc<Dongle>) -> W) -> Reply
    where
        W: Future<Output = portwright_core::Result<()>> + Send + 'static,
    {
        self.run(py, |dongle| {
            let work = work(dongle);
            async move { work.await.map(|()| Nothing) }
        })
    }

    /// Runs `work` on the open dongle as a long wait, see [Face::wait].
    pub(crate) fn wait<T: Answer, W>(
        &self,
        py: Python<'_>,
        work: impl FnOnce(Arc<Dongle>) -> W,
    ) -> Reply
    where
        W: Future<Output = portwright_core::Result<T>> + Send + 'static,
    {
        let work = work(self.dongle()?);
        self.face.wait(py, async move { work.await.map_err(to_py) })
    }

    /// An assignment to a property, see [Face::assign].
    pub(crate) fn assign(&self, method: &str, set: impl FnOnce() -> Reply) -> PyResult<()> {
        self.face.assign(method, set)
    }
}

fn list_on(face: Face, py: Python<'_>) -> Reply {
    face.call(py, async {
        let entries = portwright_core::device::list().await.map_err(to_py)?;
        Ok(entries.iter().map(DeviceInfo::from).collect::<Vec<_>>())
    })
}

/// Connected dongles, sorted by USB path, without opening them.
#[pyfunction]
fn list(py: Python<'_>) -> Reply {
    list_on(Face::Blocking, py)
}

/// Connected dongles, sorted by USB path, without opening them.
#[pyfunction]
fn list_async(py: Python<'_>) -> Reply {
    list_on(Face::Asyncio, py)
}

/// What `open(selector)` takes: an index (`int`), or a string as `pw --device` does.
fn selector(sel: Option<&Bound<'_, PyAny>>) -> PyResult<Option<Selector>> {
    let Some(sel) = sel else { return Ok(None) };
    if sel.is_none() {
        return Ok(None);
    }
    if let Ok(index) = sel.extract::<usize>() {
        return Ok(Some(Selector::Index(index)));
    }
    let s: String = sel.extract()?;
    s.parse::<Selector>().map(Some).map_err(to_py)
}

fn open_on(
    face: Face,
    py: Python<'_>,
    selector: Option<&Bound<'_, PyAny>>,
    lock_wait: f64,
) -> Reply {
    let selector = self::selector(selector)?;
    let options = lock::options(py, lock_wait, None)?;
    face.wait(py, async move {
        let dongle = Dongle::open_with(selector.as_ref(), &options)
            .await
            .map_err(to_py)?;
        Ok(PyDongle::new(face, dongle, None))
    })
}

/// Opens a dongle: the only one connected, or the one `selector` picks: an index into `list()`, a serial (or a
/// unique prefix of it), a USB path (`3-1.2`), a label (`"bench-1"`), or a prefixed `index:`, `serial:`, `path:`,
/// `label:` form.
///
/// A dongle a job holds (`lock()`, `pw device lock`) is not opened by another process: `open` waits up to `lock_wait`
/// seconds for the job to end, then raises `Locked`. A script running under the job opens it at once.
#[pyfunction]
#[pyo3(signature = (selector=None, lock_wait=0.0))]
fn open(py: Python<'_>, selector: Option<&Bound<'_, PyAny>>, lock_wait: f64) -> Reply {
    open_on(Face::Blocking, py, selector, lock_wait)
}

/// Opens a dongle for asyncio, taking what `portwright.open` takes. Every call on it answers an awaitable.
#[pyfunction]
#[pyo3(signature = (selector=None, lock_wait=0.0))]
fn open_async(py: Python<'_>, selector: Option<&Bound<'_, PyAny>>, lock_wait: f64) -> Reply {
    open_on(Face::Asyncio, py, selector, lock_wait)
}

/// A connected Portwright: the levels as attributes (`power`, `meter`, `usb`, `header`, `vio`, `uart`, `sbu`, `gpio`,
/// `i2c`, `can`, `adc`, `pd`, `inputs`, `settings`, `leds`).
/// Closes on `close()`, at the end of a `with` block, or when garbage-collected.
#[pyclass(name = "Dongle", module = "portwright", frozen)]
pub(crate) struct PyDongle {
    shared: Arc<Shared>,
    entry: DeviceInfo,
    /// What the link needs alive besides the dongle: the `MockDevice` it was opened on.
    _keep_alive: Option<Py<PyAny>>,
}

impl PyDongle {
    pub(crate) fn new(face: Face, dongle: Dongle, keep_alive: Option<Py<PyAny>>) -> Self {
        let entry = DeviceInfo::from(dongle.entry());
        PyDongle {
            shared: Arc::new(Shared {
                dongle: RwLock::new(Some(Arc::new(dongle))),
                face,
            }),
            entry,
            _keep_alive: keep_alive,
        }
    }
}

#[pymethods]
impl PyDongle {
    /// Where it was found: serial, USB path, label as listed.
    #[getter]
    fn entry(&self) -> DeviceInfo {
        self.entry.clone()
    }

    /// The USB serial number (the chip UID in hex).
    #[getter]
    fn serial(&self) -> String {
        self.entry.serial.clone()
    }

    /// Variant, board, firmware, UID, label and last reset in one read.
    fn info(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.device().summary().await.map(|s| Info::from(&s))
        })
    }

    /// Firmware name and version, e.g. `"portwright 0.20.27"`; `None` when the firmware doesn't report it.
    #[getter]
    fn firmware_version(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            let summary = d.device().summary().await?;
            Ok(Info::from(&summary).firmware)
        })
    }

    /// The user label kept on the dongle (at most 32 bytes); `open("label")` finds it by this.
    #[getter]
    fn label(&self, py: Python<'_>) -> Reply {
        self.shared
            .run(py, |d| async move { d.device().label().await })
    }

    /// Sets `label`: what an assignment does, as a call that asyncio can await.
    fn set_label(&self, py: Python<'_>, label: String) -> Reply {
        self.shared.act(
            py,
            move |d| async move { d.device().set_label(&label).await },
        )
    }

    #[setter(label)]
    fn assign_label(&self, py: Python<'_>, label: String) -> PyResult<()> {
        self.shared
            .assign("set_label", || self.set_label(py, label))
    }

    /// The cable orientation of the plug SBU lines (`"auto"`, `"normal"`, `"swapped"`), which the plug UART's TX
    /// and RX follow. It takes effect when a port opens; `"auto"` reads the lines' idle levels then.
    #[getter]
    fn orientation(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.plug().orientation().await.map(orientation_name)
        })
    }

    /// Sets `orientation`: what an assignment does, as a call that asyncio can await.
    fn set_orientation(&self, py: Python<'_>, orientation: &str) -> Reply {
        let orientation = orientation_of(orientation)?;
        self.shared.act(py, move |d| async move {
            d.plug().set_orientation(orientation).await
        })
    }

    #[setter(orientation)]
    fn assign_orientation(&self, py: Python<'_>, orientation: &str) -> PyResult<()> {
        self.shared
            .assign("set_orientation", || self.set_orientation(py, orientation))
    }

    /// Plug VBUS to the DUT (switch U601).
    #[getter]
    fn power(&self) -> levels::Power {
        levels::Power::new(&self.shared)
    }

    /// The power meter on the receptacle VBUS.
    #[getter]
    fn meter(&self) -> levels::Meter {
        levels::Meter::new(&self.shared)
    }

    /// USB data (D+/D-) to the DUT (switch U701).
    #[getter]
    fn usb(&self) -> levels::Usb {
        levels::Usb::new(&self.shared)
    }

    /// Header J701: its switched VBUS_SW and the relay.
    #[getter]
    fn header(&self) -> levels::Header {
        levels::Header::new(&self.shared)
    }

    /// VIO, the signal level of the SBU lines and header H1..H3.
    #[getter]
    fn vio(&self) -> levels::Vio {
        levels::Vio::new(&self.shared)
    }

    /// SWD for a debugger: on the plug or the header, its clock, its release.
    #[getter]
    fn swd(&self) -> levels::Swd {
        levels::Swd::new(&self.shared)
    }

    /// The UARTs: `uart.plug` (SBU) and `uart.header` (H1/H2).
    #[getter]
    fn uart(&self) -> levels::Uarts {
        levels::Uarts::new(&self.shared)
    }

    /// The plug SBU lines: what has them, their level and pull-ups.
    #[getter]
    fn sbu(&self) -> pins::Sbu {
        pins::Sbu::new(&self.shared)
    }

    /// The general-purpose pins: `gpio.plug.sbu1`, `sbu2` and `gpio.header.h0` to `h3`.
    #[getter]
    fn gpio(&self) -> pins::Gpio {
        pins::Gpio::new(&self.shared)
    }

    /// The I2C buses, the dongle as master: `i2c.plug()` on the SBU lines and `i2c.header()` on the header.
    #[getter]
    fn i2c(&self) -> pins::I2c {
        pins::I2c::new(&self.shared)
    }

    /// The CAN ports: `can.plug` (SBU) and `can.header` (H0, H3). A firmware build without CAN raises `Unimplemented`.
    #[getter]
    fn can(&self) -> can::CanPorts {
        can::CanPorts::new(&self.shared)
    }

    /// The analog channels.
    #[getter]
    fn adc(&self) -> pins::Adc {
        pins::Adc::new(&self.shared)
    }

    /// USB PD on the plug: what it sees on CC, and the dongle as a source.
    #[getter]
    fn pd(&self) -> pd::Pd {
        pd::Pd::new(&self.shared)
    }

    /// The button and the switch of the dongle.
    #[getter]
    fn inputs(&self) -> inputs::Inputs {
        inputs::Inputs::new(&self.shared)
    }

    /// Settings kept in flash.
    #[getter]
    fn settings(&self) -> levels::Settings {
        levels::Settings::new(&self.shared)
    }

    /// The LEDs.
    #[getter]
    fn leds(&self) -> levels::Leds {
        levels::Leds::new(&self.shared)
    }

    /// Closes the link; the object can't be used afterwards. Closing twice is fine.
    fn close(&self, py: Python<'_>) -> Reply {
        let dongle = self
            .shared
            .dongle
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        self.shared.face.call(py, async move {
            if let Some(dongle) = dongle {
                dongle.disconnect().await.map_err(to_py)?;
            }
            Ok(Nothing)
        })
    }

    fn __enter__(slf: Py<Self>) -> PyResult<Py<Self>> {
        slf.get().shared.face.require(Face::Blocking, "with")?;
        Ok(slf)
    }

    #[pyo3(signature = (*_args))]
    fn __exit__(&self, py: Python<'_>, _args: &Bound<'_, PyTuple>) -> Reply {
        self.close(py)
    }

    fn __aenter__(slf: Py<Self>, py: Python<'_>) -> Reply {
        let face = slf.get().shared.face;
        face.require(Face::Asyncio, "with")?;
        face.call(py, async move { Ok(slf) })
    }

    #[pyo3(signature = (*_args))]
    fn __aexit__(&self, py: Python<'_>, _args: &Bound<'_, PyTuple>) -> Reply {
        self.close(py)
    }

    fn __repr__(&self) -> String {
        format!(
            "Dongle(serial={:?}, path={:?}, label={:?})",
            self.entry.serial, self.entry.path, self.entry.label
        )
    }
}

#[pymodule]
fn _portwright(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add_function(wrap_pyfunction!(list, m)?)?;
    m.add_function(wrap_pyfunction!(open, m)?)?;
    m.add_function(wrap_pyfunction!(list_async, m)?)?;
    m.add_function(wrap_pyfunction!(open_async, m)?)?;
    m.add_class::<PyDongle>()?;
    lock::register(m)?;
    console::register(m)?;
    values::register(m)?;
    levels::register(m)?;
    pins::register(m)?;
    can::register(m)?;
    pd::register(m)?;
    inputs::register(m)?;
    errors::register(m)?;
    #[cfg(feature = "mock")]
    mock::register(m)?;
    Ok(())
}

fn orientation_name(orientation: Orientation) -> &'static str {
    match orientation {
        Orientation::Auto => "auto",
        Orientation::Normal => "normal",
        Orientation::Swapped => "swapped",
    }
}

fn orientation_of(name: &str) -> PyResult<Orientation> {
    match name {
        "auto" => Ok(Orientation::Auto),
        "normal" => Ok(Orientation::Normal),
        "swapped" => Ok(Orientation::Swapped),
        other => Err(pyo3::exceptions::PyValueError::new_err(format!(
            "orientation \"auto\", \"normal\" or \"swapped\", not {other:?}"
        ))),
    }
}
