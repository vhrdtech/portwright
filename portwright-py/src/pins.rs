//! The lines of the plug and the header as Python objects: `pw.sbu`, `pw.gpio`, `pw.i2c` and `pw.adc`. A pin or a bus
//! is an object of its own that knows where it is.

use std::sync::Arc;

use portwright_core::adc::{self, Channel, Sample};
use portwright_core::levels::{SbuStatus, Side};
use portwright_core::names;
use portwright_core::pin_watch::{Edges, PinChange, PinWatch};
use portwright_core::ww_gpio::{Level, Mode, Pull};
use portwright_core::ww_i2c::{I2cAddress, MAX_READ_LEN, MAX_WRITE_LEN, MAX_WRITE_READ_LEN};
use portwright_core::{Dongle, Error, Result};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::Shared;
use crate::calls::{Nothing, Reply};
use crate::errors::{PortwrightError, to_py};
use crate::feed::{Source, iterator};
use crate::levels::level;

level!(
    /// The plug SBU lines, as `pw sbu` shows them: one function (UART, I2C, GPIO, SWD, USB) has them at a time.
    Sbu,
    "Sbu"
);

/// Where the plug SBU lines stand. `function` is `"off"` (Hi-Z), `"uart"`, `"i2c"`, `"gpio"`, `"swd"`, `"usb"` or
/// `"unknown"`.
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct SbuState {
    pub function: &'static str,
    /// Who has the plug UART: `"wireweaver"` (this API) or `"acm"` (the serial port of the computer); `None` while
    /// another function has the lines.
    pub uart_owner: Option<&'static str>,
    /// Signal level of the lines in V, 0 while VIO is off.
    pub level: f64,
    /// The pull-ups are asked for.
    pub pullups: bool,
}

impl From<SbuStatus> for SbuState {
    fn from(s: SbuStatus) -> Self {
        SbuState {
            function: names::sbu_function(s.function),
            uart_owner: names::uart_owner(s.function),
            level: s.level.to_f64(),
            pullups: s.pullups,
        }
    }
}

#[pymethods]
impl SbuState {
    fn __repr__(&self) -> String {
        format!(
            "SbuState(function={:?}, level={:.3}, pullups={})",
            self.function,
            self.level,
            py_bool(self.pullups)
        )
    }
}

/// `b` as Python writes it.
fn py_bool(b: bool) -> &'static str {
    if b { "True" } else { "False" }
}

#[pymethods]
impl Sbu {
    /// What has the lines, their level and pull-ups.
    #[getter]
    fn state(&self, py: Python<'_>) -> Reply {
        self.shared.run(
            py,
            |d| async move { d.sbu().status().await.map(SbuState::from) },
        )
    }

    /// The pull-ups of both lines to VIO, for an I2C bus without its own.
    #[getter]
    fn pullups(&self, py: Python<'_>) -> Reply {
        self.shared
            .run(py, |d| async move { d.sbu().pullups().await })
    }

    /// Sets `pullups`: what an assignment does, as a call that asyncio can await.
    fn set_pullups(&self, py: Python<'_>, on: bool) -> Reply {
        self.shared
            .act(py, move |d| async move { d.sbu().set_pullups(on).await })
    }

    #[setter(pullups)]
    fn assign_pullups(&self, py: Python<'_>, on: bool) -> PyResult<()> {
        self.shared
            .assign("set_pullups", || self.set_pullups(py, on))
    }

    /// Takes both lines to Hi-Z, whatever had them: a UART, an SWD session.
    fn release(&self, py: Python<'_>) -> Reply {
        self.shared
            .act(py, |d| async move { d.sbu().release().await })
    }

    /// Routes port 4 of the USB hub to the lines, or with `False` takes it off (variant Plus).
    #[pyo3(signature = (enabled=true))]
    fn route_usb(&self, py: Python<'_>, enabled: bool) -> Reply {
        self.shared
            .act(py, move |d| async move { d.sbu().route_usb(enabled).await })
    }
}

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// The general-purpose pins: `plug.sbu1`, `plug.sbu2`, `header.h0` to `header.h3`.
    Gpio,
    "Gpio"
);

