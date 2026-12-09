//! `portwright each PATTERN -- COMMAND`: one command on every dongle whose label matches (CLI-36).
//!
//! The command runs through the CLI's own entry, [crate::run], once per dongle on a host of its own: its stdout and
//! stderr in buffers, that one dongle as the only device, no config files. The runs go in parallel on threads; the
//! results come back in the order of `device list`.

use std::io::{self, Write};

use clap::Args;

use crate::cli::Format;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::host::{Host, Sink};
use crate::output::{Output, Render};
use crate::theme::Theme;
use portwright_core::DeviceEntry;

#[derive(Debug, Args)]
pub struct Each {
    /// Label pattern: `*` is any text, `?` one character, case does not matter (`bench-*`)
    pub pattern: String,

    /// Show each dongle's whole output under its name instead of one result line
    #[arg(long)]
    pub full: bool,

    /// The `pw` command to run on each dongle, after `--`: `pw each 'bench-*' -- led blink`
    #[arg(last = true, required = true, num_args = 1.., value_name = "COMMAND")]
    pub command: Vec<String>,
}

pub fn run(ctx: &Context, args: Each) -> anyhow::Result<ExitCode> {
    let mut command = args.command.as_slice();
    if matches!(
        command.first().map(String::as_str),
        Some("pw" | "portwright")
    ) {
        command = &command[1..];
    }
    if command.first().map(String::as_str) == Some("each") {
        anyhow::bail!("`each` does not run inside `each`");
    }
    if command.is_empty() {
        anyhow::bail!("no command to run after `--`");
    }
    let entries = super::runtime()?.block_on(super::list(ctx))?;
    let matched = portwright_core::device::match_labels(&entries, &args.pattern);
    if matched.is_empty() {
        let labels: Vec<&str> = entries
            .iter()
            .map(|e| e.label.as_str())
            .filter(|l| !l.is_empty())
            .collect();
        let seen = if labels.is_empty() {
            "no connected Portwright has a label".to_owned()
        } else {
            format!("labels: {}", labels.join(", "))
        };
        return Err(portwright_core::Error::NoDevice(format!(
            "{:?} matches no label ({seen})",
            args.pattern
        ))
        .into());
    }
    let outcomes: Vec<Outcome> = std::thread::scope(|scope| {
        let handles: Vec<_> = matched
            .iter()
            .map(|entry| scope.spawn(move || run_on(entry, command)))
            .collect();
        handles
            .into_iter()
            .zip(&matched)
            .map(|(h, entry)| {
                h.join().unwrap_or_else(|_| Outcome {
                    entry: (*entry).clone(),
                    code: ExitCode::Failure,
                    stdout: String::new(),
                    stderr: "the run stopped unexpectedly\n".to_owned(),
                })
            })
            .collect()
    });
    let failed = outcomes
        .iter()
        .filter(|o| o.code != ExitCode::Success)
        .count();
    Output::stdout(ctx).emit(&Results {
        outcomes: &outcomes,
        full: args.full,
    })?;
    if failed > 0 {
        if !ctx.quiet && ctx.format == Format::Text {
            writeln!(
                ctx.host.stderr.writer(),
                "portwright: {failed} of {} failed",
                outcomes.len()
            )?;
        }
        return Ok(ExitCode::Failure);
    }
    Ok(ExitCode::Success)
}

/// One run of `command` on `entry`.
struct Outcome {
    entry: DeviceEntry,
    code: ExitCode,
    stdout: String,
    stderr: String,
}

impl Outcome {
    /// What the dongle is called in the output: its label, or its serial without one.
    fn name(&self) -> &str {
        if self.entry.label.is_empty() {
            &self.entry.serial
        } else {
            &self.entry.label
        }
    }
}

fn run_on(entry: &DeviceEntry, command: &[String]) -> Outcome {
    let host = Host {
        stdout: Sink::buffer(),
        stderr: Sink::buffer(),
        devices: Some(vec![entry.clone()]),
        // the flags below say everything the run needs; the config files and variables are for the typed command
        reads_config: false,
    };
    let mut args = vec![
        "pw".to_owned(),
        "--device".to_owned(),
        format!("index:{}", entry.index),
    ];
    args.extend(command.iter().cloned());
    let code = crate::run(args, &host);
    Outcome {
        entry: entry.clone(),
        code,
        stdout: String::from_utf8_lossy(&host.stdout.take()).into_owned(),
        stderr: String::from_utf8_lossy(&host.stderr.take()).into_owned(),
    }
}

/// The results of `each`: a line per dongle in text (or its whole output with `--full`), an array in json, a record
/// per dongle in jsonl.
struct Results<'a> {
    outcomes: &'a [Outcome],
    full: bool,
}

fn record(o: &Outcome) -> serde_json::Value {
    serde_json::json!({
        "label": o.entry.label,
        "serial": o.entry.serial,
        "path": o.entry.path,
        "ok": o.code == ExitCode::Success,
        "exit": o.code.code(),
        "exit_name": o.code.name(),
        "stdout": o.stdout,
        "stderr": o.stderr,
    })
}

/// The first non-empty line of `text` and how many lines follow it.
fn first_line(text: &str) -> (&str, usize) {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let first = lines.next().unwrap_or("").trim();
    (first, lines.count())
}

impl Render for Results<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let width = self
            .outcomes
            .iter()
            .map(|o| o.name().len())
            .max()
            .unwrap_or(0);
        for o in self.outcomes {
            let ok = o.code == ExitCode::Success;
            let plain = if ok {
                "ok".to_owned()
            } else {
                format!("exit {}", o.code.code())
            };
            let status = if ok {
                th.ok(&plain).to_string()
            } else {
                th.bad(&plain).to_string()
            };
            if self.full {
                writeln!(out, "{} {status}", th.heading(format!("== {}", o.name())))?;
                out.write_all(o.stdout.as_bytes())?;
                out.write_all(o.stderr.as_bytes())?;
                continue;
            }
            let (first, more) = first_line(if ok { &o.stdout } else { &o.stderr });
            let first = first.strip_prefix("portwright: error: ").unwrap_or(first);
            let more = if more > 0 {
                th.dim(format!(" (+{more} lines)")).to_string()
            } else {
                String::new()
            };
            // the status column is as wide as `exit N`
            let pad = " ".repeat(6 - plain.len().min(6));
            writeln!(
                out,
                "{:<width$}  {status}{pad}  {first}{more}",
                th.key(o.name())
            )?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::Value::Array(self.outcomes.iter().map(record).collect())
    }

    fn jsonl(&self) -> Vec<serde_json::Value> {
        self.outcomes.iter().map(record).collect()
    }
}
