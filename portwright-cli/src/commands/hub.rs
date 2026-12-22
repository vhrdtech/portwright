//! `portwright hub` - the state of the USB hub U301 and a manual recovery (CLI-22, API-17). Firmware without the hub
//! items answers `Unimplemented`: "firmware does not support this yet", exit code 4.

use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{KeyValue, Output, Render};
use crate::theme::Theme;
use clap::Subcommand;
use portwright_core::api::{HubLoss, HubPhase, HubState};
use std::io::{self, Write};

#[derive(Debug, Subcommand)]
pub enum Hub {
    /// Show the hub's phase, how often it was recovered since boot and why it was last lost
    ///
    /// The phase is `attached` when the hub works. `lost` and `reset` are seen only while a recovery runs, and the
    /// dongle itself is off USB for about 2 s then.
    ///
    /// Examples: `pw hub status`, `pw hub status --format json`.
    Status,

    /// Reset, configure and attach the hub again
    ///
    /// The dongle and everything behind it drop off USB for about 2 s: the hub resets 100 ms after the answer.
    /// The firmware does this by itself when it finds the hub lost (a brown-out); use it to recover a hub that
    /// the host reports as failed.
    ///
    /// Examples: `pw hub recover`.
    Recover,
}

fn fmt_phase(phase: HubPhase) -> &'static str {
    match phase {
        HubPhase::Reset => "reset",
        HubPhase::Configuring => "configuring",
        HubPhase::Attached => "attached",
        HubPhase::Lost => "lost",
        #[allow(unreachable_patterns)] // a phase of a newer firmware
        _ => "unknown",
    }
}

fn fmt_cause(cause: Option<HubLoss>) -> &'static str {
    match cause {
        None => "none",
        Some(HubLoss::DeviceDropped) => "device-dropped",
        Some(HubLoss::I2cProbe) => "i2c-probe",
        Some(HubLoss::Requested) => "requested",
        #[allow(unreachable_patterns)] // a cause of a newer firmware
        Some(_) => "unknown",
    }
}

/// `pw hub status`.
struct Status(HubState);

impl Render for Status {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let phase = fmt_phase(self.0.phase);
        let phase = if self.0.phase == HubPhase::Attached {
            th.ok(phase)
        } else {
            th.warn(phase)
        };
        writeln!(out, "{}: {}", th.key("phase"), phase)?;
        writeln!(
            out,
            "{}: {}",
            th.key("recoveries"),
            th.value(self.0.recoveries)
        )?;
        writeln!(
            out,
            "{}: {}",
            th.key("last cause"),
            th.value(fmt_cause(self.0.last_cause))
        )
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "phase": fmt_phase(self.0.phase),
            "recoveries": self.0.recoveries,
            "last_cause": self.0.last_cause.map(|c| fmt_cause(Some(c))),
        })
    }
}

pub fn run(ctx: &Context, command: Hub) -> anyhow::Result<ExitCode> {
    match command {
        Hub::Status => {
            let state = super::with_dongle(ctx, async |dongle| dongle.hub().state().await)?;
            Output::stdout(ctx).emit(&Status(state))?;
        }
        Hub::Recover => {
            super::with_dongle(ctx, async |dongle| dongle.hub().recover().await)?;
            Output::stdout(ctx).emit(&KeyValue("recover", "requested"))?;
        }
    }
    Ok(ExitCode::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Format;
    use crate::output::render;
    use portwright_core::mock::{MockDevice, MockDeviceExt as _};

    fn state(phase: HubPhase, recoveries: u32, last_cause: Option<HubLoss>) -> Status {
        Status(HubState {
            phase,
            recoveries,
            last_cause,
        })
    }

    #[test]
    fn status_text_and_json() {
        let s = state(HubPhase::Attached, 0, None);
        insta::assert_snapshot!(render(Format::Text, &s));
        insta::assert_snapshot!(render(Format::Json, &s));
    }

    #[test]
    fn a_recovered_hub() {
        let s = state(HubPhase::Attached, 2, Some(HubLoss::I2cProbe));
        insta::assert_snapshot!(render(Format::Text, &s));
        insta::assert_snapshot!(render(Format::Json, &s));
    }

    #[test]
    fn a_lost_hub() {
        let s = state(HubPhase::Lost, 3, Some(HubLoss::DeviceDropped));
        insta::assert_snapshot!(render(Format::Text, &s));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn recover_counts_on_the_mock() {
        let mock = MockDevice::start("cli/hub");
        let dongle = mock.open().await.unwrap();
        dongle.hub().recover().await.unwrap();
        let s = Status(dongle.hub().state().await.unwrap());
        insta::assert_snapshot!(render(Format::Text, &s));
        dongle.close().await.unwrap();
    }

    #[test]
    fn names() {
        assert_eq!(fmt_phase(HubPhase::Configuring), "configuring");
        assert_eq!(fmt_cause(None), "none");
    }
}
