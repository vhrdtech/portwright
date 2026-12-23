//! `portwright sbu` - who owns the plug SBU lines (CLI-20, API-14): SWD, the plug UART, its monitor, GPIO, I2C or
//! the Plus hub port; the V_SBU level and the pull-ups; the cable orientation; and the release of all of them to
//! Hi-Z. `sbu pullups` is CLI-72, `sbu usb` CLI-45.

use std::io::{self, Write};

use clap::Subcommand;
use portwright_core::api::SbuFunction;
use portwright_core::levels::SbuStatus;
use portwright_core::{Dongle, names};

use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;

#[derive(Debug, Subcommand)]
pub enum Sbu {
    /// Who owns the SBU lines, the V_SBU level and the pull-ups
    ///
    /// Examples: `pw sbu status`, `pw sbu status --format json`.
    Status,

    /// Show or set the cable orientation of everything on SBU (SWD, the plug UART), as `pw swd orientation`
    ///
    /// With `auto` the firmware detects it when a function starts; `normal` puts SWCLK / UART TX on SBU1.
    ///
    /// Examples: `pw sbu orientation`, `pw sbu orientation swapped`.
    Orientation {
        /// New orientation; omit to show the current one
        #[arg(value_enum)]
        orientation: Option<super::swd::Orientation>,
    },

    /// Show or switch the SBU pull-ups to the SBU level, for an I2C bus without pull-ups of its own
    ///
    /// Examples: `pw sbu pullups on`, `pw sbu pullups status --format json`.
    #[command(subcommand)]
    Pullups(Pullups),

    /// Show or switch the USB link of the SBU lines to port 4 of Portwright's hub
    ///
    /// For a board with a second USB device on its SBU pins, such as a debug probe.
    ///
    /// Examples: `pw sbu usb on`, `pw sbu usb status --format json`.
    #[command(subcommand)]
    Usb(Usb),

    /// Release everything on SBU to Hi-Z: ends an SWD session, the plug UART and its monitor
    ///
    /// For a test harness to call right before cutting the DUT's power, so nothing on the plug SBU lines can
    /// back-power it. Exit code 1 when SBU is still owned afterwards.
    Release,
}

/// `pw sbu pullups` (CLI-72).
#[derive(Debug, Subcommand)]
pub enum Pullups {
    /// Whether the pull-ups are on
    Status,
    /// Switch the pull-ups on; an SWD session refuses it (exit 4)
    ///
    /// For an I2C target without pull-ups of its own. `pw sbu release` switches them off again.
    On,
    /// Switch the pull-ups off
    Off,
}

/// `pw sbu usb` (CLI-45).
#[derive(Debug, Clone, Copy, Subcommand)]
pub enum Usb {
    /// Whether the SBU lines carry USB
    Status,
    /// Connect the SBU lines to hub port 4; refused while another function has them (exit 4)
    ///
    /// It needs no VIO. The console, I2C, SWD and `pw gpio` cannot use the lines until `pw sbu usb off`.
    On,
    /// Disconnect the SBU lines from the hub; another function on them keeps running
    Off,
}

pub fn run(ctx: &Context, command: Sbu) -> anyhow::Result<ExitCode> {
    match command {
        Sbu::Orientation { orientation } => super::swd::orientation_cmd(ctx, orientation),
        Sbu::Status => {
            let status = super::with_dongle(ctx, async |dongle| dongle.sbu().status().await)?;
            Output::stdout(ctx).emit(&Status(status))?;
            Ok(ExitCode::Success)
        }
        Sbu::Pullups(Pullups::Status) => {
            let on = super::with_dongle(ctx, async |dongle| dongle.sbu().pullups().await)?;
            Output::stdout(ctx).emit(&PullupsState(on))?;
            Ok(ExitCode::Success)
        }
        Sbu::Pullups(Pullups::On) => pullups_set(ctx, true),
        Sbu::Pullups(Pullups::Off) => pullups_set(ctx, false),
        Sbu::Usb(command) => {
            let status = super::with_dongle(ctx, async |dongle| usb(dongle, command).await)?;
            Output::stdout(ctx).emit(&Status(status))?;
            let on = status.function == SbuFunction::Usb;
            Ok(match command {
                Usb::On if !on => ExitCode::Failure,
                Usb::Off if on => ExitCode::Failure,
                Usb::Status | Usb::On | Usb::Off => ExitCode::Success,
            })
        }
        Sbu::Release => {
            let status = super::with_dongle(ctx, async |dongle| {
                dongle.sbu().release().await?;
                dongle.sbu().status().await
            })?;
            Output::stdout(ctx).emit(&Status(status))?;
            Ok(if status.function == SbuFunction::Off {
                ExitCode::Success
            } else {
                ExitCode::Failure
            })
        }
    }
}

