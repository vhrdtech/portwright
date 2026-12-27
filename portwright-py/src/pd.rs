//! `pw.pd`: USB PD on the plug, the dongle as the source of the device under test (API-30), and what a charger there
//! offers (API-24).

use portwright_core::api::{CcState, PdContract, PdSource, PdState};
use portwright_core::names;
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;

use crate::calls::Reply;
use crate::levels::{duration, level};
use crate::values::milli;

level!(
    /// USB PD on the plug, as `pw pd` drives it: the dongle as a 5 V source, and what the CC lines show.
    Pd,
    "Pd"
);

/// What a sink asked the source for and got.
#[pyclass(
    name = "PdContract",
    module = "portwright",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(crate) struct PyPdContract {
    /// Which of the offers the sink chose, from 1.
    pub object_position: u32,
    /// In V.
    pub voltage: f64,
    /// Current the sink said it draws, in A.
    pub operating_current: f64,
    /// Most the sink may draw, in A.
    pub max_current: f64,
}

impl From<&PdContract> for PyPdContract {
    fn from(c: &PdContract) -> Self {
        PyPdContract {
            object_position: c.object_position.into(),
            voltage: c.voltage.to_f64(),
            operating_current: c.operating_current.to_f64(),
            max_current: c.max_current.to_f64(),
        }
    }
}

#[pymethods]
impl PyPdContract {
    fn __repr__(&self) -> String {
        format!(
            "PdContract(object_position={}, voltage={:.2}, operating_current={:.2}, max_current={:.2})",
            self.object_position, self.voltage, self.operating_current, self.max_current
        )
    }
}

/// Where the PD source stands. `state` is `"off"`, `"unattached"` (waits for a sink), `"attached"` (negotiates),
/// `"contract"`, `"no-pd"` (a sink without PD, at 5 V), `"failed"` (VBUS off until the sink detaches) or `"unknown"`.
#[pyclass(
    name = "PdState",
    module = "portwright",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(crate) struct PyPdState {
    pub state: &'static str,
    /// The CC line the cable connects, `"CC1"` or `"CC2"`; `None` without a sink.
    pub cc: Option<&'static str>,
    /// The contract in the state `"contract"`, else `None`.
    pub contract: Option<PyPdContract>,
}

impl From<PdState> for PyPdState {
    fn from(s: PdState) -> Self {
        let (cc, contract) = match &s {
            PdState::Attached { cc } | PdState::NoPd { cc } | PdState::Failed { cc } => {
                (Some(*cc), None)
            }
            PdState::Contract { cc, contract } => (Some(*cc), Some(PyPdContract::from(contract))),
            _ => (None, None),
        };
        PyPdState {
            state: names::pd_state(&s),
            cc: cc.map(names::cc_polarity),
            contract,
        }
    }
}

#[pymethods]
impl PyPdState {
    fn __repr__(&self) -> String {
        match self.cc {
            Some(cc) => format!("PdState({:?}, cc={cc:?})", self.state),
            None => format!("PdState({:?})", self.state),
        }
    }
}

/// What the PD source offers: 5 V at `max_current`.
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct PdOffer {
    /// In A.
    pub max_current: f64,
    /// The time the sink has to answer, in s, where it is not the 30 ms of the default.
    pub sender_response: Option<f64>,
}

#[pymethods]
impl PdOffer {
    fn __repr__(&self) -> String {
        format!("PdOffer(max_current={:.2})", self.max_current)
    }
}

/// One supply a charger offers.
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct ChargerOffer {
    /// Its number in the charger's list, from 1.
    pub position: usize,
    /// `"fixed"`, `"PPS"`, `"AVS"`, `"variable"`, `"battery"`, `"EPR AVS"`, `"unused"` or `"unknown"`.
    pub kind: &'static str,
    /// The lowest voltage, in V: the same as `max_voltage` for a fixed supply. `None` where the kind is not known.
    pub min_voltage: Option<f64>,
    /// The highest voltage, in V.
    pub max_voltage: Option<f64>,
    /// The most current, in A. `None` for a battery, which gives a power.
    pub max_current: Option<f64>,
    /// The most power, in W.
    pub max_power: Option<f64>,
}

impl From<&portwright_core::pd::ChargerOffer> for ChargerOffer {
    fn from(offer: &portwright_core::pd::ChargerOffer) -> Self {
        let unit = |milli: u32| f64::from(milli) / 1000.0;
        let range = offer.object.voltage_range_mv();
        ChargerOffer {
            position: offer.position,
            kind: offer.object.kind(),
            min_voltage: range.map(|(min, _)| unit(min)),
            max_voltage: range.map(|(_, max)| unit(max)),
            max_current: offer.object.max_current_ma().map(unit),
            max_power: offer.max_power_mw.map(unit),
        }
    }
}

#[pymethods]
impl ChargerOffer {
    fn __repr__(&self) -> String {
        let number = |v: Option<f64>| v.map_or_else(|| "None".to_owned(), |v| format!("{v:.2}"));
        format!(
            "ChargerOffer(position={}, kind={:?}, min_voltage={}, max_voltage={}, max_current={}, max_power={})",
            self.position,
            self.kind,
            number(self.min_voltage),
            number(self.max_voltage),
            number(self.max_current),
            number(self.max_power)
        )
    }
}

