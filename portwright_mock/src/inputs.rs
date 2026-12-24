//! The mock's `inputs` (API-13): a finger on the button and the slide switch of a simulated board, read through the
//! firmware's own decoder ([portwright_board::button]) at the pace of its ADC. The time a test holds an input is
//! simulated, so nothing waits for it. A press does what `inputs.button_action` says ([`MockState::press_action`]).

use portwright_api::{ButtonAction, ButtonState, SwitchPosition};
use portwright_board::button::{Button, ButtonEvent, Edge, Inputs, Reading, Switch, pin_mv};
use portwright_board::shortcut::{Action, Refused};
use wire_weaver::EventOut;

use super::pace::{Counting, SentCount};
use super::{MockServer, MockState};

/// Time between two readings, as the firmware's ADC updates.
const UPDATE_MS: u32 = 15;
/// Long enough for the decoder to settle after any change.
const SETTLE_MS: u32 = 150;
/// The mock's supply, `adc.read` of `vdda` on a good board.
const VDDA_MV: u16 = 3_300;

/// What a test does to the inputs and what the firmware's decoder makes of it, worked through [`MockState`].
#[derive(Clone, Debug)]
pub struct MockInputs {
    decoded: Inputs,
    button: Button,
    switch: Switch,
    /// Clock of the readings, ms.
    now_ms: u32,
    /// What came of a press, known only at the end of its cycle.
    acting: Option<Acted>,
}

#[derive(Clone, Copy, Debug)]
struct Acted {
    at_ms: u32,
    action: Action,
    result: Result<(), Refused>,
}

impl MockInputs {
    /// A board that has been running for a moment, button released, switch at `A`.
    pub(crate) fn new() -> Self {
        let mut inputs = MockInputs {
            decoded: Inputs::new(),
            button: Button::Released,
            switch: Switch::Off,
            now_ms: 0,
            acting: None,
        };
        inputs.hold(SETTLE_MS, None);
        inputs
    }

    /// The dongle has run for `ms` when the mock starts.
    pub(crate) fn set_now_ms(&mut self, ms: u32) {
        self.now_ms = ms;
    }

    /// `ms` of readings, `pin_mv` in place of what the inputs give. Answers when the button went down in them.
    fn hold(&mut self, ms: u32, pin_mv: Option<u16>) -> Option<u32> {
        let mut pressed_ms = None;
        for _ in 0..ms.div_ceil(UPDATE_MS) {
            self.now_ms = self.now_ms.wrapping_add(UPDATE_MS);
            let reading = Reading {
                pin_mv: pin_mv.unwrap_or(self.pin_mv()),
                vdda_mv: VDDA_MV,
                t_ms: self.now_ms,
            };
            let update = self.decoded.on_reading(Some(reading), self.now_ms);
            if update.events.button == Some(ButtonEvent::Pressed) {
                pressed_ms = Some(self.now_ms);
            }
        }
        pressed_ms
    }

    /// What the next press does.
    pub(crate) fn set_action(&mut self, action: Option<Action>) {
        self.decoded.set_action(action);
    }

    /// `inputs.button_action`.
    pub(crate) fn action(&self) -> ButtonAction {
        self.decoded
            .action()
            .map_or(ButtonAction::Off, Action::to_api)
    }

    /// Queues what came of the last press; the clock goes on to the time it was known.
    fn end_acting(&mut self) {
        if let Some(acted) = self.acting.take() {
            self.now_ms = self.now_ms.max(acted.at_ms);
            self.decoded.acted(acted.at_ms, acted.action, acted.result);
        }
    }

    /// The voltage of PA7, mV.
    pub(crate) fn pin_mv(&self) -> u16 {
        pin_mv(self.button, self.switch, VDDA_MV)
    }

