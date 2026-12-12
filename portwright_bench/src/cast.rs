//! A bench session as an asciicast v2 file, the format `asciinema rec` writes: a JSON header line, then one
//! `[time, "o", text]` event per line of the file. The book's pages play it with the kit's recording markup.
//!
//! The recording reads as a person at a terminal (PKG-16). The shell shows its prompt as soon as a command ends.
//! The person reads, then types the next line at an uneven pace: longer gaps between words, now and then a
//! hesitation. `pw` takes a moment to start and open the dongle before its first output. From then on its output
//! comes at its scene time ([crate::Piece::at]), a few hundred µs later as over USB. The pace comes from a
//! generator seeded with each command line, so a recording is the same on every run. After the last line the
//! prompt stays one pause before the player loops.

use std::fmt::Write as _;
use std::time::Duration;

use crate::Run;

/// Most rows of the terminal: a longer session scrolls, as in a terminal.
pub const ROWS_MAX: usize = 30;

/// The prompt before each command line.
const PROMPT: &str = "$ ";

/// The asciicast v2 file of `runs`, a session on one bench with `pause` between its lines, on a terminal of
/// `columns` by `rows`.
pub fn write(runs: &[Run], pause: Duration, columns: usize, rows: usize) -> String {
    let mut events = Events::default();
    events.push(Duration::ZERO, PROMPT);
    let mut prompt = Duration::ZERO;
    for (nth, run) in runs.iter().enumerate() {
        let mut pace = Pace::new(&run.line, nth);
        // the first line after a short look at the prompt, every later one after reading the output above it
        let mut at = prompt
            + if nth == 0 {
                pace.between(700, 1_100)
            } else {
                pause.mul_f64(0.6) + pace.between(0, 900)
            };
        let mut previous = ' ';
        for c in run.line.chars() {
            events.push(at, c.encode_utf8(&mut [0; 4]));
            at += pace.key(previous, c);
            previous = c;
        }
        at += pace.between(120, 380);
        events.push(at, "\n");
        // `pw` starts, finds the dongle and opens it before it prints anything
        let output = at + pace.between(70, 160);
        let mut end = at;
        for piece in &run.pieces {
            let piece_at = output + piece.at.saturating_sub(run.start) + pace.micros(200, 2_500);
            events.push(piece_at, &piece.text);
            end = end.max(piece_at);
        }
        prompt = end + pace.micros(1_500, 6_000);
        events.push(prompt, PROMPT);
    }
    // the last screen stays a moment before the player loops
    events.push(prompt + pause, "");
    events.into_file(columns, rows)
}

/// `text` without its terminal control sequences: what a terminal shows of it, in plain text.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            // CSI: parameters and intermediates up to a final byte in @..~
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            // OSC: up to BEL or ESC \
            Some(']') => {
                while let Some(c) = chars.next() {
                    if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            // a two-character sequence, or a lone ESC at the end
            _ => {}
        }
    }
    out
}

/// The pace of a person and a PC: random, but the same for the same command line at the same place in a session.
struct Pace(u64);

impl Pace {
    fn new(line: &str, nth: usize) -> Self {
        // FNV-1a of the line and its place
        let mut seed: u64 = 0xcbf2_9ce4_8422_2325;
        for b in line.bytes().chain(nth.to_le_bytes()) {
            seed = (seed ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3);
        }
        Pace(seed)
    }

    /// The next number (splitmix64).
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// A time from `low_us` up to `high_us`.
    fn micros(&mut self, low_us: u64, high_us: u64) -> Duration {
        Duration::from_micros(low_us + self.next() % (high_us - low_us + 1))
    }

    /// A time from `low_ms` up to `high_ms`.
    fn between(&mut self, low_ms: u64, high_ms: u64) -> Duration {
        self.micros(low_ms * 1_000, high_ms * 1_000)
    }