/// A charger on the plug and what it offers.
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct Charger {
    /// The current it announces for a device without PD, in A: 0.5, 1.5 or 3.0. `None` where it announces none.
    pub type_c_current: Option<f64>,
    /// The highest plug VBUS while it was connected, in V.
    pub voltage: f64,
    /// The major revision of USB PD it speaks, `None` for a charger without PD.
    pub revision: Option<u8>,
    /// It has offers above 20 V too (EPR). They are not in `offers`.
    pub epr_capable: bool,
    /// How the exchange ended: `"contract"`, `"no-pd"`, `"refused"`, `"no-fit"`, `"no-answer"`, `"disconnected"`,
    /// `"over-voltage"` or `"unknown"`.
    pub end: &'static str,
    /// Empty for a charger without PD.
    pub offers: Vec<ChargerOffer>,
}

impl From<portwright_core::pd::Charger> for Charger {
    fn from(charger: portwright_core::pd::Charger) -> Self {
        Charger {
            type_c_current: charger.rp_current_ma.map(|ma| f64::from(ma) / 1000.0),
            voltage: charger.vbus_v,
            revision: charger.revision,
            epr_capable: charger.epr_capable,
            end: names::pd_caps_end(&charger.end),
            offers: charger.offers.iter().map(ChargerOffer::from).collect(),
        }
    }
}

#[pymethods]
impl Charger {
    fn __repr__(&self) -> String {
        format!(
            "Charger(end={:?}, voltage={:.2}, {} offers)",
            self.end,
            self.voltage,
            self.offers.len()
        )
    }
}

/// The pull that the device under test has on the plug's CC line. Portwright sees it only while it has a pull of its own
/// there: while it gives the plug VBUS, runs as a PD source, has an SWD session on the plug, reads a charger, or is
/// powered from the plug.
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct Cc {
    /// The plug's line with the pull: `"CC1"`, the only one Portwright looks at, or `"unknown"` without a pull. It does not say
    /// which way round the plug is.
    pub line: &'static str,
    /// Its pull: `"Rd"` (a sink), `"Ra"` (a cable's chip or an audio adapter), `"Rp"` (a source), `"open"` (nothing, or a
    /// device with the same pull as Portwright: another source while Portwright gives VBUS), or `"unknown"` while
    /// Portwright has no pull of its own, as with plug VBUS off and no charger.
    pub pull: &'static str,
}

impl From<CcState> for Cc {
    fn from(cc: CcState) -> Self {
        Cc {
            line: names::cc_polarity(cc.polarity),
            pull: names::cc_pull(cc.pull),
        }
    }
}

#[pymethods]
impl Cc {
    fn __repr__(&self) -> String {
        format!("Cc(line={:?}, pull={:?})", self.line, self.pull)
    }
}

#[pymethods]
impl Pd {
    /// Starts the source: Rp on the CC lines, and 5 V at up to `max_current` (0.1 to 3 A) once a sink attaches. An
    /// offer above what the computer side gives is refused. `sender_response` (0.024 to 1 s) gives a slow sink more
    /// time to answer than the specification does. While the source runs, `power` cannot switch VBUS. Answers the
    /// state right after.
    #[pyo3(signature = (max_current=0.5, sender_response=None))]
    fn source_on(&self, py: Python<'_>, max_current: f64, sender_response: Option<f64>) -> Reply {
        milli(max_current, "max_current")?;
        let sender_response_ms = sender_response
            .map(|s| {
                let ms = duration(s, "sender_response")?.as_millis();
                u32::try_from(ms).map_err(|_| {
                    PyValueError::new_err(format!("sender_response out of range: {s}"))
                })
            })
            .transpose()?;
        let source = portwright_core::pd::source(max_current, sender_response_ms);
        self.shared.run(py, move |d| async move {
            d.plug().set_pd_source(source).await?;
            d.plug().pd_state().await.map(PyPdState::from)
        })
    }

    /// Stops the source: CC open, plug VBUS off.
    fn source_off(&self, py: Python<'_>) -> Reply {
        self.shared.act(py, |d| async move {
            d.plug().set_pd_source(PdSource::Off).await
        })
    }

    /// Reads what the charger on the plug offers. The dongle's plug goes into the charger's port, and the computer stays
    /// connected to the receptacle. Waits up to `wait` (1 to 60 s) for the charger, asks it for 5 V at 100 mA, and
    /// lets go again. Refused while plug VBUS is on. Until the charger's VBUS is gone, `power` cannot switch VBUS on.
    #[pyo3(signature = (wait=10.0))]
    fn caps(&self, py: Python<'_>, wait: f64) -> Reply {
        let wait = duration(wait, "wait")?;
        self.shared.run(py, move |d| async move {
            d.plug().pd_caps(wait).await.map(Charger::from)
        })
    }

    /// What the source offers, `None` while it is off.
    #[getter]
    fn source(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            Ok(match d.plug().pd_source().await? {
                PdSource::Source {
                    max_current,
                    sender_response,
                } => Some(PdOffer {
                    max_current: max_current.to_f64(),
                    sender_response: sender_response.map(|s| s.to_f64()),
                }),
                _ => None,
            })
        })
    }

    /// Where the source stands, with the contract once there is one.
    #[getter]
    fn state(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.plug().pd_state().await.map(PyPdState::from)
        })
    }

    /// The pull that the device under test has on the plug's CC line, `"unknown"` while Portwright has none there.
    #[getter]
    fn cc(&self, py: Python<'_>) -> Reply {
        self.shared
            .run(py, |d| async move { d.plug().cc().await.map(Cc::from) })
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Pd>()?;
    m.add_class::<PyPdContract>()?;
    m.add_class::<PyPdState>()?;
    m.add_class::<PdOffer>()?;
    m.add_class::<ChargerOffer>()?;
    m.add_class::<Charger>()?;
    m.add_class::<Cc>()?;
    Ok(())
}
