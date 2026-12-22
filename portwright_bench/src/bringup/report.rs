//! The result file: one JSON document per run, written again after every check, and its text summary.
//!
//! It names the board, the builds and the values, nothing about the computer or its user: no host name, no user name,
//! no path, and not the board's own label, which people fill with names.

use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::Setup;
use super::restore::Found;

/// Version of the file's layout, counted up when a reader has to change.
pub const FORMAT: u32 = 1;

/// How a value or a whole check came out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Within its limit.
    Pass,
    /// Out of its limit.
    Fail,
    /// No document gives a limit: the number is what counts.
    Measured,
    /// The check could not be carried out to its end: `reason` says why.
    Error,
    /// Not started: `reason` says why.
    NotRun,
    /// Started and not finished: the run was stopped, or its connection lost. The next run repeats the check.
    Interrupted,
}

impl Verdict {
    pub const fn name(self) -> &'static str {
        match self {
            Verdict::Pass => "pass",
            Verdict::Fail => "FAIL",
            Verdict::Measured => "measured",
            Verdict::Error => "ERROR",
            Verdict::NotRun => "not run",
            Verdict::Interrupted => "interrupted",
        }
    }
}

/// What a check read.
#[derive(Clone, Debug, PartialEq)]
pub enum Reading {
    Number { value: f64, unit: String },
    Text { value: String },
}

/// What a reading must be, and the document or source file that says so.
#[derive(Clone, Debug, PartialEq)]
pub struct Limit {
    pub bound: Bound,
    pub source: String,
}

/// The two kinds of limit.
#[derive(Clone, Debug, PartialEq)]
pub enum Bound {
    /// From `min` to `max`, both included; an open end is left out.
    Range {
        min: Option<f64>,
        max: Option<f64>,
    },
    Expected {
        expected: String,
    },
}

impl Bound {
    fn holds(&self, reading: &Reading) -> bool {
        match (self, reading) {
            (Bound::Range { min, max }, Reading::Number { value, .. }) => {
                min.is_none_or(|m| *value >= m) && max.is_none_or(|m| *value <= m)
            }
            (Bound::Expected { expected }, Reading::Text { value }) => value == expected,
            _ => false,
        }
    }
}

/// One value of a check.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "FileValue", into = "FileValue")]
pub struct Value {
    pub name: String,
    pub reading: Reading,
    pub limit: Option<Limit>,
    pub verdict: Verdict,
}

/// A [Value] in the file: `number` with its `unit`, or `text`. Plain fields, since serde reads a number in a flattened
/// or untagged type only without serde_json's `arbitrary_precision`, which any crate of the build can turn on.
#[derive(Serialize, Deserialize)]
struct FileValue {
    name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    number: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    unit: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    limit: Option<FileLimit>,
    verdict: Verdict,
}

/// A [Limit] in the file: `expected` for a text, else `min` and `max`.
#[derive(Serialize, Deserialize)]
struct FileLimit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    expected: Option<String>,
    source: String,
}

impl From<Value> for FileValue {
    fn from(v: Value) -> Self {
        let (number, unit, text) = match v.reading {
            Reading::Number { value, unit } => (Some(value), Some(unit), None),
            Reading::Text { value } => (None, None, Some(value)),
        };
        let limit = v.limit.map(|l| {
            let (min, max, expected) = match l.bound {
                Bound::Range { min, max } => (min, max, None),
                Bound::Expected { expected } => (None, None, Some(expected)),
            };
            FileLimit {
                min,
                max,
                expected,
                source: l.source,
            }
        });
        FileValue {
            name: v.name,
            number,
            unit,
            text,
            limit,
            verdict: v.verdict,
        }
    }
}

impl TryFrom<FileValue> for Value {
    type Error = String;

    fn try_from(v: FileValue) -> Result<Self, String> {
        let reading = match (v.number, v.text) {
            (Some(value), None) => Reading::Number {
                value,
                unit: v.unit.unwrap_or_default(),
            },
            (None, Some(value)) => Reading::Text { value },
            _ => return Err(format!("{}: neither a number nor a text", v.name)),
        };
        let limit = v.limit.map(|l| Limit {
            bound: match l.expected {
                Some(expected) => Bound::Expected { expected },
                None => Bound::Range {
                    min: l.min,
                    max: l.max,
                },
            },
            source: l.source,
        });
        Ok(Value {
            name: v.name,
            reading,
            limit,
            verdict: v.verdict,
        })
    }
}

impl Value {
    pub fn new(name: &str, reading: Reading, limit: Option<Limit>) -> Self {
        let verdict = match &limit {
            None => Verdict::Measured,
            Some(l) if l.bound.holds(&reading) => Verdict::Pass,
            Some(_) => Verdict::Fail,
        };
        Value {
            name: name.to_owned(),
            reading,
            limit,
            verdict,
        }
    }

