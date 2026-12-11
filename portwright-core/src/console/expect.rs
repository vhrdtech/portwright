//! Waiting for a line on a UART (CLI-35): the received bytes are split into text lines and tested against a
//! pattern to wait for and patterns that fail the wait. The CLI's `uart expect` and the bindings' `expect()` share
//! this.
//!
//! A line is tested as text, control characters written as `\xNN` like [super::escape] does. The line still being
//! received is tested too, so a prompt without a line end (`> `) matches; a pattern ending in `$` can therefore match
//! early.

use std::future::Future;
use std::io::Write;
use std::time::{Duration, Instant};

use wire_weaver_client::StreamEvent;

use super::{RxErrors, escape, write_out};
use crate::error::{Error, Result};
use crate::levels::UartPort;

/// Longest line kept for matching, in bytes; the rest of a longer line is not matched.
pub const LINE_MAX_BYTES: usize = 64 * 1024;

/// What a line must contain to match.
#[derive(Clone, Debug)]
pub enum Pattern {
    /// The line contains this text.
    Text(String),
    /// The regular expression matches somewhere in the line.
    Regex(regex::Regex),
}

impl Pattern {
    /// A pattern that matches lines containing `text`.
    pub fn text(text: impl Into<String>) -> Self {
        Pattern::Text(text.into())
    }

    /// A pattern from regular expression `source`; an error says what is wrong with it.
    pub fn regex(source: &str) -> std::result::Result<Self, regex::Error> {
        regex::Regex::new(source).map(Pattern::Regex)
    }

    /// The pattern as written.
    pub fn source(&self) -> &str {
        match self {
            Pattern::Text(t) => t,
            Pattern::Regex(r) => r.as_str(),
        }
    }

    fn is_match(&self, line: &str) -> bool {
        match self {
            Pattern::Text(t) => line.contains(t.as_str()),
            Pattern::Regex(r) => r.is_match(line),
        }
    }
}

/// What to wait for.
#[derive(Clone, Debug)]
pub struct ExpectOptions {
    /// The wait succeeds on the first line that matches this.
    pub pattern: Pattern,
    /// The wait fails on the first line that matches one of these (tested before `pattern`).
    pub fail_on: Vec<Pattern>,
    /// The wait times out after this long without a match.
    pub timeout: Duration,
}

/// How a wait ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExpectOutcome {
    /// A line matched [ExpectOptions::pattern].
    Matched {
        /// The line, as text.
        line: String,
    },
    /// A line matched the `fail_on` pattern at `index`.
    FailedOn {
        /// Position in [ExpectOptions::fail_on].
        index: usize,
        /// The line, as text.
        line: String,
    },
    /// [ExpectOptions::timeout] ran out.
    Timeout,
    /// The stream closed or the dongle went away.
    Closed,
    /// `stop` resolved (Ctrl-C).
    Stopped,
}

/// What a wait saw.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExpectSummary {
    pub outcome: ExpectOutcome,
    /// Bytes received and written to the log.
    pub received: u64,
    /// Bytes the dongle received but could not deliver (its buffer was full).
    pub lost: u64,
    pub errors: RxErrors,
    /// How long the wait took.
    pub elapsed: Duration,
}

/// Splits received bytes into lines and tests them.
#[derive(Clone, Debug)]
pub struct Expecter {
    options: ExpectOptions,
    open: Vec<u8>,
}

impl Expecter {
    pub fn new(options: ExpectOptions) -> Self {
        Expecter {
            options,
            open: Vec::new(),
        }
    }

    /// Feeds `bytes`; the outcome once a pattern matched, `None` while the wait goes on.
    pub fn feed(&mut self, bytes: &[u8]) -> Option<ExpectOutcome> {
        self.feed_counted(bytes).map(|(_, outcome)| outcome)
    }

    /// Feeds `bytes` as [Expecter::feed] does; with the outcome, how many of `bytes` it took: up to the end of the
    /// line that matched, or all of them when the line still being received matched.
    pub fn feed_counted(&mut self, bytes: &[u8]) -> Option<(usize, ExpectOutcome)> {
        for (i, &b) in bytes.iter().enumerate() {
            match b {
                b'\n' => {
                    let outcome = self.test();
                    self.open.clear();
                    if let Some(outcome) = outcome {
                        return Some((i + 1, outcome));
                    }
                }
                b'\r' => {}
                _ if self.open.len() < LINE_MAX_BYTES => self.open.push(b),
                _ => {}
            }
        }
        self.test().map(|outcome| (bytes.len(), outcome))
    }

    fn test(&self) -> Option<ExpectOutcome> {
        if self.open.is_empty() {
            return None;
        }
        let line = escape(&self.open);
        if let Some(index) = self.options.fail_on.iter().position(|p| p.is_match(&line)) {
            return Some(ExpectOutcome::FailedOn { index, line });
        }
        self.options
            .pattern
            .is_match(&line)
            .then_some(ExpectOutcome::Matched { line })
    }
}

