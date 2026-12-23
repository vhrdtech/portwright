//! `pw.can`: the CAN ports as Python objects (CLI-41). A port is opened with bit rates and answers a [Bus], which sends
//! and receives at the same time; `portwright.python_can` makes a python-can interface of it.

use std::fmt::Write as _;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use portwright_core::can::{
    self as core_can, CanConfig, CanId, CanRx, CanTx, ErrorState, Filter, FrameKind, FrameOwned,
    Mode, PortState, Rate, Received, RxEvent, Setup, frame_text,
};
use portwright_core::levels::Side;
use portwright_core::names;
use pyo3::exceptions::{PyStopAsyncIteration, PyValueError};
use pyo3::prelude::*;
use pyo3::types::PyTuple;
use wire_weaver::prelude::*;

use crate::Shared;
use crate::calls::{Face, Nothing, Reply, wait_for};
use crate::errors::{LinkError, Timeout, to_py};
use crate::levels::{duration, level};
use crate::slot::{Held, Slot};

level!(
    /// The CAN ports, both at logic level: a bus needs a transceiver.
    CanPorts,
    "CanPorts"
);

#[pymethods]
impl CanPorts {
    /// CAN on the SBU lines of the plug: SBU1 receives, SBU2 sends. It needs VIO.
    #[getter]
    fn plug(&self) -> Port {
        Port {
            shared: self.shared.clone(),
            side: Side::Plug,
        }
    }

    /// CAN on the header: H0 sends, at 3.3 V only, H3 receives.
    #[getter]
    fn header(&self) -> Port {
        Port {
            shared: self.shared.clone(),
            side: Side::Header,
        }
    }
}

/// A CAN port: `can.plug` or `can.header`.
#[pyclass(name = "CanPort", module = "portwright", frozen, skip_from_py_object)]
pub(crate) struct Port {
    shared: Arc<Shared>,
    side: Side,
}

fn value_error(e: impl std::fmt::Display) -> PyErr {
    PyValueError::new_err(e.to_string())
}

fn mode_of(name: &str) -> PyResult<Mode> {
    [
        Mode::Normal,
        Mode::ListenOnly,
        Mode::InternalLoopback,
        Mode::ExternalLoopback,
    ]
    .into_iter()
    .find(|mode| names::can_mode(*mode) == name)
    .ok_or_else(|| {
        PyValueError::new_err(format!(
            "mode \"normal\", \"listen-only\", \"internal-loopback\" or \"external-loopback\", not {name:?}"
        ))
    })
}

/// A sample point in percent as ‰ of the bit.
fn sample_point(percent: f64) -> PyResult<u16> {
    core_can::parse_sample_point(&percent.to_string()).map_err(value_error)
}

fn percent(rate: Rate) -> f64 {
    f64::from(rate.sample_point) / 10.0
}

fn filters_of(filters: Option<Vec<String>>) -> PyResult<core_can::FilterConfigOwned> {
    let filters = filters
        .unwrap_or_default()
        .iter()
        .map(|f| core_can::parse_filter(f).map_err(value_error))
        .collect::<PyResult<Vec<Filter>>>()?;
    core_can::filter_config(filters).map_err(value_error)
}

