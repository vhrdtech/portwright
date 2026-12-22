//! The result files: one per board, by serial number, and one per batch. JSON, each with a text summary beside it.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::catalog::{STEPS, Step, find};
use super::jig::JigInfo;
use crate::bringup::report::{
    CheckResult, FileError, Verdict, read_file, replace, summary_path, write_file,
};

/// Version of both files' layout, counted up when a reader has to change.
pub const FORMAT: u32 = 1;

/// How a board's test ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Every step this version has was carried out, and none failed.
    Pass,
    Fail,
    /// The jig or its computer failed: nothing is known about the board, it is tested again.
    JigFault,
    /// The person stopped the test.
    Stopped,
}

impl Outcome {
    pub const fn name(self) -> &'static str {
        match self {
            Outcome::Pass => "PASS",
            Outcome::Fail => "FAIL",
            Outcome::JigFault => "JIG FAULT",
            Outcome::Stopped => "STOPPED",
        }
    }
}

/// A test, or a part of one, that this version cannot carry out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotTested {
    /// The step's id.
    pub id: String,
    pub what: String,
    pub waits_for: String,
}

/// One board.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BoardReport {
    pub format: u32,
    pub pw_version: String,
    pub batch: String,
    pub jig: JigInfo,
    /// `None` when the board failed before it showed up on USB.
    pub serial: Option<String>,
    pub firmware: Option<String>,
    /// UTC.
    pub started: String,
    pub seconds: f64,
    pub outcome: Outcome,
    /// The jig could not switch everything off at the end.
    pub not_switched_off: Option<String>,
    pub steps: Vec<CheckResult>,
    pub not_tested: Vec<NotTested>,
    /// Limits nobody has decided yet: their values are measured only.
    pub open_limits: Vec<OpenLimit>,
}

/// A limit nobody has decided.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenLimit {
    /// The step's id.
    pub id: String,
    pub what: String,
}

/// Everything this version leaves out.
pub fn not_tested() -> Vec<NotTested> {
    let whole = STEPS.iter().filter_map(|s| {
        s.waits_for().map(|why| NotTested {
            id: s.id.to_owned(),
            what: s.what.to_owned(),
            waits_for: why.to_owned(),
        })
    });
    let parts = STEPS.iter().flat_map(|s| {
        s.left_out.iter().map(|part| NotTested {
            id: s.id.to_owned(),
            what: part.what.to_owned(),
            waits_for: part.waits_for.to_owned(),
        })
    });
    whole.chain(parts).collect()
}

/// Every limit that is still to be decided.
pub fn open_limits() -> Vec<OpenLimit> {
    let of = |s: &'static Step| {
        s.open.iter().map(|what| OpenLimit {
            id: s.id.to_owned(),
            what: (*what).to_owned(),
        })
    };
    STEPS.iter().flat_map(of).collect()
}

impl BoardReport {
    pub fn load(path: &Path) -> Result<Option<BoardReport>, FileError> {
        read_file(path)
    }

    /// Writes the file and its summary beside it.
    pub fn save(&self, path: &Path) -> Result<(), FileError> {
        write_file(path, self)?;
        replace(&summary_path(path), self.summary().as_bytes())
    }

    pub fn step(&self, id: &str) -> Option<&CheckResult> {
        self.steps.iter().find(|s| s.id == id)
    }

    /// The steps that failed, or could not be carried out, in the order they ran.
    pub fn bad(&self) -> impl Iterator<Item = &CheckResult> {
        self.steps
            .iter()
            .filter(|s| matches!(s.verdict, Verdict::Fail | Verdict::Error))
    }

    /// The text summary, for whoever repairs the board.
    pub fn summary(&self) -> String {
        let mut s = String::new();
        // writing into a String does not fail
        _ = writeln!(
            s,
            "{} Board {}, batch {}\nFirmware {}, jig {} {}{}, pw {}, started {}, {:.0} s\n",
            self.outcome.name(),
            self.serial.as_deref().unwrap_or("without a serial number"),
            self.batch,
            self.firmware.as_deref().unwrap_or("none"),
            self.jig.name,
            self.jig.serial,
            if self.jig.is_simulated {
                " (SIMULATED, not a test of a board)"
            } else {
                ""
            },
            self.pw_version,
            self.started,
            self.seconds,
        );
        for r in &self.steps {
            _ = writeln!(s, "{:<11} {} [{}]", r.verdict.name(), r.id, r.covers);
            if let Some(reason) = &r.reason {
                _ = writeln!(s, "{:12}{reason}", "");
            }
            for v in &r.values {
                let mark = if v.verdict == Verdict::Fail {
                    "FAIL "
                } else {
                    ""
                };
                _ = writeln!(s, "{:12}{mark}{}", "", v.text());
            }
        }
        if let Some(why) = &self.not_switched_off {
            _ = writeln!(s, "\nNOT SWITCHED OFF: {why}");
        }
        _ = writeln!(s, "\nNot tested by this version:");
        for n in &self.not_tested {
            _ = writeln!(s, "  {}: {}; waits for {}", n.id, n.what, n.waits_for);
        }
        _ = writeln!(s, "\nMeasured without a decided limit:");
        for o in &self.open_limits {
            _ = writeln!(s, "  {}: {}", o.id, o.what);
        }
        s
    }
}

