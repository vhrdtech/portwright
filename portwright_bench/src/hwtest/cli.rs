//! The command line of `pw-hwtest`. Exit codes are those of `pw`, with 1 for a batch with a board that did not pass.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;

use clap::{CommandFactory as _, Parser, Subcommand};
use clap_complete::CompleteEnv;
use portwright_cli::exit::ExitCode;
use portwright_core::image::FirmwareImage;

use super::Rig;
use super::batch::{BATCH_FILE, BatchAsk, BatchError, run_batch};
use super::catalog::{IfFailed, STEPS, Start};
use super::jig::OPERATIONS;
use super::operator::{Style, View};
use super::report::{Outcome, not_tested, open_limits};
use crate::bringup::cli::{COMPLETE_VAR, Format, completions};
use crate::bringup::report::summary_path;
use crate::bringup::run::Stop;

const BIN: &str = "pw-hwtest";

/// Tests Portwright boards on the production test jig, one after another.
#[derive(Debug, Parser)]
#[command(name = BIN, version = portwright_cli::cli::VERSION, color = clap::ColorChoice::Auto)]
#[command(after_help = "Examples:
  pw-hwtest list
  pw-hwtest run --batch 2027-03 --firmware portwright.elf
  pw-hwtest run --batch 2027-03 --firmware portwright.elf --boards 20 --out results/2027-03")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List the steps, the limits still to be decided and the operations of the jig
    List {
        #[arg(long, default_value = "text")]
        format: Format,
    },
    /// Test boards until Ctrl-C, or go on with a batch
    Run(RunArgs),
    /// Print the completion script of a shell
    Completions {
        #[arg(value_parser = ["bash", "zsh", "fish"])]
        shell: String,
    },
}

#[derive(Debug, clap::Args)]
struct RunArgs {
    /// Name of the batch: letters, digits, `-`, `_` and `.`
    #[arg(long, value_name = "NAME", value_parser = batch_name)]
    batch: String,
    /// Folder of the result files; a batch in it is gone on with [default: the batch's name]
    #[arg(long, value_name = "DIR")]
    out: Option<PathBuf>,
    /// Firmware ELF the boards get
    #[arg(long, value_name = "FILE")]
    firmware: Option<PathBuf>,
    /// USB path of the jig's port, as `3-2`; needed when other Portwrights are on the computer
    #[arg(long, value_name = "PATH")]
    usb_port: Option<String>,
    /// End after so many boards
    #[arg(long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    boards: Option<u32>,
    /// No sound at the end of a board
    #[arg(long)]
    quiet: bool,
    /// Try the program without a jig: simulated boards, all good, one unless --boards says more
    #[cfg(feature = "mock")]
    #[arg(long)]
    simulated: bool,
}

/// A name that is also a folder's.
fn batch_name(name: &str) -> Result<String, String> {
    let is_good = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    if name.starts_with(|c: char| c.is_ascii_alphanumeric()) && name.chars().all(is_good) {
        Ok(name.to_owned())
    } else {
        Err("letters, digits, `-`, `_` and `.` only, a letter or digit first".to_owned())
    }
}

/// A command line that cannot be carried out.
#[derive(Debug, thiserror::Error)]
enum Refusal {
    #[error("no driver for the test jig exists yet (CORE-31){}", SIMULATED)]
    NoJig,
    #[error("name the firmware for the boards with --firmware FILE")]
    NoFirmware,
}

const SIMULATED: &str = if cfg!(feature = "mock") {
    "; --simulated tries the program without one"
} else {
    ""
};

/// Answers a completion request from the shell and exits, or returns at once when this is a normal run.
pub fn complete_if_asked() {
    CompleteEnv::with_factory(Cli::command)
        .var(COMPLETE_VAR)
        .complete();
}

/// What the command line works on, which tests replace.
pub struct Bench {
    /// `None` until there is a driver of the jig (CORE-31).
    pub rig: Option<Arc<dyn Rig>>,
    pub stop: Stop,
    /// The terminal of the person at the jig.
    pub operator: Box<dyn Write + Send>,
    /// How that terminal is written to; the argument is `--quiet`.
    pub style: fn(bool) -> Style,
}

/// Runs one command line, the program name first: data to `out`, the person's view to the bench's own writer.
pub async fn main(args: Vec<OsString>, bench: Bench, out: &mut (dyn Write + Send)) -> ExitCode {
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(e) => {
            // help and version are data, the rest an error; a terminal that is gone is no reason to panic
            _ = e.print();
            return if e.use_stderr() {
                ExitCode::BadArgs
            } else {
                ExitCode::Success
            };
        }
    };
    let went = match cli.command {
        Command::List { format } => list(format, out).map(|()| ExitCode::Success),
        Command::Run(args) => run(args, bench, out).await,
        Command::Completions { shell } => completions(BIN, &shell, out).map(|()| ExitCode::Success),
    };
    match went {
        Ok(code) => code,
        Err(e) => {
            _ = writeln!(io::stderr(), "error: {e:#}");
            exit_code(&e)
        }
    }
}