#[pymethods]
impl Port {
    /// Puts the port on the bus and answers a `CanBus` to send and receive with. `bitrate` in bit/s; `data_bitrate`
    /// makes it CAN FD. Sample points in percent of the bit. `mode` is `"normal"`, `"listen-only"`,
    /// `"internal-loopback"` or `"external-loopback"`. `one_shot` sends each frame once, acknowledged or not.
    /// `recovery` is how long after a bus-off the port goes back on the bus, in s; `None` leaves it off until
    /// `recover()`. `filters` as in `set_filters`.
    #[pyo3(signature = (
        bitrate=500_000, *, data_bitrate=None, sample_point=80.0, data_sample_point=80.0, mode="normal",
        one_shot=false, recovery=Some(0.1), filters=None,
    ))]
    #[expect(
        clippy::too_many_arguments,
        reason = "keyword arguments of the Python call"
    )]
    fn open(
        &self,
        py: Python<'_>,
        bitrate: u32,
        data_bitrate: Option<u32>,
        sample_point: f64,
        data_sample_point: f64,
        mode: &str,
        one_shot: bool,
        recovery: Option<f64>,
        filters: Option<Vec<String>>,
    ) -> Reply {
        let mut setup = match data_bitrate {
            Some(data) => Setup::fd(bitrate, data),
            None => Setup::classic(bitrate),
        };
        setup.sample_point = self::sample_point(sample_point)?;
        let data_sample_point = self::sample_point(data_sample_point)?;
        if let Some((_, point)) = &mut setup.data {
            *point = data_sample_point;
        }
        setup.mode = mode_of(mode)?;
        setup.one_shot = one_shot;
        setup.recovery = recovery.map(|s| duration(s, "recovery")).transpose()?;
        let filters = filters_of(filters)?;
        let (shared, side) = (self.shared.clone(), self.side);
        self.shared.run(py, move |d| async move {
            let port = d.can(side);
            // off first: no frame the filters reject comes through
            port.disable().await?;
            port.set_filters(filters).await?;
            // both streams before the bus: the first frame is not missed
            let (rx, tx) = (port.rx().await?, port.tx().await?);
            let config = port.configure(setup.to_config()).await?;
            Ok(Bus {
                shared,
                side,
                config,
                rx: Slot::new(rx),
                tx: Slot::new(tx),
                lost: Arc::new(AtomicU64::new(0)),
            })
        })
    }

    /// Takes the port off the bus and gives its pins back.
    fn close(&self, py: Python<'_>) -> Reply {
        let side = self.side;
        self.shared
            .act(py, move |d| async move { d.can(side).disable().await })
    }

    /// The rates in use, the error state and the error counters.
    #[getter]
    fn state(&self, py: Python<'_>) -> Reply {
        let side = self.side;
        self.shared.run(py, move |d| async move {
            d.can(side).state().await.map(|s| State::from(&s))
        })
    }

    /// Accepts only the frames that match one of `filters`, every frame when there is none: `"123"` (one ID),
    /// `"120:7F0"` (ID and mask) or `"100-1FF"` (a range). 3 hex digits are a standard ID, 8 an extended one.
    fn set_filters(&self, py: Python<'_>, filters: Vec<String>) -> Reply {
        let (side, filters) = (self.side, filters_of(Some(filters))?);
        self.shared.act(py, move |d| async move {
            d.can(side).set_filters(filters).await
        })
    }

    /// Goes back on the bus after a bus-off, now.
    fn recover(&self, py: Python<'_>) -> Reply {
        let side = self.side;
        self.shared
            .act(py, move |d| async move { d.can(side).recover().await })
    }

    /// Drops the frames that wait to be sent and answers how many.
    fn abort(&self, py: Python<'_>) -> Reply {
        let side = self.side;
        self.shared
            .run(py, move |d| async move { d.can(side).tx_abort().await })
    }

    fn __repr__(&self) -> String {
        let name = match self.side {
            Side::Plug => "plug",
            Side::Header => "header",
        };
        format!("CanPort({name:?})")
    }
}

/// What a CAN port does now. A closed port has no rates.
#[pyclass(
    name = "CanState",
    module = "portwright",
    frozen,
    get_all,
    skip_from_py_object
)]
pub(crate) struct State {
    /// `"closed"`, `"normal"`, `"listen-only"`, `"internal-loopback"` or `"external-loopback"`: the mode in effect.
    pub mode: &'static str,
    /// bit/s.
    pub bitrate: Option<u32>,
    /// Percent of the bit, as the port really samples.
    pub sample_point: Option<f64>,
    /// bit/s of the data phase, `None` for classic CAN.
    pub data_bitrate: Option<u32>,
    /// Percent of the bit, as the port really samples.
    pub data_sample_point: Option<f64>,
    /// `"stopped"`, `"active"`, `"warning"`, `"passive"` or `"bus-off"`.
    pub bus: &'static str,
    /// The transmit error counter.
    pub tx_errors: u16,
    /// The receive error counter.
    pub rx_errors: u16,
    /// The last error seen on the bus since `state` was read before.
    pub last_error: Option<&'static str>,
    /// Why the port only listens although it was opened to send.
    pub silenced: Option<String>,
}

