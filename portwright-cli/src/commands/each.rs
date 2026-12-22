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
use crate::host::Host;
use crate::messages::PREFIX;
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
    let parent = &ctx.host;
    let outcomes: Vec<Outcome> = std::thread::scope(|scope| {
        let handles: Vec<_> = matched
            .iter()
            .map(|entry| scope.spawn(move || run_on(entry, command, parent)))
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
        // the JSON has the result of each run
        if ctx.format == Format::Text {
            ctx.note(format!("{failed} of {} failed", outcomes.len()));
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

fn run_on(entry: &DeviceEntry, command: &[String], parent: &Host) -> Outcome {
    // no config files or variables: the flags below say everything the run needs; the parent's lock folder, so the
    // runs respect a job holding a dongle (CORE-8)
    let host = parent.child(vec![entry.clone()]);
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

/// The non-empty lines of `text`, trimmed.
fn lines(text: &str) -> Vec<&str> {
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect()
}

/// The first line of a run's result and how many others there are.
fn result_line(stdout: &str) -> (String, usize) {
    let lines = lines(stdout);
    let first = lines.first().copied().unwrap_or_default();
    (first.to_owned(), lines.len().saturating_sub(1))
}

/// Why a run failed, in plain text, and how many other lines its stderr has. Notes and warnings may come before the
/// error, and the run may have its own `--color` and `--format`. A refusal has no `error:`; it is the last message.
fn failure_line(stderr: &str) -> (String, usize) {
    let plain = anstream::adapter::strip_str(stderr).to_string();
    let lines = lines(&plain);
    let why = lines
        .iter()
        .find_map(|l| error_message(l))
        .or_else(|| {
            let last = lines.iter().rfind(|l| l.starts_with(PREFIX));
            last.or(lines.first()).map(|l| (*l).to_owned())
        })
        .unwrap_or_default();
    (why, lines.len().saturating_sub(1))
}

/// The message of an error line, as text or as JSON ([crate::output::report_error]).
fn error_message(line: &str) -> Option<String> {
    if let Some(rest) = line.strip_prefix(PREFIX) {
        return rest.trim_start().strip_prefix("error: ").map(str::to_owned);
    }
    let object: serde_json::Value = serde_json::from_str(line).ok()?;
    object["error"]["message"].as_str().map(str::to_owned)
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
            let (line, more) = if ok {
                result_line(&o.stdout)
            } else {
                failure_line(&o.stderr)
            };
            let more = if more > 0 {
                th.dim(format!(" (+{more} lines)")).to_string()
            } else {
                String::new()
            };
            // the status column is as wide as `exit N`
            let pad = " ".repeat(6 - plain.len().min(6));
            writeln!(
                out,
                "{:<width$}  {status}{pad}  {line}{more}",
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failure_shows_its_error_after_notes() {
        let text = "portwright: resetting\nportwright: error: not answered\n";
        assert_eq!(failure_line(text), ("not answered".to_owned(), 1));
        let coloured =
            "\x1b[2mportwright:\x1b[0m resetting\n\x1b[2mportwright:\x1b[0m \x1b[31merror:\x1b[0m not answered\n";
        assert_eq!(failure_line(coloured), ("not answered".to_owned(), 1));
        let json = "{\"note\":\"resetting\"}\n{\"error\":{\"exit\":\"failure\",\"code\":1,\"message\":\"not answered\"}}\n";
        assert_eq!(failure_line(json), ("not answered".to_owned(), 1));
    }

    #[test]
    fn a_failure_without_an_error_line_shows_the_refusal() {
        let refused = "portwright: warning: 3 byte(s) lost\nportwright: timed out\n";
        assert_eq!(
            failure_line(refused),
            ("portwright: timed out".to_owned(), 1)
        );
        let usage = "error: unrecognized subcommand 'x'\n\nUsage: pw power\n";
        assert_eq!(
            failure_line(usage),
            ("error: unrecognized subcommand 'x'".to_owned(), 1)
        );
        assert_eq!(failure_line(""), (String::new(), 0));
    }
}