/// One board in the batch's file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatchLine {
    pub serial: Option<String>,
    pub outcome: Outcome,
    /// Ids of the steps that failed.
    pub failed: Vec<String>,
    pub seconds: f64,
    /// Name of the board's result file, in the batch's folder.
    pub file: String,
}

/// One batch, written again after every board.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BatchReport {
    pub format: u32,
    pub pw_version: String,
    pub name: String,
    pub jig: JigInfo,
    /// UTC.
    pub started: String,
    /// In the order they were tested; a board that was tested again is there again.
    pub boards: Vec<BatchLine>,
    pub not_tested: Vec<NotTested>,
}

impl BatchReport {
    pub fn load(path: &Path) -> Result<Option<BatchReport>, FileError> {
        read_file(path)
    }

    pub fn save(&self, path: &Path) -> Result<(), FileError> {
        write_file(path, self)?;
        replace(&summary_path(path), self.summary().as_bytes())
    }

    /// The last test of every board, by serial number. A board that never showed one counts each time.
    fn last_tests(&self) -> Vec<&BatchLine> {
        let is_last = |(n, line): &(usize, &BatchLine)| {
            line.serial.is_none() || self.boards[n + 1..].iter().all(|b| b.serial != line.serial)
        };
        let numbered = self.boards.iter().enumerate();
        numbered.filter(is_last).map(|(_, line)| line).collect()
    }

    /// How many boards ended with `outcome`, by the last test of each.
    pub fn count(&self, outcome: Outcome) -> usize {
        let last = self.last_tests();
        last.iter().filter(|b| b.outcome == outcome).count()
    }

    /// How often the jig's connectors were mated in this batch: once per test.
    pub fn matings(&self) -> usize {
        self.boards.len()
    }

    /// The steps that failed in the last test of a board, with how many boards, the most frequent first.
    pub fn failures(&self) -> Vec<(&str, usize)> {
        let mut found: Vec<(&str, usize)> = vec![];
        for id in self.last_tests().iter().flat_map(|b| &b.failed) {
            match found.iter_mut().find(|(known, _)| *known == id.as_str()) {
                Some((_, n)) => *n += 1,
                None => found.push((id.as_str(), 1)),
            }
        }
        // stable: steps with the same count stay in the order they came up
        found.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
        found
    }

    pub fn summary(&self) -> String {
        let mut s = String::new();
        // writing into a String does not fail
        _ = writeln!(
            s,
            "Batch {}{}\nStarted {}, jig {} {}, pw {}\n",
            self.name,
            if self.jig.is_simulated {
                " (SIMULATED, not a test of boards)"
            } else {
                ""
            },
            self.started,
            self.jig.name,
            self.jig.serial,
            self.pw_version,
        );
        for o in [
            Outcome::Pass,
            Outcome::Fail,
            Outcome::JigFault,
            Outcome::Stopped,
        ] {
            _ = writeln!(s, "{:<10} {}", o.name(), self.count(o));
        }
        _ = writeln!(s, "{:<10} {}", "Tests", self.matings());
        let seconds: f64 = self.boards.iter().map(|b| b.seconds).sum();
        if !self.boards.is_empty() {
            let mean = seconds / self.boards.len() as f64;
            _ = writeln!(s, "{:<10} {mean:.0} s", "Per test");
        }
        let failures = self.failures();
        if !failures.is_empty() {
            _ = writeln!(s, "\nFailed steps, by boards:");
        }
        for (id, boards) in failures {
            let title = find(id).map_or("", |step| step.title);
            _ = writeln!(s, "  {boards:>4}  {id} {title}");
        }
        _ = writeln!(s, "\nTests:");
        for b in &self.boards {
            let serial = b.serial.as_deref().unwrap_or("no serial number");
            _ = write!(s, "  {:<9} {serial} {:.0} s", b.outcome.name(), b.seconds);
            if !b.failed.is_empty() {
                _ = write!(s, " {}", b.failed.join(", "));
            }
            _ = writeln!(s, " {}", b.file);
        }
        _ = writeln!(s, "\nNot tested by this version:");
        for n in &self.not_tested {
            _ = writeln!(s, "  {}: {}; waits for {}", n.id, n.what, n.waits_for);
        }
        s
    }
}

/// The first free name for a board's result file in `dir`: `SERIAL.json`, then `SERIAL-2.json` for its second test.
/// Nothing is overwritten.
pub fn board_file(dir: &Path, serial: Option<&str>) -> PathBuf {
    // the serial number comes from the board: nothing of it may lead out of the folder
    let plain = |s: &str| {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .collect::<String>()
    };
    let name = serial.map(plain).filter(|s| !s.is_empty());
    let name = name.as_deref().unwrap_or("no-serial");
    let first = dir.join(format!("{name}.json"));
    let more = (2u32..).map(|n| dir.join(format!("{name}-{n}.json")));
    std::iter::once(first)
        .chain(more)
        .find(|path| !path.exists())
        .expect("four billion result files do not fit a folder")
}