    /// The time from typing `c` to the next key, `previous` typed before it: a word goes fast, a gap after it or
    /// before a flag takes longer, and one key in about twelve comes after a hesitation.
    fn key(&mut self, previous: char, c: char) -> Duration {
        let mut gap = self.between(45, 125);
        if c == ' ' || (previous == ' ' && c == '-') {
            gap += self.between(40, 200);
        }
        if self.next().is_multiple_of(12) {
            gap += self.between(150, 420);
        }
        gap
    }
}

/// The events of a recording, in order.
#[derive(Default)]
struct Events {
    lines: Vec<String>,
    at: Duration,
}

impl Events {
    /// Adds `text` at `at`, or at the last event's time when that is later: a recording's events never go back.
    fn push(&mut self, at: Duration, text: &str) {
        self.at = self.at.max(at);
        // a terminal in raw mode: a new line needs the carriage return too
        let text = text.replace('\n', "\r\n");
        let us = self.at.as_micros();
        self.lines.push(format!(
            "[{}.{:06}, \"o\", {}]",
            us / 1_000_000,
            us % 1_000_000,
            serde_json::Value::String(text)
        ));
    }

    /// The file: the header, then the events.
    fn into_file(self, columns: usize, rows: usize) -> String {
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
            screen: None,
        }
    }

    fn session() -> Vec<Run> {
        vec![
            run(
                "pw a",
                10_000,
                &[(10_000, "x\n"), (10_500, "y\n")],
                ExitCode::Success,
            ),
            run("pw b", 12_500, &[], ExitCode::BadArgs),
        ]
    }

    /// The events' times, in µs.
    fn times(cast: &str) -> Vec<u64> {
        cast.lines()
            .skip(1)
            .map(|line| {
                let event: serde_json::Value = serde_json::from_str(line).unwrap();
                (event[0].as_f64().unwrap() * 1e6).round() as u64
            })
            .collect()
    }

    #[test]
    fn a_session_types_and_prints_at_a_persons_pace() {
        let cast = write(&session(), Duration::from_secs(2), 80, 6);
        insta::assert_snapshot!(cast);
    }

    #[test]
    fn the_same_session_records_the_same() {
        let pause = Duration::from_secs(2);
        assert_eq!(
            write(&session(), pause, 80, 6),
            write(&session(), pause, 80, 6)
        );
    }

    #[test]
    fn output_keeps_its_scene_spacing() {
        let cast = write(&session(), Duration::from_secs(2), 80, 6);
        let lines: Vec<&str> = cast.lines().collect();
        let x = lines.iter().position(|l| l.contains(r#""x\r\n""#)).unwrap() - 1;
        let y = lines.iter().position(|l| l.contains(r#""y\r\n""#)).unwrap() - 1;
        let times = times(&cast);
        let gap = times[y] - times[x];
        // 500 ms of scene time, give or take the transfer time of each piece
        assert!((497_500..=502_500).contains(&gap), "{gap} µs");
    }

    #[test]
    fn keys_come_at_an_uneven_pace() {
        let line = "pw power watch --interval 500ms --count 4";
        let cast = write(
            &[run(line, 0, &[], ExitCode::Success)],
            Duration::from_secs(2),
            80,
            3,
        );
        let times = times(&cast);
        // the prompt, then one event per key
        let gaps: Vec<u64> = times[1..=line.len()]
            .windows(2)
            .map(|w| w[1] - w[0])
            .collect();
        let shortest = gaps.iter().min().unwrap();
        let longest = gaps.iter().max().unwrap();
        assert!(*shortest >= 45_000, "{gaps:?}");
        assert!(longest - shortest > 100_000, "{gaps:?}");
    }

    #[test]
    fn the_header_has_the_terminals_size() {
        let cast = write(&session(), Duration::from_secs(2), 80, 6);
        let header = cast.lines().next().expect("a cast has a header");
        assert_eq!(header, r#"{"version": 2, "width": 80, "height": 6}"#);
    }

    #[test]
    fn plain_drops_colours_and_screen_controls() {
        assert_eq!(
            plain("\x1b[?1049h\x1b[38;5;9mred\x1b[0m and \x1b]0;title\x07plain\n"),
            "red and plain\n"
        );
    }
}
