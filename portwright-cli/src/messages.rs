//! What a command says besides its result (CLI-51, CLI-52): notes, warnings and errors on the host's stderr. This is
//! the one place that writes them, so `--format`, `--color` and `-q` hold for every command.
//!
//! In text a message is a line that starts with `portwright:`; under `json` and `jsonl` it is one JSON object on one line,
//! `{"note": ...}`, `{"warning": ...}` or `{"error": ...}`. A closed stderr never stops a command.

use std::fmt::Display;
use std::io::Write;

use crate::cli::Format;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{error_json, report_error};
use crate::theme::Theme;

/// How every message in text begins.
pub(crate) const PREFIX: &str = "portwright:";

impl Context {
    /// Tells what the command did or waits for, unless `-q` was given.
    pub fn note(&self, text: impl Display) {
        if !self.quiet {
            self.explain(text);
        }
    }

    /// Tells the command to run next, unless `-q` was given.
    pub fn next_step(&self, command: impl Display) {
        if !self.quiet {
            let command = command.to_string();
            let th = self.stderr_theme();
            let line = format!("{} {}", th.dim("next:"), th.key(&command));
            self.say("next", &command, &line);
        }
    }

    /// Warns about something that did not stop the command, unless `-q` was given.
    pub fn warn(&self, text: impl Display) {
        if !self.quiet {
            let text = text.to_string();
            let line = format!("{} {text}", self.stderr_theme().warn("warning:"));
            self.say("warning", &text, &line);
        }
    }

    /// Explains a failure, also with `-q`: a note that belongs to an error.
    pub fn explain(&self, text: impl Display) {
        let text = text.to_string();
        self.say("note", &text, &text);
    }

    /// Says why the command ends with `exit`, for a refusal that is no [anyhow::Error].
    pub fn fail(&self, exit: ExitCode, text: impl Display) -> ExitCode {
        let text = text.to_string();
        let line = match self.format {
            Format::Text => format!("{} {text}", self.stderr_theme().bad(PREFIX)),
            Format::Json | Format::Jsonl => error_json(&anyhow::Error::msg(text), exit).to_string(),
        };
        self.write_line(&line);
        exit
    }

    /// Reports the error the command ends with and answers its exit code `exit`.
    pub fn report(&self, err: &anyhow::Error, exit: ExitCode) -> ExitCode {
        let mut line = Vec::new();
        // writing into a Vec can't fail
        _ = report_error(self.format, &self.stderr_theme(), err, exit, &mut line);
        _ = self.host.stderr.writer().write_all(&line);
        exit
    }

    /// One message: `line` after the prefix in text, `{key: text}` in JSON.
    fn say(&self, key: &str, text: &str, line: &str) {
        let line = match self.format {
            Format::Text => format!("{} {line}", self.stderr_theme().dim(PREFIX)),
            Format::Json | Format::Jsonl => serde_json::json!({ key: text }).to_string(),
        };
        self.write_line(&line);
    }

    /// Writes `line` in one piece, so that lines of several threads do not mix.
    fn write_line(&self, line: &str) {
        _ = self
            .host
            .stderr
            .writer()
            .write_all(format!("{line}\n").as_bytes());
    }

    fn stderr_theme(&self) -> Theme {
        Theme::for_sink(self.color, &self.host.stderr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::ColorMode;
    use crate::host::Host;

    fn context(format: Format, color: ColorMode, quiet: bool) -> Context {
        Context {
            device: None,
            format,
            color,
            verbosity: 0,
            quiet,
            config: Vec::new(),
            host: Host::isolated(vec![]),
            lock_wait: std::time::Duration::ZERO,
            command_line: String::new(),
        }
    }

    /// What every kind of message writes to stderr.
    fn all_messages(ctx: &Context) -> String {
        ctx.note("wrote a file");
        ctx.next_step("pw info");
        ctx.warn("3 byte(s) lost");
        ctx.explain("the value was not saved");
        assert_eq!(ctx.fail(ExitCode::Timeout, "timed out"), ExitCode::Timeout);
        let err = anyhow::anyhow!("no such thing");
        assert_eq!(ctx.report(&err, ExitCode::BadArgs), ExitCode::BadArgs);
        assert!(ctx.host.stdout.take().is_empty());
        String::from_utf8(ctx.host.stderr.take()).unwrap()
    }

    #[test]
    fn text_without_colour() {
        let ctx = context(Format::Text, ColorMode::Auto, false);
        assert_eq!(
            all_messages(&ctx),
            "portwright: wrote a file\n\
             portwright: next: pw info\n\
             portwright: warning: 3 byte(s) lost\n\
             portwright: the value was not saved\n\
             portwright: timed out\n\
             portwright: error: no such thing\n"
        );
    }

    #[test]
    fn quiet_keeps_what_belongs_to_an_error() {
        let ctx = context(Format::Text, ColorMode::Auto, true);
        assert_eq!(
            all_messages(&ctx),
            "portwright: the value was not saved\n\
             portwright: timed out\n\
             portwright: error: no such thing\n"
        );
    }

    #[test]
    fn json_is_one_object_a_line_and_never_coloured() {
        for format in [Format::Json, Format::Jsonl] {
            let text = all_messages(&context(format, ColorMode::Always, false));
            let lines: Vec<serde_json::Value> = text
                .lines()
                .map(|l| serde_json::from_str(l).unwrap())
                .collect();
            assert_eq!(lines[0], serde_json::json!({ "note": "wrote a file" }));
            assert_eq!(lines[1], serde_json::json!({ "next": "pw info" }));
            assert_eq!(lines[2], serde_json::json!({ "warning": "3 byte(s) lost" }));
            assert_eq!(lines[4]["error"]["exit"], "timeout");
            assert_eq!(lines[5]["error"]["message"], "no such thing");
            assert_eq!(lines.len(), 6);
        }
    }

    #[test]
    fn colour_marks_the_kind_of_message() {
        let text = all_messages(&context(Format::Text, ColorMode::Always, false));
        let th = Theme::new(true);
        assert!(text.contains(&th.warn("warning:").to_string()), "{text:?}");
        assert!(text.contains(&th.bad("error:").to_string()), "{text:?}");
        assert!(text.contains(&th.bad(PREFIX).to_string()), "{text:?}");
    }
}
