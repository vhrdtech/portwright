//! `portwright sbu` - who owns the plug SBU lines (CLI-20, API-14): SWD, the plug UART, its monitor, GPIO, I2C or
//! the Plus hub port; the V_SBU level and the pull-ups; the cable orientation; and the release of all of them to
//! Hi-Z. `sbu pullups` is CLI-72.

use std::io::{self, Write};

use clap::Subcommand;
use portwright_core::api::{SbuFunction, UartOwner};
use portwright_core::levels::SbuStatus;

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

/// The SBU owner as `pw` names it.
pub(crate) fn fmt_function(f: SbuFunction) -> &'static str {
    match f {
        SbuFunction::Off => "off",
        SbuFunction::Swd => "swd",
        SbuFunction::Uart { .. } => "uart",
        SbuFunction::I2c => "i2c",
        SbuFunction::Gpio => "gpio",
        SbuFunction::Usb => "usb",
        // a function of a newer firmware
        SbuFunction::Unknown(_) => "unknown",
    }
}

/// Who holds the plug UART: `pw` over WireWeaver or the CDC-ACM tty.
fn fmt_owner(f: SbuFunction) -> Option<&'static str> {
    match f {
        SbuFunction::Uart {
            owner: UartOwner::WireWeaver,
        } => Some("wireweaver"),
        SbuFunction::Uart {
            owner: UartOwner::Acm,
        } => Some("acm"),
        SbuFunction::Uart { .. } => Some("unknown"),
        _ => None,
    }
}

/// `sbu status` and `sbu release`.
struct Status(SbuStatus);

impl Render for Status {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let s = &self.0;
        let function = match fmt_owner(s.function) {
            Some(owner) => format!("{} ({owner})", fmt_function(s.function)),
            None => fmt_function(s.function).to_owned(),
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
            "function": fmt_function(s.function),
            "uart_owner": fmt_owner(s.function),
            "level_v": s.level.to_f64(),
            "pullups": s.pullups,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_core::mock::MockDevice;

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
