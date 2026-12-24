//! `portwright input` - the push button and the slide switch: their state and each edge (CLI-22, API-13).

use super::settings::{button_action_json, fmt_button_action};
use crate::cli::Format;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;
use clap::Subcommand;
use portwright_core::api::{ButtonState, InputEvent, Second, SwitchPosition};
use portwright_core::client::observe::StreamEvent;
use portwright_core::{DeviceErrorKind, Dongle, action_refusal};
use std::io::{self, Write};

#[derive(Debug, Subcommand)]
pub enum Input {
    /// Show the button, its press count and last hold, and the slide switch's position
    ///
    /// Presses are counted since the dongle started. Position `A` of the switch is off, `B` is on. An input is
    /// `unknown` while the dongle can't tell: the switch when the button is held since the start, both at a voltage
    /// that fits no state.
    ///
    /// Examples: `pw input status`, `pw input status --format json`.
    Status,

    /// Print each press, release and move of the slide switch, and what a press did, until Ctrl-C or `-n` events
    ///
    /// The time is the dongle's own, in seconds since it started. A release says how long the button was held. The
    /// switch is read only while the button is released, so a move made meanwhile comes after the release.
    ///
    /// With an action set (`pw settings set button_action`), a press is followed by the action and what came of it:
    /// `done`, or why the dongle refused it. That of `cycle-vbus` comes at the end of the cycle.
    ///
    /// Examples: `pw input watch`, `pw input watch -n 1 --format jsonl`.
    Watch {
        /// Stop after this many events
        #[arg(short = 'n', long, value_parser = clap::value_parser!(u64).range(1..))]
        count: Option<u64>,
    },
}

fn position_name(position: SwitchPosition) -> &'static str {
    match position {
        SwitchPosition::A => "A",
        SwitchPosition::B => "B",
    }
}

/// Seconds, rounded to the ms the dongle counts in.
fn seconds(t: &Second) -> f64 {
    to_ms(t.to_f64())
}

fn to_ms(t_s: f64) -> f64 {
    (t_s * 1e3).round() / 1e3
}

/// `pw input status`; `None`: the dongle can't tell.
struct Status {
    button: Option<ButtonState>,
    switch: Option<SwitchPosition>,
}

impl Status {
    /// How long the last press was held, `None` before the first release.
    fn last_held_s(&self) -> Option<f64> {
        let held_s = seconds(&self.button.as_ref()?.last_held);
        (held_s > 0.0).then_some(held_s)
    }

    fn button_name(&self) -> Option<&'static str> {
        let button = self.button.as_ref()?;
        Some(if button.pressed {
            "pressed"
        } else {
            "released"
        })
    }
}

impl Render for Status {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let state = |name: Option<&'static str>| match name {
            Some(name) => th.value(name),
            None => th.warn("unknown"),
        };
        writeln!(out, "{}: {}", th.key("button"), state(self.button_name()))?;
        if let Some(button) = &self.button {
            writeln!(out, "{}: {}", th.key("presses"), th.value(button.presses))?;
            let held = self
                .last_held_s()
                .map_or_else(|| "none".to_owned(), |s| format!("{s:.3} s"));
            writeln!(out, "{}: {}", th.key("last held"), th.value(held))?;
        }
        let position = state(self.switch.map(position_name));
        writeln!(out, "{}: {}", th.key("switch"), position)
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "button": self.button_name(),
            "presses": self.button.as_ref().map(|b| b.presses),
            "last_held_s": self.last_held_s(),
            "switch": self.switch.map(position_name),
        })
    }
}

/// `value`, or `None` when the dongle answers that it can't tell.
fn known<T>(value: portwright_core::Result<T>) -> portwright_core::Result<Option<T>> {
    match value {
        Ok(value) => Ok(Some(value)),
        Err(e) if e.device_kind() == Some(DeviceErrorKind::Timeout) => Ok(None),
        Err(e) => Err(e),
    }
}

async fn status(dongle: &Dongle) -> portwright_core::Result<Status> {
    let inputs = dongle.inputs();
    Ok(Status {
        button: known(inputs.button().await)?,
        switch: known(inputs.switch().await)?,
    })
}

/// One line of `pw input watch`.
struct Edge {
    /// Device time since the dongle started.
    t_s: Option<f64>,
    event: InputEvent,
}

impl Render for Edge {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let time = match self.t_s {
            Some(t) => format!("{t:>10.3}s"),
            None => format!("{:>11}", "?"),
        };
        let what = match &self.event {
            InputEvent::Pressed => "pressed".to_owned(),
            InputEvent::Released { held } => format!("released after {:.3} s", seconds(held)),
            InputEvent::Switched { to } => format!("switched to {}", position_name(*to)),
            InputEvent::Acted { action, outcome } => {
                let action = fmt_button_action(*action);
                match action_refusal(outcome) {
                    None => format!("{action} done"),
                    Some(why) => {
                        let line = format!("{action} not done: {why}");
                        return writeln!(out, "{}  {}", th.dim(time), th.warn(line));
                    }
                }
            }
            #[allow(unreachable_patterns)] // an event of a newer firmware
            _ => "unknown".to_owned(),
        };
        writeln!(out, "{}  {}", th.dim(time), th.value(what))
    }

    fn json(&self) -> serde_json::Value {
        let mut line = match &self.event {
            InputEvent::Pressed => serde_json::json!({ "event": "pressed" }),
            InputEvent::Released { held } => {
                serde_json::json!({ "event": "released", "held_s": seconds(held) })
            }
            InputEvent::Switched { to } => {
                serde_json::json!({ "event": "switched", "to": position_name(*to) })
            }
            InputEvent::Acted { action, outcome } => {
                let refusal = action_refusal(outcome);
                serde_json::json!({
                    "event": "acted",
                    "action": button_action_json(*action),
                    "done": refusal.is_none(),
                    "refusal": refusal,
                })
            }
            #[allow(unreachable_patterns)] // an event of a newer firmware
            _ => serde_json::json!({ "event": "unknown" }),
        };
        line["t_s"] = serde_json::json!(self.t_s);
        line
    }
}

