//! Library face of the Portwright CLI.
//!
//! The binary (`src/main.rs`) calls [run] on the process's [host::Host]; tests call it on an isolated host to run
//! several command lines in-process against one mock (CLI-57). Examples (e.g. `examples/theme_preview.rs`) reuse
//! the theme and command tree.

pub mod cli;
pub mod commands;
pub mod completion;
pub mod context;
pub mod exit;
pub mod host;
pub mod output;
pub mod project_config;
pub mod reference;
pub mod theme;

use std::ffi::OsString;
use std::io::Write;

/// Runs `pw` with `args` (the program name first) on `host`, as the binary does: parses the command line,
/// dispatches the command and reports a failure on the host's stderr in the selected format. Answers the exit code.
pub fn run(
    args: impl IntoIterator<Item = impl Into<OsString>>,
    host: &host::Host,
) -> exit::ExitCode {
    let args: Vec<OsString> = args.into_iter().map(Into::into).collect();
    let cli = match cli::Cli::try_parse_styled_from(&args, host) {
        Ok(cli) => cli,
        Err(err) => return report_clap_error(&err, host),
    };
    let mut ctx = context::Context::from_cli(&cli, host);
    ctx.command_line = args
        .iter()
        .map(|a| a.to_string_lossy())
        .collect::<Vec<_>>()
        .join(" ");
    match commands::dispatch(&ctx, cli.command) {
        Ok(code) => code,
        // `pw power status | head -2`: a reader that went away is not an error (CLI-48)
        Err(err) if exit::is_broken_pipe(&err) => exit::ExitCode::Success,
        Err(err) => {
            let code = exit::ExitCode::from(&err);
            // text: one line; json / jsonl: one json object (CLI-52). Nothing more to do if stderr is gone too.
            _ = output::report_error(ctx.format, &err, code, &mut host.stderr.writer());
            code
        }
    }
}

/// Help and version go to stdout with exit code 0, a usage error to stderr with [exit::ExitCode::BadArgs].
fn report_clap_error(err: &clap::Error, host: &host::Host) -> exit::ExitCode {
    let (sink, code) = if err.use_stderr() {
        (&host.stderr, exit::ExitCode::BadArgs)
    } else {
        (&host.stdout, exit::ExitCode::Success)
    };
    let rendered = err.render();
    let text = if sink.is_terminal() {
        rendered.ansi().to_string()
    } else {
        rendered.to_string()
    };
    _ = sink.writer().write_all(text.as_bytes());
    code
}