#[pymethods]
impl Gpio {
    /// The plug SBU lines as pins, at the level of VIO.
    #[getter]
    fn plug(&self) -> PlugPins {
        PlugPins::new(&self.shared)
    }

    /// The header lines as pins: H1 to H3 at the level of VIO, H0 at 3.3 V.
    #[getter]
    fn header(&self) -> HeaderPins {
        HeaderPins::new(&self.shared)
    }
}

level!(
    /// The pins of the plug: `sbu1` and `sbu2`.
    PlugPins,
    "PlugPins"
);

#[pymethods]
impl PlugPins {
    #[getter]
    fn sbu1(&self) -> Pin {
        Pin::new(&self.shared, Side::Plug, 0, "sbu1")
    }

    #[getter]
    fn sbu2(&self) -> Pin {
        Pin::new(&self.shared, Side::Plug, 1, "sbu2")
    }
}

level!(
    /// The pins of the header: `h0` to `h3`. H1 and H2 are the header UART and I2C bus too.
    HeaderPins,
    "HeaderPins"
);

#[pymethods]
impl HeaderPins {
    #[getter]
    fn h0(&self) -> Pin {
        Pin::new(&self.shared, Side::Header, 0, "h0")
    }

    #[getter]
    fn h1(&self) -> Pin {
        Pin::new(&self.shared, Side::Header, 1, "h1")
    }

    #[getter]
    fn h2(&self) -> Pin {
        Pin::new(&self.shared, Side::Header, 2, "h2")
    }

    #[getter]
    fn h3(&self) -> Pin {
        Pin::new(&self.shared, Side::Header, 3, "h3")
    }
}

/// The mode a script names, with the pull that comes with it.
fn mode_of(name: &str) -> PyResult<(Mode, Option<Pull>)> {
    Ok(match name {
        "input" => (Mode::Input, None),
        "input-pullup" => (Mode::Input, Some(Pull::Up)),
        "input-pulldown" => (Mode::Input, Some(Pull::Down)),
        "output" => (Mode::PushPullOutput, None),
        "open-drain" => (Mode::OpenDrainOutput, None),
        "off" => (Mode::Analog, None),
        _ => {
            return Err(PyValueError::new_err(format!(
                "pin mode \"input\", \"input-pullup\", \"input-pulldown\", \"output\", \"open-drain\" or \"off\", \
                 not {name:?}"
            )));
        }
    })
}

fn pull_of(name: &str) -> PyResult<Pull> {
    match name {
        "none" => Ok(Pull::None),
        "up" => Ok(Pull::Up),
        "down" => Ok(Pull::Down),
        _ => Err(PyValueError::new_err(format!(
            "pull \"none\", \"up\" or \"down\", not {name:?}"
        ))),
    }
}

fn level_of(high: bool) -> Level {
    if high { Level::High } else { Level::Low }
}

/// One pin. It keeps its mode when the script ends: set `mode` to `"off"` to let go of it.
#[pyclass(module = "portwright", frozen, skip_from_py_object)]
pub(crate) struct Pin {
    shared: Arc<Shared>,
    side: Side,
    index: u32,
    name: &'static str,
}

impl Pin {
    fn new(shared: &Arc<Shared>, side: Side, index: u32, name: &'static str) -> Self {
        Pin {
            shared: shared.clone(),
            side,
            index,
            name,
        }
    }
}