    /// `vdda 3.300 V (3.135 to 3.465 V)`
    pub(crate) fn text(&self) -> String {
        let unit = match &self.reading {
            Reading::Number { unit, .. } if !unit.is_empty() => format!(" {unit}"),
            _ => String::new(),
        };
        let read = match &self.reading {
            Reading::Number { value, unit: u } if u == "°C" => {
                format!("about {}{unit}", number(*value))
            }
            Reading::Number { value, .. } => format!("{}{unit}", number(*value)),
            Reading::Text { value } => value.clone(),
        };
        let limit = match self.limit.as_ref().map(|l| &l.bound) {
            None => String::new(),
            Some(Bound::Range { min, max }) => match (min, max) {
                (Some(a), Some(b)) if a == b && self.verdict == Verdict::Fail => {
                    format!(" (expected {}{unit})", number(*a))
                }
                (Some(a), Some(b)) if a == b => String::new(),
                (Some(a), Some(b)) => format!(" ({} to {}{unit})", number(*a), number(*b)),
                (Some(a), None) => format!(" (at least {}{unit})", number(*a)),
                (None, Some(b)) => format!(" (at most {}{unit})", number(*b)),
                (None, None) => String::new(),
            },
            Some(Bound::Expected { expected }) if self.verdict == Verdict::Fail => {
                format!(" (expected {expected})")
            }
            Some(Bound::Expected { .. }) => String::new(),
        };
        format!("{} {read}{limit}", self.name)
    }
}

/// Three decimals, none for a whole number.
fn number(v: f64) -> String {
    // plus zero, also for a small negative number
    let v = (v * 1e3).round() / 1e3 + 0.0;
    if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        format!("{v:.3}")
    }
}

/// One check as it went.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CheckResult {
    /// The check's own id, as `pw-bringup list` shows it.
    pub id: String,
    /// The test of `verify_b153b.md` or the entry of FEATURES.md it belongs to.
    pub covers: String,
    pub verdict: Verdict,
    /// Why it did not run or did not end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// When it started, UTC.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    #[serde(default)]
    pub values: Vec<Value>,
}

impl CheckResult {
    /// The result of a check that has no values yet.
    pub(crate) fn new(id: &str, covers: &str, verdict: Verdict, reason: Option<String>) -> Self {
        CheckResult {
            id: id.to_owned(),
            covers: covers.to_owned(),
            verdict,
            reason,
            started: None,
            seconds: None,
            values: Vec::new(),
        }
    }

    /// The verdict of the values: fail when any is out of its limit, pass when one was within and none out, else
    /// measured.
    pub(crate) fn verdict_of_values(&self) -> Verdict {
        let any = |v| self.values.iter().any(|x| x.verdict == v);
        if any(Verdict::Fail) {
            Verdict::Fail
        } else if any(Verdict::Pass) {
            Verdict::Pass
        } else {
            Verdict::Measured
        }
    }
}

/// The board a run is about, as it answered at the start.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardId {
    pub serial: String,
    pub revision: String,
    /// Name, version, commit and profile: the build id of the firmware.
    pub firmware: String,
}

/// The whole file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Report {
    pub format: u32,
    /// Version and commit of this runner, which is that of the `pw` built with it.
    pub pw_version: String,
    pub setup: Setup,
    pub hands_on: bool,
    pub started: String,
    pub board: BoardId,
    /// How the board was found, which is how it is left.
    pub found: Found,
    /// How exact the die temperatures are, and what they do not cover.
    pub temperature_note: String,
    /// Die temperature at the start, the reference of the thermal stop.
    #[serde(default)]
    pub start_temperature_c: Option<f64>,
    /// Set by a failed safety check: every later step that switches power is left out.
    #[serde(default)]
    pub power_stopped: Option<String>,
    /// What could not be put back as it was found.
    #[serde(default)]
    pub not_restored: Vec<String>,
    /// Every check has its result: nothing is left to go on with.
    pub finished: bool,
    pub checks: Vec<CheckResult>,
}

/// Why a result file cannot be read or written.
#[derive(Debug, thiserror::Error)]
pub enum FileError {
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: io::Error },
    #[error("{path} is not a result file of this version: {source}")]
    Parse {
        path: PathBuf,
        source: serde_json::Error,
    },
}

impl Report {
    /// The report in `path`, `None` when there is no such file.
    pub fn load(path: &Path) -> Result<Option<Report>, FileError> {
        read_file(path)
    }

    /// Writes the file and its summary beside it. Each replaces the old one in one step, so a lost connection or
    /// power leaves the file of the check before.
    pub fn save(&self, path: &Path) -> Result<(), FileError> {
        write_file(path, self)?;
        replace(&summary_path(path), self.summary().as_bytes())
    }

