//! `pw.pd`: USB PD on the plug, the dongle as the source of the device under test (API-30).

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

/// What the plug's CC lines show.
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct Cc {
    /// The line the device under test pulls: `"CC1"`, `"CC2"` or `"unknown"`.
    pub line: &'static str,
    /// Its pull: `"open"`, `"Rd"` (a sink), `"Ra"` (a cable's chip or an audio adapter), `"Rp"` (a source) or
    /// `"unknown"`.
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

    /// What the plug's CC lines show.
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
    m.add_class::<Cc>()?;
    Ok(())
}