#[pymethods]
impl Pin {
    /// `"sbu1"`, `"h0"`, ...
    #[getter]
    fn name(&self) -> &'static str {
        self.name
    }

    /// `"input"`, `"output"`, `"open-drain"`, `"off"` (let go of) or `"alternate"` (a UART or I2C has it). It is set
    /// to one of the first four, or to `"input-pullup"` or `"input-pulldown"`, which set `pull` too.
    #[getter]
    fn mode(&self, py: Python<'_>) -> Reply {
        let (side, pin) = (self.side, self.index);
        self.shared.run(py, move |d| async move {
            d.gpio(side).mode(pin).await.map(names::gpio_mode)
        })
    }

    /// Sets `mode`: what an assignment does, as a call that asyncio can await. An output starts at `value`, or without
    /// one at the level it drove last.
    #[pyo3(signature = (mode, value=None))]
    fn set_mode(&self, py: Python<'_>, mode: &str, value: Option<bool>) -> Reply {
        let (mode, pull) = mode_of(mode)?;
        let initial = value.map(level_of);
        let (side, pin) = (self.side, self.index);
        self.shared.act(py, move |d| async move {
            let gpio = d.gpio(side);
            gpio.set_mode(pin, mode, initial).await?;
            match pull {
                Some(pull) => gpio.set_pull(pin, pull).await,
                None => Ok(()),
            }
        })
    }

    #[setter(mode)]
    fn assign_mode(&self, py: Python<'_>, mode: &str) -> PyResult<()> {
        self.shared
            .assign("set_mode", || self.set_mode(py, mode, None))
    }

    /// The pin's own pull resistor: `"none"`, `"up"` or `"down"`.
    #[getter]
    fn pull(&self, py: Python<'_>) -> Reply {
        let (side, pin) = (self.side, self.index);
        self.shared.run(py, move |d| async move {
            d.gpio(side).pull(pin).await.map(names::gpio_pull)
        })
    }

    /// Sets `pull`: what an assignment does, as a call that asyncio can await.
    fn set_pull(&self, py: Python<'_>, pull: &str) -> Reply {
        let pull = pull_of(pull)?;
        let (side, pin) = (self.side, self.index);
        self.shared.act(py, move |d| async move {
            d.gpio(side).set_pull(pin, pull).await
        })
    }

    #[setter(pull)]
    fn assign_pull(&self, py: Python<'_>, pull: &str) -> PyResult<()> {
        self.shared.assign("set_pull", || self.set_pull(py, pull))
    }

    /// The level on the line, `True` for high, in any mode. Setting it drives the line: an open-drain output stays one,
    /// any other pin becomes an `"output"`. Power the device under test first, or the pin feeds it.
    #[getter]
    fn value(&self, py: Python<'_>) -> Reply {
        let (side, pin) = (self.side, self.index);
        self.shared.run(py, move |d| async move {
            d.gpio(side)
                .input_level(pin)
                .await
                .map(|level| level.is_high())
        })
    }

    /// Sets `value`: what an assignment does, as a call that asyncio can await.
    fn set_value(&self, py: Python<'_>, high: bool) -> Reply {
        let (side, pin) = (self.side, self.index);
        self.shared.act(py, move |d| async move {
            d.gpio(side).drive(pin, level_of(high)).await
        })
    }

    #[setter(value)]
    fn assign_value(&self, py: Python<'_>, high: bool) -> PyResult<()> {
        self.shared.assign("set_value", || self.set_value(py, high))
    }

    /// Flips an output. A pin in another mode is left alone and raises `Error`.
    fn toggle(&self, py: Python<'_>) -> Reply {
        let (side, pin, name) = (self.side, self.index, self.name);
        let dongle = self.shared.dongle()?;
        self.shared.face().call(py, async move {
            match dongle.gpio(side).flip(pin).await.map_err(to_py)? {
                Ok(()) => Ok(Nothing),
                Err(mode) => Err(PortwrightError::new_err(format!(
                    "{name} is {}, not an output: set its `value` or `mode` first",
                    names::gpio_mode(mode)
                ))),
            }
        })
    }

    /// Each edge on the pin from now on, as an iterator of `PinEvent`: `edge` is `"rising"`, `"falling"` or `"both"`.
    /// The dongle stamps the edges itself, in any mode but `"off"`; an output gives its own. It runs until `close()` or
    /// the end of its `with` block. A pin set to `"off"` or taken by another function, and a lost link, raise
    /// `LinkError`. Ctrl-C works while it waits.
    #[pyo3(signature = (edge="both"))]
    fn events(&self, py: Python<'_>, edge: &str) -> Reply {
        let edges = edges_of(edge)?;
        let pin = (self.side, self.index);
        let shared = self.shared.clone();
        self.shared.run(py, move |d| async move {
            let watch = d.watch_pins(&[pin], edges).await?;
            Ok(PinEvents::new(shared, PinSource(watch)))
        })
    }

    fn __repr__(&self) -> String {
        format!("Pin({:?})", self.name)
    }
}

fn edges_of(name: &str) -> PyResult<Edges> {
    match name {
        "rising" => Ok(Edges::Rising),
        "falling" => Ok(Edges::Falling),
        "both" => Ok(Edges::Both),
        _ => Err(PyValueError::new_err(format!(
            "edge \"rising\", \"falling\" or \"both\", not {name:?}"
        ))),
    }
}

