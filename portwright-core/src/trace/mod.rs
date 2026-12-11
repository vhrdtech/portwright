//! A trace (CLI-38): the target's console lines and the meter's readings on one time axis, the dongle's clock. Both
//! streams carry the device time they were taken at (FW-75), so a log line and the current around it line up without
//! guessing at USB latency.
//!
//! A trace is kept as JSON lines: a [Header] first, then one [Event] per line in the order they arrived. Times are
//! the dongle's, in seconds; [Trace::start_s] is when the recording began. [spans] cuts a trace at its console lines
//! and says what the current did after each; [html] draws a trace as a page.
//!
//! ```text
//! {"kind":"header","format":1,"console":"plug","baud":115200,"meter":"every 10ms","start_s":12.0}
//! {"kind":"meter","t_s":12.004,"vbus_v":5.079,"current_a":0.00035}
//! {"kind":"line","t_s":12.01,"text":"wake #1"}
//! ```

pub mod html;
pub mod record;
pub mod spans;

use std::io::{BufRead, Read, Write};

use serde::{Deserialize, Serialize};

/// Version of the record format a [Header] names; a reader refuses a newer one.
pub const FORMAT: u32 = 1;

/// Longest line a trace file may have, in bytes: a console line is far shorter.
pub const LINE_BYTES_MAX: usize = 64 * 1024;

/// Most events one trace holds: an hour of meter samples at 1.6 kHz, with room for the console.
pub const EVENTS_MAX: usize = 8_000_000;

/// What a trace recorded, at its start.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Header {
    /// Version of the record format, [FORMAT].
    pub format: u32,
    /// The dongle's serial number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<String>,
    /// Where the console came from: `plug` (SBU) or `header`.
    pub console: String,
    /// Baud rate the console ran at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baud: Option<u32>,
    /// How the meter was read: `every 10ms`, `samples`.
    pub meter: String,
    /// Device time the recording began, s: the trace starts here. Without it (a trace from before CLI-74), the
    /// earliest event is the start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_s: Option<f64>,
}

/// One meter reading at a device time.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Reading {
    /// Device time, s.
    pub t_s: f64,
    /// VBUS_IN, V.
    pub vbus_v: f64,
    /// Current to the device under test, A.
    pub current_a: f64,
}

/// One console line, without its line end, at the device time of its first byte.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Line {
    /// Device time, s.
    pub t_s: f64,
    /// The text; bytes that are not UTF-8 or are control characters as `\xNN`.
    pub text: String,
}

/// One record of a trace file.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Event {
    Header(Header),
    Meter(Reading),
    Line(Line),
    /// A record of a later format: skipped.
    Unknown,
}

impl Event {
    /// Parses one line of a trace file. A record of a kind this program does not know is [Event::Unknown].
    ///
    /// Parsed through a [serde_json::Value] rather than serde's internally tagged enums: those buffer numbers in a
    /// way that fails when another crate turns on serde_json's `arbitrary_precision`.
    ///
    /// # Errors
    ///
    /// When the line is not a JSON object with a `kind`, or a known kind lacks a field.
    pub fn from_json_line(line: &[u8]) -> serde_json::Result<Self> {
        use serde::de::Error as _;
        let value: serde_json::Value = serde_json::from_slice(line)?;
        let kind = value
            .get("kind")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| serde_json::Error::custom("a record without `kind`"))?;
        Ok(match kind {
            "header" => Event::Header(serde_json::from_value(value)?),
            "meter" => Event::Meter(serde_json::from_value(value)?),
            "line" => Event::Line(serde_json::from_value(value)?),
            _ => Event::Unknown,
        })
    }

    /// The event as one line of a trace file, without its line end.
    pub fn to_json_line(&self) -> String {
        serde_json::to_string(self).expect("trace events are plain fields: always serialize")
    }

    /// Writes the event as one line of a trace file.
    ///
    /// # Errors
    ///
    /// When `out` fails.
    pub fn write_to(&self, out: &mut dyn Write) -> std::io::Result<()> {
        writeln!(out, "{}", self.to_json_line())
    }
}

