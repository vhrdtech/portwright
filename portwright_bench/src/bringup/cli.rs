//! The command line of `pw-bringup`. Exit codes are those of `pw`, with 1 for a run in which a check failed.

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use clap::{CommandFactory as _, Parser, Subcommand, ValueEnum};
use clap_complete::CompleteEnv;
use clap_complete::env::Shells;
use portwright_cli::exit::ExitCode;
use portwright_core::Selector;
use portwright_core::device::select;
use portwright_core::first_flash::Boards;
use portwright_core::image::FirmwareImage;
use portwright_core::lock::LockOptions;

use super::catalog::{CHECKS, Check, Stage, find};
use super::report::{Report, Verdict, summary_path};
use super::run::{self, Ask, Stop};
use super::site::Site;
use super::{Event, OnEvent, Setup, TEMPERATURE_NOTE};

/// The environment variable that switches a binary into completion mode, as for `pw`.
pub(crate) const COMPLETE_VAR: &str = "COMPLETE";
const BIN: &str = "pw-bringup";

/// Checks a Portwright board that needs no jig and no hands, into one result file.
#[derive(Debug, Parser)]
#[command(name = BIN, version = portwright_cli::cli::VERSION, color = clap::ColorChoice::Auto)]
#[command(after_help = "Examples:
  pw-bringup list --setup chain
  pw-bringup run --setup alone
  pw-bringup run --setup alone --hands-on --image portwright.elf --out b7.json")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List the checks: id, setups, what each switches, how long it takes
    List {
        /// Only those of one setup
        #[arg(long)]
        setup: Option<Setup>,
        #[arg(long, default_value = "text")]
        format: Format,
    },
    /// Run every check of a setup, or go on with an unfinished run
    Run(RunArgs),
    /// Print the completion script of a shell
    Completions {
        #[arg(value_parser = ["bash", "zsh", "fish"])]
        shell: String,
    },
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Format {
    Text,
    Json,
}

#[derive(Debug, clap::Args)]
struct RunArgs {
    /// How the board is set up
    #[arg(long)]
    setup: Setup,
    /// The board on the computer: serial number, USB path or index:N; not needed with one board
    #[arg(long, add = clap_complete::engine::ArgValueCandidates::new(portwright_cli::completion::devices))]
    device: Option<Selector>,
    /// Result file; an unfinished one is gone on with [default: portwright-SERIAL-SETUP.json]
    #[arg(long, value_name = "FILE")]
    out: Option<PathBuf>,
    /// Also the checks after which a failed board has to be replugged by hand
    #[arg(long)]
    hands_on: bool,
    /// Firmware ELF for the update check
    #[arg(long, value_name = "FILE")]
    image: Option<PathBuf>,
    /// How long to wait for another program to let go of the board
    #[arg(long, value_name = "TIME", default_value = "0s", value_parser = humantime::parse_duration)]
    lock_wait: Duration,
}

/// Answers a completion request from the shell and exits, or returns at once when this is a normal run.
pub fn complete_if_asked() {
    CompleteEnv::with_factory(Cli::command)
        .var(COMPLETE_VAR)
        .complete();
}

/// What the command line works on, which tests replace.
pub struct Bench {
    pub site: Arc<dyn Site>,
    pub boards: Boards,
    pub stop: Stop,
    /// Folder of the lock files, [portwright_core::lock::default_dir] when unset.
    pub lock_dir: Option<PathBuf>,
    /// Progress, one line per check.
    pub progress: Box<dyn Write + Send + Sync>,
}

/// Runs one command line, the program name first: data to `out`, progress to the bench's own writer.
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
        Command::List { setup, format } => list(setup, format, out).map(|()| ExitCode::Success),
        Command::Run(args) => run_checks(args, bench, out).await,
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
    use super::run::RunError;
    match e.downcast_ref::<RunError>() {
        Some(RunError::Finished(_) | RunError::OtherRun { .. }) => ExitCode::BadArgs,
        Some(RunError::Lost { .. }) => ExitCode::DeviceError,
        _ => ExitCode::from(e),
    }
}

/// The completion script of `bin` for `shell`.
pub(crate) fn completions(bin: &str, shell: &str, out: &mut dyn Write) -> anyhow::Result<()> {
    let shells = Shells::builtins();
    let completer = shells
        .completer(shell)
        .with_context(|| format!("no completions for shell {shell:?}"))?;
    completer.write_registration(COMPLETE_VAR, bin, bin, bin, out)?;
    Ok(())
}

/// `alone, chain`
fn setups(setups: &[Setup]) -> String {
    let names: Vec<&str> = setups.iter().map(|s| s.name()).collect();
    names.join(", ")
}

