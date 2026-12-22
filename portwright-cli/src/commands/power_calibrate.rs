//! `portwright power calibrate` - the meter's constants from readings against a reference meter (CLI-86, FW-9).
//! What they are fitted by is `portwright_core::meter_calibration`.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use clap::{Args, Subcommand};
use portwright_core::DeviceErrorKind;
use portwright_core::meter_calibration::{
    self, Calibration, CalibrationError, Constants, Fit, Point, Values,
};

use super::settings::{parse_small_ampere, parse_small_volt};
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;

#[derive(Debug, Subcommand)]
pub enum Calibrate {
    /// Measure one point now and add it to FILE, with what the reference meter reads
    ///
    /// Takes about a second; keep the load steady. Needed: no load at 5 V, and a load of at least 0.5 A
    /// there. Better, with a computer or supply that gives 20 V: both at 20 V as well. Only points at both voltages
    /// calibrate VBUS above 5 V. To drop a point, delete its line in FILE.
    #[command(
        after_help = "Examples:\n  pw power calibrate point b1.jsonl --vbus-in 5.021 --plug 5.020 --current 0\n  pw power calibrate point b1.jsonl --vbus-in 4.973 --plug 4.891 --current 2.004A"
    )]
    Point(PointArgs),
    /// The constants FILE gives and the error left at each point; needs no dongle
    Show {
        /// The board's points, written by `point`
        #[arg(value_name = "FILE")]
        file: PathBuf,
    },
    /// Store the constants of FILE in the board they are from
    ///
    /// They stay over a firmware update and a settings reset. The meter and the guards use them at once.
    #[command(
        after_help = "Examples:\n  pw power calibrate write b1.jsonl\n  pw power calibrate write b1.jsonl --replace"
    )]
    Write {
        /// The board's points, written by `point`
        #[arg(value_name = "FILE")]
        file: PathBuf,
        /// Write over the calibration the board already has, also one it can't read
        #[arg(long)]
        replace: bool,
    },
}

#[derive(Debug, Args)]
pub struct PointArgs {
    /// The board's points; created when missing
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// VBUS at the receptacle by the reference meter: `5.021`, `5.021V` or `5021mV`
    #[arg(long, value_name = "VOLT", value_parser = parse_small_volt)]
    vbus_in: f64,
    /// VBUS at the plug by the reference meter
    #[arg(long, value_name = "VOLT", value_parser = parse_small_volt)]
    plug: f64,
    /// Current to the load by the reference meter: `2.004`, `2.004A` or `2004mA`; 0 without a load
    #[arg(long, value_name = "AMPERE", value_parser = parse_small_ampere)]
    current: f64,
}

pub fn run(ctx: &Context, command: Calibrate) -> anyhow::Result<ExitCode> {
    match command {
        Calibrate::Point(args) => point(ctx, args),
        Calibrate::Show { file } => {
            let fitted = Fitted::load(&file)?;
            Output::stdout(ctx).emit(&fitted)?;
            Ok(ExitCode::Success)
        }
        Calibrate::Write { file, replace } => write(ctx, &file, replace),
    }
}

fn point(ctx: &Context, args: PointArgs) -> anyhow::Result<ExitCode> {
    let mut points = if args.file.exists() {
        meter_calibration::load(&args.file)?
    } else {
        Vec::new()
    };
    let (board, nominal) = super::with_dongle(ctx, async |dongle| {
        let board = dongle.device().uid().await?;
        let nominal = meter_calibration::measure(&dongle.meter()).await?;
        Ok((board, nominal))
    })?;
    if let Some(other) = points.iter().find(|p| p.board != board) {
        let other = other.board.clone();
        return Err(CalibrationError::TwoBoards(other, board).into());
    }
    let point = Point {
        board,
        reference: Values {
            vbus_in_v: args.vbus_in,
            plug_v: args.plug,
            current_a: args.current,
        },
        nominal,
    };
    meter_calibration::append(&args.file, &point)?;
    points.push(point.clone());
    Output::stdout(ctx).emit(&Added {
        number: points.len(),
        point,
    })?;
    match meter_calibration::fit(&points) {
        Ok(_) => ctx.next_step(format_args!(
            "pw power calibrate show {}",
            args.file.display()
        )),
        Err(e) => ctx.note(format_args!("no calibration yet: {e}")),
    }
    Ok(ExitCode::Success)
}