/// Why a trace file could not be read.
#[derive(Debug, thiserror::Error)]
pub enum TraceError {
    #[error("reading the trace")]
    Io(#[from] std::io::Error),
    #[error("line {line}: not a trace record")]
    Json {
        line: usize,
        #[source]
        source: serde_json::Error,
    },
    #[error("line {line}: longer than {LINE_BYTES_MAX} bytes")]
    LineTooLong { line: usize },
    #[error("more than {EVENTS_MAX} events")]
    TooManyEvents,
    #[error("no header record: not a trace of `pw trace record`")]
    NoHeader,
    #[error("trace format {0} is newer than this program's ({FORMAT}): update it")]
    Newer(u32),
}

/// A whole trace: its header, the meter readings and the console lines, each sorted by device time.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Trace {
    pub header: Header,
    pub readings: Vec<Reading>,
    pub lines: Vec<Line>,
}

impl Trace {
    /// An empty trace with `header`.
    pub fn new(header: Header) -> Self {
        Trace {
            header,
            readings: Vec::new(),
            lines: Vec::new(),
        }
    }

    /// Adds `event` and keeps both lists sorted by time; a header replaces the one there.
    pub fn push(&mut self, event: Event) {
        match event {
            Event::Header(h) => self.header = h,
            Event::Meter(r) => insert_sorted(&mut self.readings, r, |r| r.t_s),
            Event::Line(l) => insert_sorted(&mut self.lines, l, |l| l.t_s),
            Event::Unknown => {}
        }
    }

    /// Reads a trace file: a header, then events.
    ///
    /// # Errors
    ///
    /// When the input fails, a line is not a record or too long, the header is missing or newer, or there are more
    /// than [EVENTS_MAX] events.
    pub fn read(input: impl BufRead) -> Result<Self, TraceError> {
        let mut trace = Trace::default();
        let mut header = false;
        let mut count = 0usize;
        let mut input = input;
        let mut buf = Vec::new();
        for line in 1usize.. {
            buf.clear();
            let n = (&mut input)
                .take(LINE_BYTES_MAX as u64 + 1)
                .read_until(b'\n', &mut buf)?;
            if n == 0 {
                break;
            }
            if buf.len() > LINE_BYTES_MAX {
                return Err(TraceError::LineTooLong { line });
            }
            if buf.trim_ascii().is_empty() {
                continue;
            }
            let event =
                Event::from_json_line(&buf).map_err(|source| TraceError::Json { line, source })?;
            match &event {
                Event::Header(h) if h.format > FORMAT => return Err(TraceError::Newer(h.format)),
                Event::Header(_) => header = true,
                _ if !header => return Err(TraceError::NoHeader),
                _ => {}
            }
            count += 1;
            if count > EVENTS_MAX {
                return Err(TraceError::TooManyEvents);
            }
            trace.push(event);
        }
        if !header {
            return Err(TraceError::NoHeader);
        }
        Ok(trace)
    }

    /// Writes the trace as a trace file: the header, then the events by time, a line before a reading at the same
    /// time.
    ///
    /// # Errors
    ///
    /// When `out` fails.
    pub fn write_to(&self, out: &mut dyn Write) -> std::io::Result<()> {
        Event::Header(self.header.clone()).write_to(out)?;
        let mut readings = self.readings.iter().peekable();
        for line in &self.lines {
            while let Some(r) = readings.next_if(|r| r.t_s < line.t_s) {
                Event::Meter(*r).write_to(out)?;
            }
            Event::Line(line.clone()).write_to(out)?;
        }
        for r in readings {
            Event::Meter(*r).write_to(out)?;
        }
        Ok(())
    }

    /// Device time the trace starts, s: [Header::start_s], else the earliest event; `None` for an empty trace.
    pub fn start_s(&self) -> Option<f64> {
        let reading = self.readings.first().map(|r| r.t_s);
        let line = self.lines.first().map(|l| l.t_s);
        let earliest = match (reading, line) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        earliest.map(|e| self.header.start_s.map_or(e, |s| s.min(e)))
    }

    /// Device time of the latest event, s; `None` for an empty trace.
    pub fn end_s(&self) -> Option<f64> {
        let reading = self.readings.last().map(|r| r.t_s);
        let line = self.lines.last().map(|l| l.t_s);
        match (reading, line) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        }
    }
}