fn exit_code(e: &anyhow::Error) -> ExitCode {
    if e.is::<Refusal>() {
        return ExitCode::BadArgs;
    }
    match e.downcast_ref::<BatchError>() {
        Some(BatchError::Other { .. }) => ExitCode::BadArgs,
        Some(BatchError::Jig(_) | BatchError::NotOff(_)) => ExitCode::DeviceError,
        _ => ExitCode::from(e),
    }
}

fn list(format: Format, out: &mut dyn Write) -> anyhow::Result<()> {
    if matches!(format, Format::Json) {
        let steps: Vec<_> = STEPS
            .iter()
            .map(|s| {
                serde_json::json!({
                    "id": s.id,
                    "covers": s.covers,
                    "title": s.title,
                    "what": s.what,
                    "starts_unpowered": s.start == Start::Off,
                    "ends_the_test": s.if_failed != IfFailed::GoOn,
                    "waits_for": s.waits_for(),
                })
            })
            .collect();
        let all = serde_json::json!({
            "steps": steps,
            "not_tested": not_tested(),
            "open_limits": open_limits(),
            "jig_operations": OPERATIONS,
        });
        serde_json::to_writer_pretty(&mut *out, &all)?;
        writeln!(out)?;
        return Ok(());
    }
    writeln!(out, "Steps, in their order:")?;
    for s in STEPS.iter().filter(|s| s.waits_for().is_none()) {
        writeln!(out, "  {} [{}] {}", s.id, s.covers, s.title)?;
        writeln!(out, "      {}", s.what)?;
        match s.if_failed {
            IfFailed::GoOn => {}
            IfFailed::End => writeln!(out, "      a failure ends the test")?,
            IfFailed::Unsafe => {
                writeln!(out, "      safety: a failure ends the test, everything off")?;
            }
        }
    }
    writeln!(out, "\nNot tested by this version:")?;
    for n in not_tested() {
        writeln!(out, "  {}: {}; waits for {}", n.id, n.what, n.waits_for)?;
    }
    writeln!(out, "\nMeasured without a decided limit:")?;
    for o in open_limits() {
        writeln!(out, "  {}: {}", o.id, o.what)?;
    }
    writeln!(out, "\nOperations of the test jig:")?;
    for o in OPERATIONS {
        writeln!(out, "  {}: {}", o.name, o.what)?;
    }
    Ok(())
}

#[cfg(feature = "mock")]
fn is_simulated(args: &RunArgs) -> bool {
    args.simulated
}

#[cfg(not(feature = "mock"))]
fn is_simulated(_args: &RunArgs) -> bool {
    false
}

#[cfg(feature = "mock")]
fn simulated() -> anyhow::Result<(Arc<dyn Rig>, FirmwareImage)> {
    use portwright_core::mock::release::mock_firmware_elf;
    let image = FirmwareImage::from_elf(&mock_firmware_elf([1, 0, 0]))?;
    Ok((Arc::new(super::sim::SimRig::new([])), image))
}

#[cfg(not(feature = "mock"))]
fn simulated() -> anyhow::Result<(Arc<dyn Rig>, FirmwareImage)> {
    Err(Refusal::NoJig.into())
}

async fn run(
    args: RunArgs,
    bench: Bench,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<ExitCode> {
    let firmware = args.firmware.as_deref();
    let firmware = firmware.map(FirmwareImage::from_elf_file).transpose()?;
    let mut boards = args.boards;
    let (rig, image) = if is_simulated(&args) {
        // simulated boards take no time: without an end there would be thousands
        boards = boards.or(Some(1));
        let (rig, stand_in) = simulated()?;
        (rig, firmware.unwrap_or(stand_in))
    } else {
        let rig = bench.rig.ok_or(Refusal::NoJig)?;
        (rig, firmware.ok_or(Refusal::NoFirmware)?)
    };
    let ask = BatchAsk {
        dir: args.out.unwrap_or_else(|| PathBuf::from(&args.batch)),
        name: args.batch,
        boards: boards.map(usize::try_from).transpose()?,
        image: Arc::new(image),
        usb_port: args.usb_port,
        pw_version: portwright_cli::cli::VERSION.to_owned(),
    };
    std::fs::create_dir_all(&ask.dir)
        .map_err(|e| anyhow::Error::new(e).context(format!("creating {}", ask.dir.display())))?;
    let view = View::new(bench.operator, (bench.style)(args.quiet));
    let mut stop = bench.stop;
    let batch = run_batch(rig, &ask, &view, &mut stop).await?;
    write!(out, "{}", batch.summary())?;
    let file = ask.dir.join(BATCH_FILE);
    writeln!(
        out,
        "\nResult file: {}\nSummary: {}",
        file.display(),
        summary_path(&file).display()
    )?;
    let bad = [Outcome::Fail, Outcome::JigFault, Outcome::Stopped];
    Ok(if bad.iter().all(|o| batch.count(*o) == 0) {
        ExitCode::Success
    } else {
        ExitCode::Failure
    })
}