fn watch(ctx: &Context, count: Option<u64>) -> anyhow::Result<ExitCode> {
    if matches!(ctx.format, Format::Json) {
        anyhow::bail!("`input watch` streams data: use `--format text` or `--format jsonl`");
    }
    let mut out = Output::stdout(ctx);
    let selector = super::selector(ctx)?;
    super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let mut clock = dongle.device().clock().await?;
        let mut events = dongle.inputs().events().await?;
        let mut left = count.unwrap_or(u64::MAX);
        while left > 0 {
            tokio::select! {
                event = events.recv_event() => match event {
                    Ok(StreamEvent::Item { t, value, .. }) => {
                        let t_s = t.and_then(|t| clock.time_s(&t)).map(to_ms);
                        out.record(&Edge { t_s, event: value })?;
                        left -= 1;
                    }
                    Ok(StreamEvent::Gap { units, .. }) => {
                        ctx.warn_loss(format!("{units} event(s) lost"));
                    }
                    Ok(StreamEvent::Disconnected) => {
                        anyhow::bail!("the link to the dongle went down");
                    }
                    Ok(StreamEvent::Closed) => anyhow::bail!("the dongle closed the event stream"),
                    Ok(_) => {}
                    Err(e) => anyhow::bail!("input event stream: {e}"),
                },
                _ = tokio::signal::ctrl_c() => break,
            }
        }
        dongle.close().await?;
        Ok(ExitCode::Success)
    })
}

pub fn run(ctx: &Context, command: Input) -> anyhow::Result<ExitCode> {
    match command {
        Input::Status => {
            let status = super::with_dongle(ctx, async |dongle| status(dongle).await)?;
            Output::stdout(ctx).emit(&status)?;
            Ok(ExitCode::Success)
        }
        Input::Watch { count } => watch(ctx, count),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::render;
    use portwright_core::api::{ActionOutcome, ButtonAction, PowerError};
    use portwright_core::mock::{MockDevice, MockDeviceExt as _};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn status_text_and_json() {
        let mock = MockDevice::start("cli/input_status");
        let dongle = mock.open().await.unwrap();
        let s = status(&dongle).await.unwrap();
        let text = render(Format::Text, &s);
        assert_eq!(
            text.trim_end(),
            "button: released\npresses: 0\nlast held: none\nswitch: A"
        );
        mock.with(|s| {
            s.click_button(300);
            s.move_switch(SwitchPosition::B);
        })
        .await;
        let s = status(&dongle).await.unwrap();
        let text = render(Format::Text, &s);
        assert_eq!(
            text.trim_end(),
            "button: released\npresses: 1\nlast held: 0.300 s\nswitch: B"
        );
        assert_eq!(
            s.json(),
            serde_json::json!({
                "button": "released",
                "presses": 1,
                "last_held_s": 0.3,
                "switch": "B",
            })
        );
        dongle.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn unknown_inputs_are_shown_as_such() {
        let mock = MockDevice::start("cli/input_unknown");
        let dongle = mock.open().await.unwrap();
        mock.with(|s| {
            s.faults.button_mv = Some(1_000);
            s.hold_inputs(600);
        })
        .await;
        let s = status(&dongle).await.unwrap();
        let text = render(Format::Text, &s);
        assert_eq!(text.trim_end(), "button: unknown\nswitch: unknown");
        assert!(s.json()["button"].is_null());
        dongle.close().await.unwrap();
    }

    #[test]
    fn edges_as_text_and_json() {
        let held = Second::milli(1_250);
        let to = SwitchPosition::B;
        for (event, text, json) in [
            (
                InputEvent::Pressed,
                "    12.345s  pressed",
                serde_json::json!({ "t_s": 12.345, "event": "pressed" }),
            ),
            (
                InputEvent::Released { held },
                "    12.345s  released after 1.250 s",
                serde_json::json!({ "t_s": 12.345, "event": "released", "held_s": 1.25 }),
            ),
            (
                InputEvent::Switched { to },
                "    12.345s  switched to B",
                serde_json::json!({ "t_s": 12.345, "event": "switched", "to": "B" }),
            ),
            (
                InputEvent::Acted {
                    action: ButtonAction::CycleVbus,
                    outcome: ActionOutcome::Done,
                },
                "    12.345s  cycle-vbus done",
                serde_json::json!({
                    "t_s": 12.345,
                    "event": "acted",
                    "action": "cycle_vbus",
                    "done": true,
                    "refusal": null,
                }),
            ),
            (
                InputEvent::Acted {
                    action: ButtonAction::ToggleVbus,
                    outcome: ActionOutcome::Power(PowerError::CycleRunning),
                },
                "    12.345s  toggle-vbus not done: Refused: a cycle is running",
                serde_json::json!({
                    "t_s": 12.345,
                    "event": "acted",
                    "action": "toggle_vbus",
                    "done": false,
                    "refusal": "Refused: a cycle is running",
                }),
            ),
        ] {
            let edge = Edge {
                t_s: Some(12.345),
                event,
            };
            assert_eq!(render(Format::Text, &edge).trim_end(), text);
            assert_eq!(edge.json(), json);
        }
    }
}
