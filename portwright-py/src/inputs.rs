//! `pw.inputs`: the push button and the slide switch of the dongle, and each edge of them (API-13).

use portwright_core::api::{ButtonState, InputEvent, SwitchPosition};
use portwright_core::client::observe::{Stream, StreamEvent};
use portwright_core::device_time::DeviceClock;
use portwright_core::{Error, action_refusal};
use pyo3::prelude::*;

use crate::calls::Reply;
use crate::errors::to_py;
use crate::feed::{Source, iterator};
use crate::levels::{action_name, level};

level!(
    /// The push button and the slide switch of the dongle, as `pw input` shows them.
    Inputs,
    "Inputs"
);

fn position(p: SwitchPosition) -> &'static str {
    match p {
        SwitchPosition::A => "A",
        SwitchPosition::B => "B",
    }
}

/// The push button. The presses are counted by the dongle, so none is missed between two reads.
#[pyclass(module = "portwright", frozen, get_all, skip_from_py_object)]
#[derive(Clone)]
pub(crate) struct Button {
    pub pressed: bool,
    /// Presses since the dongle started.
    pub presses: u32,
    /// How long the last press was held, in s; 0 before the first release.
    pub last_held: f64,
}

impl From<ButtonState> for Button {
    fn from(b: ButtonState) -> Self {
        Button {
            pressed: b.pressed,
            presses: b.presses,
            last_held: b.last_held.to_f64(),
        }
    }
}

#[pymethods]
impl Button {
    fn __repr__(&self) -> String {
        let state = if self.pressed { "pressed" } else { "released" };
        format!(
            "Button({state}, presses={}, last_held={:.3})",
            self.presses, self.last_held
        )
    }
}

/// An edge of the button or the slide switch, or what a press did. `kind` is `"pressed"`, `"released"`, `"switched"`,
/// `"acted"` (the action of `settings.button_action`), `"lost"` (events that did not arrive, `count` says how many) or
/// `"unknown"` (a newer firmware's).
#[pyclass(
    name = "InputEvent",
    module = "portwright",
    frozen,
    get_all,
    skip_from_py_object
)]
#[derive(Clone)]
pub(crate) struct Edge {
    pub kind: &'static str,
    /// Device time in s, `None` when the dongle sends none. It counts from the dongle's start, or from a later turn
    /// of its 71.6 min clock if it ran longer than that before `events()`.
    pub t: Option<f64>,
    /// How long the button was held, in s, of `"released"`.
    pub held: Option<f64>,
    /// The position the switch moved to, `"A"` or `"B"`, of `"switched"`.
    pub to: Option<&'static str>,
    /// What the press did, a value of `settings.button_action`, of `"acted"`.
    pub action: Option<&'static str>,
    /// Why the dongle refused the action, `None` when it was done, of `"acted"`.
    pub refusal: Option<String>,
    /// Events this one stands for: 1, or the number of `"lost"` ones.
    pub count: u64,
}

impl Edge {
    fn new(event: &InputEvent, t: Option<f64>) -> Self {
        let (kind, held, to) = match event {
            InputEvent::Pressed => ("pressed", None, None),
            InputEvent::Released { held } => ("released", Some(held.to_f64()), None),
            InputEvent::Switched { to } => ("switched", None, Some(position(*to))),
            InputEvent::Acted { .. } => ("acted", None, None),
            _ => ("unknown", None, None),
        };
        let (action, refusal) = match event {
            InputEvent::Acted { action, outcome } => {
                (Some(action_name(*action)), action_refusal(outcome))
            }
            _ => (None, None),
        };
        Edge {
            kind,
            t,
            held,
            to,
            action,
            refusal,
            count: 1,
        }
    }

    fn lost(count: u64) -> Self {
        Edge {
            kind: "lost",
            t: None,
            held: None,
            to: None,
            action: None,
            refusal: None,
            count,
        }
    }
}

#[pymethods]
impl Edge {
    fn __repr__(&self) -> String {
        if let Some(action) = self.action {
            return match &self.refusal {
                Some(why) => format!(
                    "InputEvent({:?}, action={action:?}, refusal={why:?})",
                    self.kind
                ),
                None => format!("InputEvent({:?}, action={action:?})", self.kind),
            };
        }
        match (self.held, self.to) {
            (Some(held), _) => format!("InputEvent({:?}, held={held:.3})", self.kind),
            (_, Some(to)) => format!("InputEvent({:?}, to={to:?})", self.kind),
            _ if self.count != 1 => format!("InputEvent({:?}, count={})", self.kind, self.count),
            _ => format!("InputEvent({:?})", self.kind),
        }
    }
}

/// The edges the dongle sends.
pub(crate) struct EdgeSource {
    stream: Stream<InputEvent>,
    clock: DeviceClock,
}

impl Source for EdgeSource {
    type Item = Edge;

    async fn next(&mut self) -> PyResult<Option<Edge>> {
        loop {
            let event = self
                .stream
                .recv_event()
                .await
                .map_err(|e| to_py(Error::Link(format!("Inputs::events: {e}"))))?;
            match event {
                StreamEvent::Item { t, value, .. } => {
                    return Ok(Some(Edge::new(
                        &value,
                        t.and_then(|t| self.clock.time_s(&t)),
                    )));
                }
                StreamEvent::Gap { units, .. } => return Ok(Some(Edge::lost(units))),
                StreamEvent::Disconnected => {
                    return Err(to_py(Error::Link(
                        "the link to the dongle went down".to_owned(),
                    )));
                }
                StreamEvent::Closed => {
                    return Err(to_py(Error::Link(
                        "the dongle closed the event stream".to_owned(),
                    )));
                }
                _ => {}
            }
        }
    }
}

iterator!(
    /// The iterator of `inputs.events()`.
    InputEvents,
    EdgeSource,
    Edge
);

#[pymethods]
impl Inputs {
    /// The push button. While the dongle can't tell, right after its start, it raises `DeviceError` of the kind
    /// `"timeout"`.
    #[getter]
    fn button(&self, py: Python<'_>) -> Reply {
        self.shared.run(py, |d| async move {
            d.inputs().button().await.map(Button::from)
        })
    }

    /// The slide switch, `"A"` or `"B"`. While the dongle can't tell it raises as `button` does; it reads the switch
    /// only with the button released.
    #[getter]
    fn switch(&self, py: Python<'_>) -> Reply {
        self.shared.run(
            py,
            |d| async move { d.inputs().switch().await.map(position) },
        )
    }

    /// Each press, release and move of the switch from now on, as an iterator of `InputEvent`. It runs until `close()`,
    /// the end of its `with` block or a lost link, which raises `LinkError`. Ctrl-C works while it waits.
    fn events(&self, py: Python<'_>) -> Reply {
        let shared = self.shared.clone();
        self.shared.run(py, move |d| async move {
            let clock = d.device().clock().await?;
            let stream = d.inputs().events().await?;
            Ok(InputEvents::new(shared, EdgeSource { stream, clock }))
        })
    }
}

pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<Inputs>()?;
    m.add_class::<Button>()?;
    m.add_class::<Edge>()?;
    m.add_class::<InputEvents>()?;
    Ok(())
}