    pub fn result(&self, id: &str) -> Option<&CheckResult> {
        self.checks.iter().find(|c| c.id == id)
    }

    /// Puts `result` in the place of an earlier one of the same check, else at the end.
    pub fn put(&mut self, result: CheckResult) {
        match self.checks.iter_mut().find(|c| c.id == result.id) {
            Some(c) => *c = result,
            None => self.checks.push(result),
        }
    }

    pub fn count(&self, verdict: Verdict) -> usize {
        self.checks.iter().filter(|c| c.verdict == verdict).count()
    }

    /// No check failed, none ended in an error, power was not stopped and the board is as it was found.
    pub fn is_good(&self) -> bool {
        self.finished
            && self.power_stopped.is_none()
            && self.not_restored.is_empty()
            && !self
                .checks
                .iter()
                .any(|c| matches!(c.verdict, Verdict::Fail | Verdict::Error))
    }

    /// The text summary: the board, one line per check with its values, the counts.
    pub fn summary(&self) -> String {
        let mut s = String::new();
        // writing into a String does not fail
        _ = writeln!(
            s,
            "Board {} rev {}, {}\nSetup {}, pw {}, started {}\n",
            self.board.serial,
            self.board.revision,
            self.board.firmware,
            self.setup,
            self.pw_version,
            self.started
        );
        for c in &self.checks {
            _ = writeln!(s, "{:<11} {} [{}]", c.verdict.name(), c.id, c.covers);
            if let Some(reason) = &c.reason {
                _ = writeln!(s, "{:12}{reason}", "");
            }
            for v in &c.values {
                let mark = if v.verdict == Verdict::Fail {
                    "FAIL "
                } else {
                    ""
                };
                _ = writeln!(s, "{:12}{mark}{}", "", v.text());
            }
            if let Some(ask) = super::catalog::find(&c.id).and_then(|k| k.heat_request())
                && c.verdict != Verdict::NotRun
            {
                _ = writeln!(s, "{:12}{ask}", "");
            }
        }
        _ = writeln!(s, "\n{}", self.temperature_note);
        if let Some(why) = &self.power_stopped {
            _ = writeln!(s, "Power steps stopped: {why}");
        }
        for what in &self.not_restored {
            _ = writeln!(s, "Not put back: {what}");
        }
        _ = writeln!(
            s,
            "{} pass, {} fail, {} error, {} measured, {} not run{}",
            self.count(Verdict::Pass),
            self.count(Verdict::Fail),
            self.count(Verdict::Error),
            self.count(Verdict::Measured),
            self.count(Verdict::NotRun),
            if self.finished {
                ""
            } else {
                "; not finished: the same command goes on"
            }
        );
        s
    }
}

/// The summary's file: the result file's name with `.txt`.
pub fn summary_path(path: &Path) -> PathBuf {
    path.with_extension("txt")
}

fn io_error(path: &Path, source: io::Error) -> FileError {
    FileError::Io {
        path: path.to_owned(),
        source,
    }
}

/// The JSON document in `path`, `None` when there is no such file.
pub(crate) fn read_file<T: DeserializeOwned>(path: &Path) -> Result<Option<T>, FileError> {
    let text = match std::fs::read(path) {
        Ok(t) => t,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(source) => return Err(io_error(path, source)),
    };
    serde_json::from_slice(&text)
        .map(Some)
        .map_err(|source| FileError::Parse {
            path: path.to_owned(),
            source,
        })
}

/// Writes `document` as JSON to `path`, in one step as [replace] does.
pub(crate) fn write_file<T: Serialize>(path: &Path, document: &T) -> Result<(), FileError> {
    let mut json = serde_json::to_vec_pretty(document).map_err(|e| io_error(path, e.into()))?;
    json.push(b'\n');
    replace(path, &json)
}

/// Puts `bytes` in the place of the file `path` in one step: a lost connection or power leaves the old one.
pub(crate) fn replace(path: &Path, bytes: &[u8]) -> Result<(), FileError> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".new");
    let new = path.with_file_name(name);
    let write = || {
        let mut f = std::fs::File::create(&new)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        std::fs::rename(&new, path)
    };
    write().map_err(|source| io_error(path, source))
}

/// `2026-12-22T18:20:05Z`
pub fn utc(t: SystemTime) -> String {
    humantime::format_rfc3339_seconds(t).to_string()
}

/// `to - from` in seconds, to the millisecond; 0 when the computer's clock went back.
pub fn seconds_between(from: SystemTime, to: SystemTime) -> f64 {
    let d: Duration = to.duration_since(from).unwrap_or_default();
    d.as_millis() as f64 / 1e3
}