/// Waits on `port` for a line: everything received goes to `log` as it came, until a pattern matches, the
/// timeout runs out, the stream closes or `stop` resolves.
pub async fn expect(
    port: &mut UartPort,
    options: &ExpectOptions,
    log: &mut dyn Write,
    stop: impl Future<Output = ()>,
) -> Result<ExpectSummary> {
    let mut expecter = Expecter::new(options.clone());
    receive_until(port, options.timeout, stop, |bytes| {
        write_out(log, bytes)?;
        Ok(expecter.feed(bytes))
    })
    .await
}

/// Receives on `port` and hands each piece to `on_bytes` until it answers an outcome, `timeout` runs out, the
/// stream closes or `stop` resolves.
pub(crate) async fn receive_until(
    port: &mut UartPort,
    timeout: Duration,
    stop: impl Future<Output = ()>,
    mut on_bytes: impl FnMut(&[u8]) -> Result<Option<ExpectOutcome>>,
) -> Result<ExpectSummary> {
    tokio::pin!(stop);
    let started = Instant::now();
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    let mut summary = ExpectSummary {
        outcome: ExpectOutcome::Closed,
        received: 0,
        lost: 0,
        errors: RxErrors::default(),
        elapsed: Duration::ZERO,
    };
    loop {
        tokio::select! {
            event = port.rx.recv_event() => {
                match event.map_err(|e| Error::Link(format!("uart rx: {e}")))? {
                    StreamEvent::Item { value, .. } => {
                        summary.errors.add(value.flags.as_ref());
                        let bytes = value.bytes.into_inner();
                        summary.received += bytes.len() as u64;
                        if let Some(outcome) = on_bytes(&bytes)? {
                            summary.outcome = outcome;
                            break;
                        }
                    }
                    StreamEvent::Gap { units, .. } => summary.lost += units,
                    StreamEvent::Closed | StreamEvent::Disconnected => {
                        summary.outcome = ExpectOutcome::Closed;
                        break;
                    }
                    _ => {}
                }
            }
            () = &mut deadline => {
                summary.outcome = ExpectOutcome::Timeout;
                break;
            }
            () = &mut stop => {
                summary.outcome = ExpectOutcome::Stopped;
                break;
            }
        }
    }
    summary.elapsed = started.elapsed();
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(pattern: Pattern, fail_on: Vec<Pattern>) -> ExpectOptions {
        ExpectOptions {
            pattern,
            fail_on,
            timeout: Duration::from_secs(1),
        }
    }

    #[test]
    fn matches_across_pieces_and_ends_of_lines() {
        let mut e = Expecter::new(options(Pattern::text("ready"), vec![]));
        assert_eq!(e.feed(b"radio: cal"), None);
        assert_eq!(e.feed(b"ibrating...\r\nradio: re"), None);
        assert_eq!(
            e.feed(b"ady, channel 11\r\n"),
            Some(ExpectOutcome::Matched {
                line: "radio: ready, channel 11".to_owned()
            })
        );
    }

    #[test]
    fn feed_counted_says_where_the_match_ends() {
        let mut e = Expecter::new(options(Pattern::text("ok"), vec![]));
        assert_eq!(
            e.feed_counted(b"one\r\nok\r\nthree\n"),
            Some((
                9,
                ExpectOutcome::Matched {
                    line: "ok".to_owned()
                }
            ))
        );
        let mut e = Expecter::new(options(Pattern::text("> "), vec![]));
        assert_eq!(e.feed_counted(b"x\n> ").map(|(n, _)| n), Some(4));
    }

    #[test]
    fn a_prompt_without_line_end_matches() {
        let mut e = Expecter::new(options(Pattern::text("> "), vec![]));
        assert_eq!(e.feed(b"version\r\n"), None);
        assert!(e.feed(b"> ").is_some());
    }

    #[test]
    fn fail_on_wins_and_names_its_pattern() {
        let fail = vec![Pattern::text("panic"), Pattern::regex("^ERR").unwrap()];
        let mut e = Expecter::new(options(Pattern::text("boot"), fail));
        assert_eq!(
            e.feed(b"ERR: boot failed\n"),
            Some(ExpectOutcome::FailedOn {
                index: 1,
                line: "ERR: boot failed".to_owned()
            })
        );
    }

    #[test]
    fn regex_and_escapes() {
        let mut e = Expecter::new(options(Pattern::regex(r"channel \d+").unwrap(), vec![]));
        assert_eq!(e.feed(b"\x1b[0mradio"), None);
        assert_eq!(
            e.feed(b" channel 11\n"),
            Some(ExpectOutcome::Matched {
                line: "\\x1b[0mradio channel 11".to_owned()
            })
        );
        assert!(Pattern::regex("(").is_err());
    }
}