impl From<&PortState> for State {
    fn from(s: &PortState) -> Self {
        let open = s.is_open();
        let nominal = Rate::of(&s.config.nominal).filter(|_| open);
        let data = s.config.fd.as_ref().and_then(|fd| Rate::of(&fd.data));
        let data = data.filter(|_| open);
        State {
            mode: names::can_mode(s.config.mode),
            bitrate: nominal.map(|r| r.bit_rate),
            sample_point: nominal.map(percent),
            data_bitrate: data.map(|r| r.bit_rate),
            data_sample_point: data.map(percent),
            bus: if open {
                names::can_error_state(s.status.state)
            } else {
                names::can_error_state(ErrorState::Stopped)
            },
            tx_errors: s.status.tec.into(),
            rx_errors: s.status.rec.into(),
            last_error: s
                .status
                .last_error
                .or(s.status.last_data_error)
                .map(names::can_error),
            silenced: s.silenced.as_ref().map(ToString::to_string),
        }
    }
}

#[pymethods]
impl State {
    fn __repr__(&self) -> String {
        format!(
            "CanState(mode={:?}, bus={:?}, tx_errors={}, rx_errors={})",
            self.mode, self.bus, self.tx_errors, self.rx_errors
        )
    }
}

// ---------------------------------------------------------------------------------------------------------------

/// A CAN frame. `str()` gives it as `candump` and `cansend` write it, and `parse()` reads that.
#[pyclass(name = "CanFrame", module = "portwright", frozen, from_py_object)]
#[derive(Clone)]
pub(crate) struct Frame {
    frame: FrameOwned,
    t: Option<f64>,
}

impl From<FrameOwned> for Frame {
    fn from(frame: FrameOwned) -> Self {
        Frame { frame, t: None }
    }
}

impl From<Received> for Frame {
    fn from(r: Received) -> Self {
        Frame {
            frame: r.frame,
            t: r.t_us.map(|us| us as f64 / 1e6),
        }
    }
}

#[pymethods]
impl Frame {
    /// `extended`: a 29-bit ID. `fd`: a CAN FD frame, its data phase at the data bit rate with `brs`. `remote`: a
    /// remote frame that asks for `length` bytes.
    #[new]
    #[pyo3(signature = (id, data=vec![], *, extended=false, fd=false, brs=false, remote=false, length=0))]
    fn py_new(
        id: u32,
        data: Vec<u8>,
        extended: bool,
        fd: bool,
        brs: bool,
        remote: bool,
        length: u8,
    ) -> PyResult<Self> {
        let too_big = || PyValueError::new_err(format!("no CAN ID: {id:#x}"));
        let can_id = if extended {
            CanId::extended(id)
        } else {
            u16::try_from(id).ok().and_then(CanId::standard)
        }
        .ok_or_else(too_big)?;
        if remote && (fd || !data.is_empty()) {
            return Err(PyValueError::new_err(
                "a remote frame has no data and is no FD frame",
            ));
        }
        let max = if fd { 64 } else { 8 };
        if data.len() > max || length > 8 {
            return Err(PyValueError::new_err(format!(
                "at most {max} data bytes in this frame"
            )));
        }
        let kind = match (remote, fd) {
            (true, _) => FrameKind::Remote {
                len: U4::new(length).ok_or_else(too_big)?,
            },
            (_, true) => FrameKind::Fd { brs, esi: false },
            _ => FrameKind::Data,
        };
        let data = MaxLen::new(data).map_err(|_| PyValueError::new_err("too many data bytes"))?;
        Ok(FrameOwned {
            id: can_id,
            kind,
            data,
        }
        .into())
    }

    /// Reads a frame as `cansend` takes it: `"123#DEADBEEF"`, `"18FF0001#R4"`, `"123##1AABB"` (CAN FD).
    #[staticmethod]
    fn parse(text: &str) -> PyResult<Self> {
        frame_text::parse(text)
            .map(Frame::from)
            .map_err(value_error)
    }

    #[getter]
    fn id(&self) -> u32 {
        self.frame.id.raw()
    }

    /// The ID has 29 bits.
    #[getter]
    fn extended(&self) -> bool {
        self.frame.id.is_extended()
    }