/// Does what `command` asks and reads the SBU lines back.
async fn usb(dongle: &Dongle, command: Usb) -> portwright_core::Result<SbuStatus> {
    match command {
        Usb::Status => {}
        Usb::On => dongle.sbu().route_usb(true).await?,
        Usb::Off => dongle.sbu().route_usb(false).await?,
    }
    dongle.sbu().status().await
}

/// Switches the pull-ups and reads them back: exit 1 when they did not change.
fn pullups_set(ctx: &Context, on: bool) -> anyhow::Result<ExitCode> {
    let got = super::with_dongle(ctx, async |dongle| {
        dongle.sbu().set_pullups(on).await?;
        dongle.sbu().pullups().await
    })?;
    Output::stdout(ctx).emit(&PullupsState(got))?;
    Ok(if got == on {
        ExitCode::Success
    } else {
        ExitCode::Failure
    })
}

/// `sbu pullups`: on or off.
struct PullupsState(bool);

impl Render for PullupsState {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(
            out,
            "{}: {}",
            th.key("pullups"),
            th.value(if self.0 { "on" } else { "off" })
        )
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "pullups": self.0 })
    }
}

/// `sbu status` and `sbu release`.
struct Status(SbuStatus);

impl Render for Status {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let s = &self.0;
        let function = match names::uart_owner(s.function) {
            Some(owner) => format!("{} ({owner})", names::sbu_function(s.function)),
            None => names::sbu_function(s.function).to_owned(),
        };
        writeln!(out, "{}: {}", th.key("function"), th.value(function))?;
        writeln!(
            out,
            "{}: {}",
            th.key("level"),
            th.value(format!("{:.1} V", s.level.to_f64()))
        )?;
        writeln!(
            out,
            "{}: {}",
            th.key("pullups"),
            th.value(if s.pullups { "on" } else { "off" })
        )
    }

    fn json(&self) -> serde_json::Value {
        let s = &self.0;
        serde_json::json!({
            "function": names::sbu_function(s.function),
            "uart_owner": names::uart_owner(s.function),
            "level_v": s.level.to_f64(),
            "pullups": s.pullups,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_core::mock::{MockDevice, MockDeviceExt as _};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn status_and_release() {
        let mock = MockDevice::start("cli/sbu");
        mock.with(|s| {
            s.sbu_function = SbuFunction::I2c;
            s.vio_mv = 3300;
            s.set_sbu_pull_ups(true).unwrap();
        })
        .await;
        let dongle = mock.open().await.unwrap();
        let held = Status(dongle.sbu().status().await.unwrap());
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Text, &held));
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Json, &held));
        dongle.sbu().release().await.unwrap();
        let released = Status(dongle.sbu().status().await.unwrap());
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Text, &released));
        dongle.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn usb_takes_free_lines_and_leaves_others_alone() {
        let mock = MockDevice::start("cli/sbu-usb");
        let dongle = mock.open().await.unwrap();
        let on = usb(&dongle, Usb::On).await.unwrap();
        assert_eq!(on.function, SbuFunction::Usb, "without VIO");
        let text = crate::output::render(crate::cli::Format::Text, &Status(on));
        assert!(text.starts_with("function: usb\n"), "{text}");
        let off = usb(&dongle, Usb::Off).await.unwrap();
        assert_eq!(off.function, SbuFunction::Off);

        mock.with(|s| s.sbu_function = SbuFunction::Swd).await;
        let refused = usb(&dongle, Usb::On).await.unwrap_err();
        assert!(refused.to_string().contains("In use"), "{refused}");
        let kept = usb(&dongle, Usb::Off).await.unwrap();
        assert_eq!(kept.function, SbuFunction::Swd, "off is only for USB");
        dongle.close().await.unwrap();
    }

    /// An SWD session keeps the pull-ups off: switching them answers `InUse`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn pullups_refused_during_swd() {
        let mock = MockDevice::start("cli/sbu-pullups");
        mock.with(|s| s.sbu_function = SbuFunction::Swd).await;
        let dongle = mock.open().await.unwrap();
        dongle.vio().set_volts(3.3).await.unwrap();
        let refused = dongle.sbu().set_pullups(true).await.unwrap_err();
        assert!(refused.to_string().contains("In use"), "{refused}");
        assert!(!dongle.sbu().pullups().await.unwrap());
        dongle.close().await.unwrap();
    }
}
