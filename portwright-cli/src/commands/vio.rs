//! `portwright vio` - VIO, the signal level of the plug SBU lines and the header lines H1..H3 (CLI-77, FW-81): show
//! it with the range the board takes, set it. The board takes 1.2 to 3.3 V; H0 stays at 3.3 V.

use std::io::{self, Write};

use clap::Subcommand;
use portwright_core::levels::VioStatus;

use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;

#[derive(Debug, Subcommand)]
pub enum Vio {
    /// The level of the SBU lines and H1..H3, and the range this board takes
    ///
    /// Examples: `pw vio status`, `pw vio status --format json`.
    Status,

    /// Set the level of the SBU lines and H1..H3, e.g. to a 1.8 V target's
    ///
    /// It is off, 0 V, after the dongle starts, unless `pw settings set vio_at_boot` stored a level; `0` switches it
    /// off again. It applies to whatever drives the lines (UART, I2C, GPIO, SWD): set it before you start one. The
    /// command returns once the level is there. A level outside the board's range exits 4. A short on the lines
    /// switches it off and exits with the error.
    ///
    /// Examples: `pw vio set 1.8`, `pw vio set 1800mV`, `pw vio set 3.3V --format json`.
    Set {
        /// The level: `1.8`, `1.8V` or `1800mV`
        #[arg(value_name = "VOLT", value_parser = super::settings::parse_small_volt)]
        level: f64,
    },
}

pub fn run(ctx: &Context, command: Vio) -> anyhow::Result<ExitCode> {
    let status = match command {
        Vio::Status => super::with_dongle(ctx, async |dongle| dongle.vio().status().await)?,
        Vio::Set { level } => super::with_dongle(ctx, async |dongle| {
            dongle.vio().set_volts(level).await?;
            dongle.vio().status().await
        })?,
    };
    Output::stdout(ctx).emit(&Status(status))?;
    Ok(ExitCode::Success)
}

/// `vio status` and `vio set`.
struct Status(VioStatus);

impl Render for Status {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let s = &self.0;
        writeln!(
            out,
            "{}: {}",
            th.key("level"),
            th.value(format!("{:.2} V", s.level.to_f64()))
        )?;
        writeln!(
            out,
            "{}: {}",
            th.key("range"),
            th.value(format!(
                "{:.1}..={:.1} V",
                s.range.min.to_f64(),
                s.range.max.to_f64()
            ))
        )
    }

    fn json(&self) -> serde_json::Value {
        let s = &self.0;
        serde_json::json!({
            "level_v": s.level.to_f64(),
            "min_v": s.range.min.to_f64(),
            "max_v": s.range.max.to_f64(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_core::mock::{MockDevice, MockState, Supply};

    /// VIO is set in its range; `sbu.level` follows it; outside the range is an invalid argument.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn set_in_range() {
        let mock = MockDevice::start("cli/vio");
        let dongle = mock.open().await.unwrap();
        dongle.vio().set_volts(1.8).await.unwrap();
        let set = Status(dongle.vio().status().await.unwrap());
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Text, &set));
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Json, &set));
        assert!((dongle.sbu().level().await.unwrap().to_f64() - 1.8).abs() < 1e-9);
        let err = dongle.vio().set_volts(5.0).await.unwrap_err();
        assert!(err.to_string().contains("VIO must be 1.2-3.3 V"), "{err}");
        dongle.close().await.unwrap();
    }

    /// A firmware that does not drive the DAC has a fixed 3.3 V: it takes 3.3 V and refuses anything else.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn fixed_without_the_dac() {
        let state = MockState {
            vio_supply: Supply::Fixed,
            vio_mv: 3300,
            ..MockState::default()
        };
        let mock = MockDevice::start_with("cli/vio-fixed", state);
        let dongle = mock.open().await.unwrap();
        dongle.vio().set_volts(3.3).await.unwrap();
        let err = dongle.vio().set_volts(1.8).await.unwrap_err();
        assert!(
            err.to_string().contains("Refused: VIO is fixed at 3.3 V"),
            "{err}"
        );
        let status = dongle.vio().status().await.unwrap();
        assert!((status.level.to_f64() - 3.3).abs() < 1e-9);
        assert!((status.range.min.to_f64() - 3.3).abs() < 1e-9);
        dongle.close().await.unwrap();
    }
}