/// An edge on a pin. `kind` is `"rising"`, `"falling"` or `"lost"`: edges that came faster than the dongle takes them,
/// at least `count` before the next one.
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct PinEvent {
    pub kind: &'static str,
    /// Device time in s, exact to the µs; `None` of `"lost"`. It counts from the dongle's start, or from a later turn
    /// of its 71.6 min clock if it ran longer than that before `events()`.
    pub t: Option<f64>,
    /// Edges this one stands for: 1, or the least number of `"lost"` ones.
    pub count: u64,
}

#[pymethods]
impl PinEvent {
    fn __repr__(&self) -> String {
        match self.t {
            Some(t) => format!("PinEvent({:?}, t={t:.6})", self.kind),
            None => format!("PinEvent({:?}, count={})", self.kind, self.count),
        }
    }
}

/// The edges of one pin.
pub(crate) struct PinSource(PinWatch);

impl Source for PinSource {
    type Item = PinEvent;

    async fn next(&mut self) -> PyResult<Option<PinEvent>> {
        let Ok(event) = self.0.recv_event().await else {
            let why = "the link to the dongle went down".to_owned();
            return Err(to_py(Error::Link(why)));
        };
        Ok(Some(match event.change {
            PinChange::Edge { is_rising, t_s } => PinEvent {
                kind: if is_rising { "rising" } else { "falling" },
                t: t_s,
                count: 1,
            },
            PinChange::Lost(count) => PinEvent {
                kind: "lost",
                t: None,
                count,
            },
            PinChange::Ended => {
                return Err(to_py(Error::Link(format!(
                    "{} gives no more edges: it was set to \"off\", or another function took it",
                    names::gpio_pin(event.pin)
                ))));
            }
        }))
    }
}

iterator!(
    /// The iterator of `pin.events()`.
    PinEvents,
    PinSource,
    PinEvent
);

// ---------------------------------------------------------------------------------------------------------------

/// SCL frequency of a bus without a `speed`, Hz.
const I2C_SPEED_DEFAULT_HZ: u32 = 100_000;

level!(
    /// The I2C buses, the dongle as master: `plug()` on the SBU lines, `header()` on H1 (SCL) and H2 (SDA).
    I2c,
    "I2c"
);

#[pymethods]
impl I2c {
    /// The bus on the plug SBU lines. `speed` is the SCL frequency in Hz (10 000 to 400 000). `pullups` switches the
    /// dongle's pull-ups on or off with each transfer, and they stay so (`sbu.pullups`); `None` leaves them alone.
    /// Set `vio.level` first.
    #[pyo3(signature = (pullups=None, speed=I2C_SPEED_DEFAULT_HZ))]
    fn plug(&self, pullups: Option<bool>, speed: u32) -> I2cBus {
        I2cBus {
            shared: self.shared.clone(),
            setup: BusSetup {
                side: Side::Plug,
                speed_hz: speed,
                pullups,
            },
        }
    }

    /// The bus on H1 and H2, with pull-ups on the board. `speed` is the SCL frequency in Hz (10 000 to 400 000).
    #[pyo3(signature = (speed=I2C_SPEED_DEFAULT_HZ))]
    fn header(&self, speed: u32) -> I2cBus {
        I2cBus {
            shared: self.shared.clone(),
            setup: BusSetup {
                side: Side::Header,
                speed_hz: speed,
                pullups: None,
            },
        }
    }
}

/// A bus and how a transfer takes it.
#[derive(Clone, Copy)]
struct BusSetup {
    side: Side,
    speed_hz: u32,
    /// What the plug's pull-ups are set to before a transfer; `None` leaves them.
    pullups: Option<bool>,
}

impl BusSetup {
    async fn set_pullups(self, dongle: &Dongle) -> Result<()> {
        match self.pullups {
            Some(on) => dongle.sbu().set_pullups(on).await,
            None => Ok(()),
        }
    }

    async fn scan(self, dongle: &Dongle) -> Result<Vec<I2cAddress>> {
        self.set_pullups(dongle).await?;
        let i2c = dongle.i2c(self.side);
        i2c.as_master(self.speed_hz, i2c.scan()).await
    }