    #[getter]
    fn data(&self) -> std::borrow::Cow<'_, [u8]> {
        self.frame.data.as_slice().into()
    }

    /// Data bytes, or the bytes a remote frame asks for.
    #[getter]
    fn length(&self) -> usize {
        match self.frame.kind {
            FrameKind::Remote { len } => len.value().into(),
            _ => self.frame.data.as_slice().len(),
        }
    }

    #[getter]
    fn remote(&self) -> bool {
        matches!(self.frame.kind, FrameKind::Remote { .. })
    }

    #[getter]
    fn fd(&self) -> bool {
        matches!(self.frame.kind, FrameKind::Fd { .. })
    }

    /// The data phase of an FD frame ran at the data bit rate.
    #[getter]
    fn brs(&self) -> bool {
        matches!(self.frame.kind, FrameKind::Fd { brs: true, .. })
    }

    /// The sender of an FD frame was error passive.
    #[getter]
    fn esi(&self) -> bool {
        matches!(self.frame.kind, FrameKind::Fd { esi: true, .. })
    }

    /// Device time a frame was received at, in s; `None` for one that was not received.
    #[getter]
    fn t(&self) -> Option<f64> {
        self.t
    }

    fn __str__(&self) -> String {
        frame_text::display(&self.frame).to_string()
    }

    fn __repr__(&self) -> String {
        let mut text = format!("CanFrame.parse(\"{}\")", self.__str__());
        if let Some(t) = self.t {
            // a String takes every write
            _ = write!(text, " at {t:.6} s");
        }
        text
    }

    /// The same frame on the bus, received whenever.
    fn __eq__(&self, other: &Self) -> bool {
        self.frame == other.frame
    }

    fn __hash__(&self) -> u64 {
        use std::hash::{DefaultHasher, Hash as _, Hasher as _};
        let mut hasher = DefaultHasher::new();
        self.__str__().hash(&mut hasher);
        hasher.finish()
    }
}

/// What became of the frames given to a `CanBus`.
#[pyclass(
    name = "CanSent",
    module = "portwright",
    frozen,
    get_all,
    skip_from_py_object
)]
pub(crate) struct Sent {
    /// Acknowledged by another node, or sent in loopback.
    pub acknowledged: u64,
    /// The one attempt of a `one_shot` port failed.
    pub failed: u64,
    /// Dropped by `abort()`, or by opening or closing the port.
    pub aborted: u64,
    /// The port could not send them, as it only listens.
    pub rejected: u64,
    /// The answer whether they were sent was lost.
    pub unknown: u64,
    /// Not done yet.
    pub waiting: u64,
}

impl Sent {
    fn of(tx: &CanTx) -> Self {
        let s = tx.sent();
        Sent {
            acknowledged: s.acknowledged,
            failed: s.failed,
            aborted: s.aborted,
            rejected: s.rejected,
            unknown: s.unknown,
            waiting: tx.outstanding(),
        }
    }
}

#[pymethods]
impl Sent {
    fn __repr__(&self) -> String {
        format!(
            "CanSent(acknowledged={}, failed={}, aborted={}, rejected={}, unknown={}, waiting={})",
            self.acknowledged, self.failed, self.aborted, self.rejected, self.unknown, self.waiting
        )
    }
}

/// A CAN port on the bus. One call may wait in `recv` while others send. Iterating gives each received frame.
#[pyclass(name = "CanBus", module = "portwright", frozen, skip_from_py_object)]
pub(crate) struct Bus {
    shared: Arc<Shared>,
    side: Side,
    config: CanConfig,
    rx: Slot<CanRx, ()>,
    tx: Slot<CanTx, ()>,
    lost: Arc<AtomicU64>,
}

fn taken<T>(slot: &Slot<T, ()>, what: &str) -> PyResult<Held<T, ()>> {
    slot.take()
        .map_err(|_in_use| LinkError::new_err(format!("another call {what} on this bus")))?
        .ok_or_else(|| LinkError::new_err("the bus was closed"))
}