/// Inserts `item` after every item at or before its time: at the end when it is the latest, as almost every event is.
fn insert_sorted<T>(items: &mut Vec<T>, item: T, t: impl Fn(&T) -> f64) {
    let at = t(&item);
    let index = items.partition_point(|x| t(x) <= at);
    items.insert(index, item);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Header {
        Header {
            format: FORMAT,
            serial: Some("0035".to_owned()),
            console: "plug".to_owned(),
            baud: Some(115_200),
            meter: "every 10ms".to_owned(),
            start_s: None,
        }
    }

    #[test]
    fn records_round_trip() {
        let mut trace = Trace::new(header());
        trace.push(Event::Meter(Reading {
            t_s: 1.0,
            vbus_v: 5.0,
            current_a: 0.01,
        }));
        trace.push(Event::Line(Line {
            t_s: 1.0,
            text: "wake #1".to_owned(),
        }));
        // arrives late: sorted in
        trace.push(Event::Meter(Reading {
            t_s: 0.99,
            vbus_v: 5.0,
            current_a: 0.0003,
        }));
        let mut file = Vec::new();
        trace.write_to(&mut file).unwrap();
        let text = String::from_utf8(file.clone()).unwrap();
        assert_eq!(
            text,
            concat!(
                r#"{"kind":"header","format":1,"serial":"0035","console":"plug","baud":115200,"meter":"every 10ms"}"#,
                "\n",
                r#"{"kind":"meter","t_s":0.99,"vbus_v":5.0,"current_a":0.0003}"#,
                "\n",
                r#"{"kind":"line","t_s":1.0,"text":"wake #1"}"#,
                "\n",
                r#"{"kind":"meter","t_s":1.0,"vbus_v":5.0,"current_a":0.01}"#,
                "\n",
            )
        );
        assert_eq!(Trace::read(file.as_slice()).unwrap(), trace);
        assert_eq!(trace.start_s(), Some(0.99));
        assert_eq!(trace.end_s(), Some(1.0));
    }

    /// A trace starts when its recording began, before its first event; a trace without that starts at its first.
    #[test]
    fn a_trace_starts_at_its_header_start() {
        let file =
            br#"{"kind":"header","format":1,"console":"plug","meter":"samples","start_s":0.5}
{"kind":"line","t_s":2.0,"text":"ok"}
"#;
        let mut trace = Trace::read(file.as_slice()).unwrap();
        assert_eq!(trace.start_s(), Some(0.5));
        trace.header.start_s = None;
        assert_eq!(trace.start_s(), Some(2.0));
    }

    #[test]
    fn readers_skip_unknown_records_and_fields() {
        let file = br#"{"kind":"header","format":1,"console":"plug","meter":"samples","later":true}
{"kind":"marker","t_s":1.0}

{"kind":"line","t_s":2.0,"text":"ok","source":"rtt"}
"#;
        let trace = Trace::read(file.as_slice()).unwrap();
        assert_eq!(trace.lines.len(), 1);
        assert_eq!(trace.header.baud, None);
    }

    #[test]
    fn bad_files_say_why() {
        let no_header = br#"{"kind":"line","t_s":2.0,"text":"ok"}"#;
        assert!(matches!(
            Trace::read(no_header.as_slice()),
            Err(TraceError::NoHeader)
        ));
        assert!(matches!(Trace::read(&b""[..]), Err(TraceError::NoHeader)));
        let newer = br#"{"kind":"header","format":9,"console":"plug","meter":"samples"}"#;
        assert!(matches!(
            Trace::read(newer.as_slice()),
            Err(TraceError::Newer(9))
        ));
        let junk =
            b"{\"kind\":\"header\",\"format\":1,\"console\":\"plug\",\"meter\":\"x\"}\nhello\n";
        let err = Trace::read(junk.as_slice()).unwrap_err();
        assert!(matches!(err, TraceError::Json { line: 2, .. }), "{err}");
        let long = vec![b'x'; LINE_BYTES_MAX + 10];
        assert!(matches!(
            Trace::read(long.as_slice()),
            Err(TraceError::LineTooLong { line: 1 })
        ));
    }
}