    /// `len` bytes from `address`, after `write` and a repeated start when that is not empty.
    async fn read(
        self,
        dongle: &Dongle,
        address: I2cAddress,
        write: &[u8],
        len: u16,
    ) -> Result<Vec<u8>> {
        self.set_pullups(dongle).await?;
        let i2c = dongle.i2c(self.side);
        i2c.as_master(self.speed_hz, i2c.read(address, write, len))
            .await
    }

    async fn write(self, dongle: &Dongle, address: I2cAddress, data: &[u8]) -> Result<()> {
        self.set_pullups(dongle).await?;
        let i2c = dongle.i2c(self.side);
        i2c.as_master(self.speed_hz, i2c.write(address, data)).await
    }
}

/// An I2C bus. Each call takes the lines, does its transfer and gives them back, so nothing is left to close. A device
/// that does not answer raises `DeviceError`.
#[pyclass(module = "portwright", frozen, skip_from_py_object)]
pub(crate) struct I2cBus {
    shared: Arc<Shared>,
    setup: BusSetup,
}

fn i2c_address(address: u8) -> PyResult<I2cAddress> {
    I2cAddress::seven(address).ok_or_else(|| {
        PyValueError::new_err(format!(
            "a 7-bit I2C address is 0x00 to 0x7f, not {address:#04x}"
        ))
    })
}

/// Refuses a transfer the firmware has none of: no bytes, or more than `max`.
fn check_len(count: usize, max: u16, what: &str) -> PyResult<()> {
    if (1..=usize::from(max)).contains(&count) {
        return Ok(());
    }
    Err(PyValueError::new_err(format!(
        "{what} must be 1 to {max} bytes, not {count}"
    )))
}

impl I2cBus {
    fn read_after(&self, py: Python<'_>, address: u8, write: Vec<u8>, length: u16) -> Reply {
        let address = i2c_address(address)?;
        check_len(usize::from(length), MAX_READ_LEN.get(), "length")?;
        let setup = self.setup;
        self.shared.run(py, move |d| async move {
            setup.read(&d, address, &write, length).await
        })
    }
}

#[pymethods]
impl I2cBus {
    /// The 7-bit addresses that answer.
    fn scan(&self, py: Python<'_>) -> Reply {
        let setup = self.setup;
        self.shared.run(py, move |d| async move {
            let found = setup.scan(&d).await?;
            // numbers, where a list of u8 would become bytes
            Ok(found
                .iter()
                .filter_map(|a| match a {
                    I2cAddress::Seven(a) => Some(u32::from(a.value())),
                    _ => None,
                })
                .collect::<Vec<u32>>())
        })
    }

    /// Reads `length` bytes from the device at `address`, at most 512.
    fn read(&self, py: Python<'_>, address: u8, length: u16) -> Reply {
        self.read_after(py, address, Vec::new(), length)
    }

    /// Writes `data`, 1 to 512 bytes, to the device at `address`.
    fn write(&self, py: Python<'_>, address: u8, data: Vec<u8>) -> Reply {
        let address = i2c_address(address)?;
        check_len(data.len(), MAX_WRITE_LEN.get(), "data")?;
        let setup = self.setup;
        self.shared.act(
            py,
            move |d| async move { setup.write(&d, address, &data).await },
        )
    }

    /// Writes `data`, 1 to 64 bytes, then after a repeated start reads `length` bytes: with a register's number as
    /// `data`, most devices answer the registers from it on.
    fn write_read(&self, py: Python<'_>, address: u8, data: Vec<u8>, length: u16) -> Reply {
        check_len(data.len(), MAX_WRITE_READ_LEN.get(), "data")?;
        self.read_after(py, address, data, length)
    }

    /// The byte in register `reg` of the device at `address`, as a number.
    fn read_reg(&self, py: Python<'_>, address: u8, reg: u8) -> Reply {
        let address = i2c_address(address)?;
        let setup = self.setup;
        self.shared.run(py, move |d| async move {
            let bytes = setup.read(&d, address, &[reg], 1).await?;
            bytes
                .first()
                .copied()
                .ok_or_else(|| Error::Link("the I2C read answered no byte".to_owned()))
        })
    }

