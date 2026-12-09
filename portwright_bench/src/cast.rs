//! A bench session as an asciicast v2 file, the format `asciinema rec` writes: a JSON header line, then one
//! `[time, "o", text]` event per line of the file. The book's pages play it with the kit's recording markup.
//!
//! Output comes at its scene time ([crate::Piece::at]), so a recording is the same on every run. Each command line
//! is typed after the prompt at a fixed pace, which moves everything after it on by the typing time: the recording's
//! clock is the scene clock plus the typing so far. The last line is followed by a fresh prompt one pause later, so
//! the finished screen stays a moment before the player loops.

use std::fmt::Write as _;
use std::time::Duration;

use crate::{Run, exit_line};

/// Time from the prompt to the first typed character.
pub const TYPE_START: Duration = Duration::from_millis(400);

/// Time between two typed characters.
pub const TYPE_STEP: Duration = Duration::from_millis(40);

/// Time from the last typed character to Enter.
pub const TYPE_ENTER: Duration = Duration::from_millis(300);

/// Fewest columns of the terminal, however narrow the session.
pub const COLUMNS_MIN: usize = 40;

/// Most rows of the terminal: a longer session scrolls, as in a terminal.
pub const ROWS_MAX: usize = 30;

/// The prompt before each command line.
const PROMPT: &str = "$ ";

/// The asciicast v2 file of `runs`, a session on one bench with `pause` between its lines.
pub fn write(runs: &[Run], pause: Duration) -> String {
    let origin = runs.first().map_or(Duration::ZERO, |run| run.start);
    let mut events = Events::default();
    let mut typing = Duration::ZERO;
    let mut end = Duration::ZERO;
    for run in runs {
        let start = run.start.saturating_sub(origin) + typing;
        events.push(start, PROMPT);
        let mut at = start + TYPE_START;
        for c in run.line.chars() {
            events.push(at, c.encode_utf8(&mut [0; 4]));
            at += TYPE_STEP;
        }
        at += TYPE_ENTER - TYPE_STEP;
        events.push(at, "\n");
        typing += at - start;
        end = at;
        for piece in &run.pieces {
            let piece_at = piece.at.saturating_sub(origin) + typing;
            events.push(piece_at, &piece.text);
            end = end.max(piece_at);
        }
        if let Some(exit) = exit_line(run.code) {
            events.push(end, &exit);
        }
    }
    events.push(end + pause, PROMPT);
    events.into_file()
}

/// The events of a recording, in order, and the screen size they need.
#[derive(Default)]
struct Events {
    lines: Vec<String>,
    at: Duration,
    columns: usize,
    column: usize,
    rows: usize,
}

impl Events {
    /// Adds `text` at `at`, or at the last event's time when that is later: a recording's events never go back.
    fn push(&mut self, at: Duration, text: &str) {
        self.at = self.at.max(at);
        for c in text.chars() {
            if c == '\n' {
                self.rows += 1;
                self.column = 0;
            } else {
                self.column += 1;
                self.columns = self.columns.max(self.column);
            }
        }
        // a terminal in raw mode: a new line needs the carriage return too
        let text = text.replace('\n', "\r\n");
        let ms = self.at.as_millis();
        self.lines.push(format!(
            "[{}.{:03}, \"o\", {}]",
            ms / 1_000,
            ms % 1_000,
            serde_json::Value::String(text)
        ));
    }

    /// The file: the header, then the events.
    fn into_file(self) -> String {
        let columns = self.columns.max(COLUMNS_MIN);
        let rows = (self.rows + 1).min(ROWS_MAX);
        let mut file = format!("{{\"version\": 2, \"width\": {columns}, \"height\": {rows}}}\n");
        for line in &self.lines {
            writeln!(file, "{line}").expect("a String takes any write");
        }
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Piece, Stream};
    use portwright_cli::exit::ExitCode;

    fn run(line: &str, start_ms: u64, pieces: &[(u64, &str)], code: ExitCode) -> Run {
        let pieces: Vec<Piece> = pieces
            .iter()
            .map(|(at_ms, text)| Piece {
                at: Duration::from_millis(*at_ms),
                stream: Stream::Stdout,
                text: (*text).to_owned(),
            })
            .collect();
        Run {
            line: line.to_owned(),
            start: Duration::from_millis(start_ms),
            stdout: pieces.iter().map(|piece| piece.text.as_str()).collect(),
            stderr: String::new(),
            pieces,
            code,
        }
    }

    #[test]
    fn output_comes_at_scene_time_after_the_typing() {
        let cast = write(
            &[
                run(
                    "pw a",
                    10_000,
                    &[(10_000, "x\n"), (10_500, "y\n")],
                    ExitCode::Success,
                ),
                run("pw b", 12_500, &[], ExitCode::BadArgs),
            ],
            Duration::from_secs(2),
        );
        insta::assert_snapshot!(cast);
    }

    #[test]
    fn header_fits_the_widest_line() {
        let wide = "w".repeat(70);
        let cast = write(
            &[run(
                "pw a",
                0,
                &[(0, &format!("{wide}\n"))],
                ExitCode::Success,
            )],
            Duration::from_secs(2),
        );
        let header = cast.lines().next().expect("a cast has a header");
        assert_eq!(header, r#"{"version": 2, "width": 70, "height": 3}"#);
    }
}