fn write(ctx: &Context, file: &Path, replace: bool) -> anyhow::Result<ExitCode> {
    let fitted = Fitted::load(file)?;
    let calibration = Calibration::to_api(Some(fitted.0.calibration));
    let stored = super::with_dongle(ctx, async |dongle| {
        let uid = dongle.device().uid().await?;
        if uid != fitted.0.board {
            return Ok(Err(uid));
        }
        let meter = dongle.meter();
        meter
            .store_calibration(calibration.clone(), replace)
            .await?;
        Ok(Ok(meter.calibration().await? == calibration))
    });
    let refused = |e: &anyhow::Error| {
        e.downcast_ref::<portwright_core::Error>()
            .and_then(portwright_core::Error::device_kind)
            == Some(DeviceErrorKind::Refused)
    };
    match stored {
        Ok(Ok(true)) => {}
        Ok(Ok(false)) => anyhow::bail!("the board reads back other constants than it was given"),
        Ok(Err(uid)) => anyhow::bail!(
            "{} is of board {}, but this one is {uid}",
            file.display(),
            fitted.0.board
        ),
        Err(e) => {
            if refused(&e) && !replace {
                ctx.explain("`--replace` writes over what it has");
            }
            return Err(e);
        }
    }
    Output::stdout(ctx).emit(&fitted)?;
    ctx.note("stored in the board and in use");
    Ok(ExitCode::Success)
}

/// A point just added to its file.
struct Added {
    number: usize,
    point: Point,
}

impl Render for Added {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(
            out,
            "{} of board {}",
            th.heading(format!("point {}", self.number)),
            self.point.board
        )?;
        for (name, v) in [
            ("reference", &self.point.reference),
            ("dongle", &self.point.nominal),
        ] {
            writeln!(
                out,
                "{} receptacle {:.3} V, plug {:.3} V, {:.3} A",
                th.key(format!("{name:<10}")),
                v.vbus_in_v,
                v.plug_v,
                v.current_a
            )?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "point": self.number,
            "board": self.point.board,
            "reference": self.point.reference,
            "nominal": self.point.nominal,
        })
    }
}

/// The constants of a file of points.
struct Fitted(Fit);

impl Fitted {
    fn load(file: &Path) -> Result<Self, CalibrationError> {
        let points = meter_calibration::load(file)?;
        Ok(Self(meter_calibration::fit(&points)?))
    }
}

impl Render for Fitted {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let Constants {
            vbus_in_offset_mv,
            vbus_in_gain_ppm,
            vbus_plug_offset_mv,
            vbus_plug_gain_ppm,
            current_offset_ma,
            current_offset_20v_ma,
            current_gain_ppm,
        } = *self.0.calibration.constants();
        let percent = |ppm: i32| format!("{:+.2} %", f64::from(ppm) / 1e4);
        writeln!(out, "{} {}", th.heading("board"), self.0.board)?;
        for (name, offset, gain) in [
            (
                "receptacle",
                format!("{vbus_in_offset_mv:+} mV"),
                vbus_in_gain_ppm,
            ),
            (
                "plug",
                format!("{vbus_plug_offset_mv:+} mV"),
                vbus_plug_gain_ppm,
            ),
            (
                "current",
                format!("{current_offset_ma:+} mA at 5 V, {current_offset_20v_ma:+} mA at 20 V"),
                current_gain_ppm,
            ),
        ] {
            writeln!(
                out,
                "{} offset {offset}, gain {}",
                th.key(format!("{name:<11}")),
                percent(gain)
            )?;
        }
        for warning in self.0.warnings() {
            writeln!(out, "{}", th.warn(warning))?;
        }
        writeln!(out, "{}", th.heading("error left at each point"))?;
        for (n, e) in self.0.errors.iter().enumerate() {
            writeln!(
                out,
                "{:>3}  receptacle {:+.1} mV, plug {:+.1} mV, current {:+.1} mA",
                n + 1,
                e.vbus_in_v * 1e3,
                e.plug_v * 1e3,
                e.current_a * 1e3
            )?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        let c = self.0.calibration.constants();
        serde_json::json!({
            "board": self.0.board,
            "constants": {
                "vbus_in_offset_mv": c.vbus_in_offset_mv,
                "vbus_in_gain_ppm": c.vbus_in_gain_ppm,
                "vbus_plug_offset_mv": c.vbus_plug_offset_mv,
                "vbus_plug_gain_ppm": c.vbus_plug_gain_ppm,
                "current_offset_ma": c.current_offset_ma,
                "current_offset_20v_ma": c.current_offset_20v_ma,
                "current_gain_ppm": c.current_gain_ppm,
            },
            "offset_20v_measured": self.0.offset_20v_measured,
            "vbus_offset_measured": self.0.vbus_offset_measured,
            "alone": self.0.alone,
            "current_left_out": self.0.current_left_out,
            "warnings": self.0.warnings(),
            "errors": self.0.errors,
        })
    }
}