    /// Writes the byte `value` to register `reg` of the device at `address`.
    fn write_reg(&self, py: Python<'_>, address: u8, reg: u8, value: u8) -> Reply {
        self.write(py, address, vec![reg, value])
    }

    fn __repr__(&self) -> String {
        format!(
            "I2cBus({:?}, speed={})",
            self.setup.side, self.setup.speed_hz
        )
    }
}

// ---------------------------------------------------------------------------------------------------------------

level!(
    /// The analog channels, as `pw adc` reads them: VBUS, current, supply, temperature, SBU lines, H0.
    Adc,
    "Adc"
);

/// An analog channel. `unit` is that of its samples: `"V"`, `"A"` or `"°C"`.
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct AdcChannel {
    pub index: u32,
    pub name: String,
    pub unit: String,
    /// Resolution of the converter in bits.
    pub bits: u32,
    /// Calibrated on this dongle, or nominal only.
    pub calibrated: bool,
}

impl From<&Channel> for AdcChannel {
    fn from(c: &Channel) -> Self {
        AdcChannel {
            index: c.index.into(),
            name: c.name.clone(),
            unit: c.unit.clone(),
            bits: c.bits.into(),
            calibrated: c.calibrated,
        }
    }
}

#[pymethods]
impl AdcChannel {
    fn __repr__(&self) -> String {
        format!(
            "AdcChannel(index={}, name={:?}, unit=\"{}\")",
            self.index, self.name, self.unit
        )
    }
}

/// One sample of an analog channel: `value` in `unit` (`"V"`, `"A"` or `"°C"`).
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct AdcSample {
    /// The channel's name.
    pub channel: String,
    pub value: f64,
    pub unit: String,
    /// The converter's code.
    pub raw: u32,
    /// Device time of the sample in s.
    pub t: f64,
}

impl From<Sample> for AdcSample {
    fn from(s: Sample) -> Self {
        AdcSample {
            channel: s.channel.name,
            value: s.value,
            unit: s.channel.unit,
            raw: s.raw,
            t: s.t_ms as f64 / 1e3,
        }
    }
}

#[pymethods]
impl AdcSample {
    fn __repr__(&self) -> String {
        format!(
            "AdcSample(channel={:?}, value={:.3}, unit=\"{}\")",
            self.channel, self.value, self.unit
        )
    }
}

#[pymethods]
impl Adc {
    /// The channels of this dongle, in the order of their index.
    fn channels(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            let channels = adc::channels(&d).await?;
            Ok(channels.iter().map(AdcChannel::from).collect::<Vec<_>>())
        })
    }

    /// Samples `channel`, a name (`"vbus_in"`, `"h0"`) or an index. A line another function has is not sampled, and
    /// `"sbu1"` and `"sbu2"` need VIO: both raise `DeviceError`.
    fn read(&self, py: Python<'_>, channel: &Bound<'_, PyAny>) -> Reply {
        let wanted = match channel.extract::<usize>() {
            Ok(index) => index.to_string(),
            Err(_) => channel.extract::<String>()?,
        };
        let dongle = self.shared.dongle()?;
        self.shared.face().call(py, async move {
            let channels = adc::channels(&dongle).await.map_err(to_py)?;
            let channel = adc::find(&channels, &wanted).ok_or_else(|| {
                let known: Vec<&str> = channels.iter().map(|c| c.name.as_str()).collect();
                PyValueError::new_err(format!(
                    "no channel {wanted:?}: the channels are {}",
                    known.join(", ")
                ))
            })?;
            let sample = adc::read(&dongle, channel).await.map_err(to_py)?;
            Ok(AdcSample::from(sample))
        })
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Sbu>()?;
    m.add_class::<SbuState>()?;
    m.add_class::<Gpio>()?;
    m.add_class::<PlugPins>()?;
    m.add_class::<HeaderPins>()?;
    m.add_class::<Pin>()?;
    m.add_class::<PinEvent>()?;
    m.add_class::<PinEvents>()?;
    m.add_class::<I2c>()?;
    m.add_class::<I2cBus>()?;
    m.add_class::<Adc>()?;
    m.add_class::<AdcChannel>()?;
    m.add_class::<AdcSample>()?;
    Ok(())
}