fn list(setup: Option<Setup>, format: Format, out: &mut dyn Write) -> anyhow::Result<()> {
    let shown = || {
        CHECKS
            .iter()
            .filter(move |c| setup.is_none_or(|s| c.is_in(s)))
    };
    if matches!(format, Format::Json) {
        let checks: Vec<_> = shown().map(json).collect();
        serde_json::to_writer_pretty(&mut *out, &checks)?;
        writeln!(out)?;
        return Ok(());
    }
    for stage in Stage::ALL {
        writeln!(out, "{}:", stage.name())?;
        for c in shown().filter(|c| c.stage == stage && c.cannot().is_none()) {
            writeln!(
                out,
                "  {} [{}] {} s; {}",
                c.id,
                c.covers,
                c.takes.as_secs(),
                setups(c.setups)
            )?;
            writeln!(out, "      {}", c.what)?;
            if !c.switches.is_empty() {
                writeln!(out, "      switches: {}", c.switches)?;
            }
            if let Some(ask) = c.heat_request() {
                writeln!(out, "      {ask}")?;
            }
            if !c.hand_in.is_empty() {
                writeln!(
                    out,
                    "      only with --hands-on in {}: a failure needs a hand at the board",
                    setups(c.hand_in)
                )?;
            }
        }
    }
    writeln!(out, "{TEMPERATURE_NOTE}\nnot possible with this runner:")?;
    for c in shown() {
        if let Some(why) = c.cannot() {
            writeln!(out, "  {} {}: {}", c.id, why, c.what)?;
        }
    }
    if let Some(s) = setup {
        writeln!(
            out,
            "\n`run --setup {s}` takes about {} s, with --hands-on {} s",
            run::takes(s, false).as_secs(),
            run::takes(s, true).as_secs()
        )?;
    }
    Ok(())
}

fn json(c: &Check) -> serde_json::Value {
    let names = |s: &[Setup]| s.iter().map(|s| s.name()).collect::<Vec<_>>();
    serde_json::json!({
        "id": c.id,
        "covers": c.covers,
        "what": c.what,
        "stage": c.stage.name(),
        "setups": names(c.setups),
        "switches": c.switches,
        "check_for_heat": c.heat,
        "seconds": c.takes.as_secs(),
        "needs_a_hand_in": names(c.hand_in),
        "not_possible": c.cannot(),
    })
}

/// Progress lines: the check when it starts, how it came out when it ends.
fn progress(mut to: Box<dyn Write + Send + Sync>) -> OnEvent {
    Box::new(move |event| {
        // a lost SSH session takes the terminal with it: the run goes on to put the board back
        _ = match event {
            Event::Start(c) => write!(to, "{} ... ", c.id).and_then(|()| to.flush()),
            Event::Value(_) => Ok(()),
            Event::End(r) => {
                let went = match &r.reason {
                    Some(why) => writeln!(to, "{}: {why}", r.verdict.name()),
                    None => writeln!(to, "{}", r.verdict.name()),
                };
                match find(&r.id).and_then(Check::heat_request) {
                    Some(ask) if r.verdict != Verdict::NotRun => {
                        went.and_then(|()| writeln!(to, "  {ask}"))
                    }
                    _ => went,
                }
            }
        };
    })
}

async fn run_checks(
    args: RunArgs,
    bench: Bench,
    out: &mut (dyn Write + Send),
) -> anyhow::Result<ExitCode> {
    let image = args
        .image
        .as_deref()
        .map(FirmwareImage::from_elf_file)
        .transpose()?
        .map(Arc::new);
    let listed = bench.site.dongles().await?;
    let entry = select(&listed, args.device.as_ref())?.clone();
    let file = args
        .out
        .unwrap_or_else(|| format!("portwright-{}-{}.json", entry.serial, args.setup).into());
    let mut lock = LockOptions::new(args.lock_wait, BIN);
    lock.dir = bench.lock_dir;
    let ask = Ask {
        setup: args.setup,
        hands_on: args.hands_on,
        image,
        file,
        lock,
        pw_version: portwright_cli::cli::VERSION.to_owned(),
    };
    let on_event = progress(bench.progress);
    let went = run::run(bench.site, bench.boards, entry, &ask, on_event, bench.stop).await;
    if let Err(run::RunError::Lost { .. }) = &went {
        _ = writeln!(io::stderr(), "results so far: {}", ask.file.display());
    }
    let report = went?;
    write!(out, "{}", report.summary())?;
    writeln!(
        out,
        "Result file: {}\nSummary: {}",
        ask.file.display(),
        summary_path(&ask.file).display()
    )?;
    Ok(code(&report))
}

fn code(report: &Report) -> ExitCode {
    if report.is_good() {
        ExitCode::Success
    } else {
        debug_assert!(
            !report.finished
                || report.count(Verdict::Fail) + report.count(Verdict::Error) > 0
                || report.power_stopped.is_some()
                || !report.not_restored.is_empty()
        );
        ExitCode::Failure
    }
}

/// Ready on Ctrl-C, a termination, or the end of the SSH session.
#[cfg(unix)]
pub fn signals() -> io::Result<Stop> {
    use tokio::signal::unix::{SignalKind, signal};
    let mut hang_up = signal(SignalKind::hangup())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    Ok(Box::pin(async move {
        tokio::select! {
            _ = hang_up.recv() => {}
            _ = terminate.recv() => {}
            _ = interrupt.recv() => {}
        }
    }))
}

/// Ready on Ctrl-C.
#[cfg(not(unix))]
pub fn signals() -> io::Result<Stop> {
    Ok(Box::pin(async {
        _ = tokio::signal::ctrl_c().await;
    }))
}