    /// The firmware starts anew with the inputs as they are.
    pub(crate) fn restart(&mut self, at_boot: &ButtonAction) {
        self.decoded = Inputs::new();
        self.acting = None;
        self.set_action(Action::from_api(*at_boot).unwrap_or_default());
        self.hold(SETTLE_MS, None);
    }

    fn take_edge(&mut self) -> Option<(Edge, u32)> {
        self.decoded.take_edge()
    }
}

impl MockState {
    /// What the firmware makes of the button, `None` while it can't tell: `inputs.button`.
    pub fn button(&self) -> Option<ButtonState> {
        self.inputs.decoded.button()
    }

    /// What the firmware makes of the slide switch, `None` while it can't tell: `inputs.switch`.
    pub fn switch(&self) -> Option<SwitchPosition> {
        self.inputs.decoded.switch()
    }

    /// A finger presses the button and stays on it, long enough for the firmware to see it.
    pub fn press_button(&mut self) {
        self.inputs.button = Button::Pressed;
        self.hold_inputs(SETTLE_MS);
    }

    /// The finger leaves the button.
    pub fn release_button(&mut self) {
        self.inputs.button = Button::Released;
        self.hold_inputs(SETTLE_MS);
    }

    /// Presses the button for `ms`, rounded up to 15 ms, the time between two readings. The debounce swallows a
    /// click under 60 ms.
    pub fn click_button(&mut self, ms: u32) {
        self.inputs.button = Button::Pressed;
        self.read_inputs(ms);
        self.release_button();
    }

    /// Moves the slide switch. With the button held the firmware sees it only after the release.
    pub fn move_switch(&mut self, to: SwitchPosition) {
        self.inputs.switch = Switch::from_api(to);
        self.hold_inputs(SETTLE_MS);
    }

    /// `ms` pass with the inputs as they are, in steps of 15 ms; with `faults.button_mv`, at that voltage. A cycle a
    /// press started runs to its end.
    pub fn hold_inputs(&mut self, ms: u32) {
        self.read_inputs(ms);
        self.inputs.end_acting();
    }

    /// [`Self::hold_inputs`] with the end of a cycle still to tell, as a finger can be off the button before it.
    fn read_inputs(&mut self, ms: u32) {
        let forced = self
            .faults
            .button_mv
            .map(|mv| u16::try_from(mv).unwrap_or(0));
        // the time the scene went on since
        if let Some(scene) = &self.scene {
            let scene_ms = (scene.now_us / 1_000) as u32;
            self.inputs.now_ms = self.inputs.now_ms.max(scene_ms);
        }
        let pressed_ms = self.inputs.hold(ms, forced);
        let Some((pressed_ms, action)) = pressed_ms.zip(self.inputs.decoded.action()) else {
            return;
        };
        let (after_ms, result) = self.press_action(action);
        self.inputs.acting = Some(Acted {
            at_ms: pressed_ms.wrapping_add(after_ms),
            action,
            result,
        });
        if after_ms == 0 || pressed_ms.wrapping_add(after_ms) <= self.inputs.now_ms {
            self.inputs.end_acting();
        }
    }
}

impl MockServer {
    /// Sends the edges a job left on `inputs.events`; they are lost while no host has it open, as in the firmware's
    /// `inputs_pump`.
    pub(crate) async fn send_input_events(&mut self, sink: &mut impl EventOut, count: &SentCount) {
        let sent_us = self.sent_us.clone();
        let mut out = Counting {
            inner: sink,
            count,
            sent: false,
            sent_us: &sent_us,
            scene_us: self.state.scene.as_ref().map(|scene| scene.now_us),
        };
        while let Some((edge, lost)) = self.state.inputs.take_edge() {
            if lost > 0 {
                self.inputs_events_stream.lost(u64::from(lost));
            }
            _ = super::server::api_impl::stream_data_ser()
                .inputs()
                .events_send(
                    &mut self.inputs_events_stream,
                    &edge.to_api(),
                    1,
                    Some(edge.time()),
                    &mut out,
                )
                .await;
        }
    }
}