impl Bus {
    /// The wait for the next frame, `None` after `timeout`.
    fn next(
        &self,
        timeout: Option<Duration>,
    ) -> PyResult<impl Future<Output = PyResult<Option<Frame>>> + Send + use<>> {
        let mut rx = taken(&self.rx, "receives")?;
        let lost = self.lost.clone();
        Ok(async move {
            let next = async {
                loop {
                    match rx.recv().await.map_err(to_py)? {
                        RxEvent::Frame(r) => return Ok(Some(Frame::from(r))),
                        RxEvent::Lost(n) => _ = lost.fetch_add(n, Ordering::Relaxed),
                    }
                }
            };
            match timeout {
                None => next.await,
                Some(limit) => tokio::time::timeout(limit, next).await.unwrap_or(Ok(None)),
            }
        })
    }
}

#[pymethods]
impl Bus {
    /// Queues `frame`, a `CanFrame` or its text as `cansend` takes it. While the dongle's queue is full it waits up to
    /// `timeout` s, then raises `Timeout`. `flush` says whether the frames were sent.
    #[pyo3(signature = (frame, timeout=1.0))]
    fn send(&self, py: Python<'_>, frame: &Bound<'_, PyAny>, timeout: f64) -> Reply {
        let frame = match frame.extract::<String>() {
            Ok(text) => Frame::parse(&text)?,
            Err(_) => frame.extract::<Frame>()?,
        }
        .frame;
        core_can::check_frame(&frame, &self.config).map_err(PyValueError::new_err)?;
        let limit = duration(timeout, "timeout")?;
        let mut tx = taken(&self.tx, "sends")?;
        self.shared.face().wait(py, async move {
            if tx.send_within(frame, limit).await.map_err(to_py)? {
                Ok(Nothing)
            } else {
                Err(Timeout::new_err(format!(
                    "the frame was not queued in {timeout} s: the bus takes no frames"
                )))
            }
        })
    }

    /// Waits until every frame given to `send` is done on the bus and answers what became of them. It ends early
    /// when none was done for `timeout` s: nobody acknowledges, and `waiting` counts what is left.
    #[pyo3(signature = (timeout=1.0))]
    fn flush(&self, py: Python<'_>, timeout: f64) -> Reply {
        let limit = duration(timeout, "timeout")?;
        let mut tx = taken(&self.tx, "sends")?;
        self.shared.face().wait(py, async move {
            tx.flush_within(limit).await.map_err(to_py)?;
            Ok(Sent::of(&tx))
        })
    }

    /// The next received frame, `None` when none came within `timeout` s. Without `timeout` it waits for ever.
    #[pyo3(signature = (timeout=None))]
    fn recv(&self, py: Python<'_>, timeout: Option<f64>) -> Reply {
        let limit = timeout.map(|s| duration(s, "timeout")).transpose()?;
        let next = self.next(limit)?;
        self.shared.face().wait(py, next)
    }

    /// Received frames that never came here: a queue in the dongle was full.
    #[getter]
    fn lost(&self) -> u64 {
        self.lost.load(Ordering::Relaxed)
    }

    /// The port this bus is on.
    #[getter]
    fn port(&self) -> Port {
        Port {
            shared: self.shared.clone(),
            side: self.side,
        }
    }

    /// Ends the streams. The port stays on the bus, acknowledging frames, until `port.close()`.
    fn close(&self) {
        self.rx.close(());
        self.tx.close(());
    }

    fn __iter__(slf: Py<Self>) -> PyResult<Py<Self>> {
        slf.get().shared.face().require(Face::Blocking, "for")?;
        Ok(slf)
    }

    fn __next__(&self, py: Python<'_>) -> PyResult<Option<Frame>> {
        self.shared.face().require(Face::Blocking, "for")?;
        wait_for(py, self.next(None)?)
    }

    fn __aiter__(slf: Py<Self>) -> PyResult<Py<Self>> {
        slf.get().shared.face().require(Face::Asyncio, "for")?;
        Ok(slf)
    }

    fn __anext__(&self, py: Python<'_>) -> Reply {
        let face = self.shared.face();
        face.require(Face::Asyncio, "for")?;
        let next = self.next(None)?;
        face.wait(py, async move {
            next.await?.ok_or_else(|| PyStopAsyncIteration::new_err(()))
        })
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
        format!("CanBus({:?})", core_can::interface(self.side))
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<CanPorts>()?;
    m.add_class::<Port>()?;
    m.add_class::<State>()?;
    m.add_class::<Frame>()?;
    m.add_class::<Sent>()?;
    m.add_class::<Bus>()?;
    Ok(())
}
