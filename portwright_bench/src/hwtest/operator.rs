//! What the person at the jig sees and hears: one line per step, a big PASS or FAIL, and what to do with the board. No
//! keys, no measured values: those are in the result files.

use std::io::{self, Write};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use super::catalog::{IfFailed, STEPS, Step, find};
use super::report::{BatchReport, BoardReport, Outcome};
use super::{Event, OnEvent};
use crate::bringup::report::Verdict;
use crate::bringup::site::Site;

/// How a terminal is written to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Style {
    pub has_colour: bool,
    pub has_sound: bool,
}

/// The person's view, a cheap handle on one terminal. A terminal that is gone is no error: the test goes on to switch
/// the board off.
#[derive(Clone)]
pub struct View {
    to: Arc<Mutex<Box<dyn Write + Send>>>,
    style: Style,
}

const PASS: [&str; 5] = [
    "######    ####    ######  ######",
    "##   ##  ##  ##  ##      ##",
    "######   ######   #####   #####",
    "##       ##  ##       ##      ##",
    "##       ##  ##  ######  ######",
];
const FAIL: [&str; 5] = [
    "#######   ####   ######  ##",
    "##       ##  ##    ##    ##",
    "#####    ######    ##    ##",
    "##       ##  ##    ##    ##",
    "##       ##  ##  ######  #######",
];

const GREEN: &str = "\x1b[1;32m";
const RED: &str = "\x1b[1;31m";
const YELLOW: &str = "\x1b[1;33m";
const PLAIN: &str = "\x1b[0m";

/// The steps a run carries out.
fn runnable() -> impl Iterator<Item = &'static Step> {
    STEPS.iter().filter(|s| s.waits_for().is_none())
}

const fn step_result(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Pass | Verdict::Measured => "ok",
        Verdict::Fail => "FAILED",
        Verdict::Error => "JIG FAULT",
        Verdict::Interrupted => "stopped",
        Verdict::NotRun => "not run",
    }
}

/// What the person does with a board that did not pass.
fn advice(report: &BoardReport) -> &'static str {
    let is_unsafe = report.bad().any(|s| {
        s.verdict == Verdict::Fail && find(&s.id).is_some_and(|s| s.if_failed == IfFailed::Unsafe)
    });
    match report.outcome {
        Outcome::Pass => "Put the board with the GOOD boards.",
        Outcome::Fail if is_unsafe => {
            "Put the board with the FAILED boards.\nDANGER: do not connect it to a computer or to anything else."
        }
        Outcome::Fail => "Put the board with the FAILED boards.",
        Outcome::JigFault => {
            "The test jig has a fault. The board is NOT tested.\n\
             Test the board again. If this comes again, call the person responsible for the jig."
        }
        Outcome::Stopped => "The test was stopped. The board is NOT tested.\nTest the board again.",
    }
}

impl View {
    pub fn new(to: Box<dyn Write + Send>, style: Style) -> Self {
        View {
            to: Arc::new(Mutex::new(to)),
            style,
        }
    }

    fn to(&self) -> MutexGuard<'_, Box<dyn Write + Send>> {
        // Poison is ignored: a half written line is no reason to stop
        self.to.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Writes `text` as it is and shows it at once.
    fn show(&self, text: &str) {
        let mut to = self.to();
        _ = to.write_all(text.as_bytes()).and_then(|()| to.flush());
    }

    fn coloured(&self, colour: &str, text: &str) -> String {
        if self.style.has_colour {
            format!("{colour}{text}{PLAIN}")
        } else {
            text.to_owned()
        }
    }

    pub(super) fn insert_board(&self) {
        self.show("\nPut the next board into the jig and close the lever.\n");
    }

    pub(super) fn take_board_out(&self) {
        self.show("Open the lever and take the board out.\n");
    }

    /// A line per step of one board, for [super::run::test_board].
    pub(super) fn events(&self) -> OnEvent {
        let view = self.clone();
        let steps = runnable().count();
        let mut n = 0;
        view.show("\nTesting. Keep the lever closed.\n");
        Box::new(move |event| match event {
            Event::Start(step) => {
                n += 1;
                view.show(&format!("{n:>3} of {steps}  {} ... ", step.title));
            }
            Event::Value(_) => {}
            Event::End(_, result) => {
                let word = step_result(result.verdict);
                let word = match result.verdict {
                    Verdict::Fail | Verdict::Error => view.coloured(RED, word),
                    _ => word.to_owned(),
                };
                view.show(&format!("{word}\n"));
            }
        })
    }

    /// The end of a board's test, and where the batch stands.
    pub(super) fn result(&self, report: &BoardReport, batch: &BatchReport) {
        let mut s = String::from("\n");
        let (colour, big) = match report.outcome {
            Outcome::Pass => (GREEN, PASS.join("\n")),
            Outcome::Fail => (RED, FAIL.join("\n")),
            Outcome::JigFault | Outcome::Stopped => {
                (YELLOW, format!("*** {} ***", report.outcome.name()))
            }
        };
        s += &self.coloured(colour, &big);
        s += "\n\n";
        if report.jig.is_simulated {
            s += "SIMULATED: no board was tested.\n";
        }
        let serial = report.serial.as_deref();
        s += &format!("Board {}\n", serial.unwrap_or("without a serial number"));
        for bad in report.bad() {
            let title = find(&bad.id).map_or("", |step| step.title);
            s += &format!("{}: {title} ({})\n", step_result(bad.verdict), bad.id);
        }
        if report.not_switched_off.is_some() {
            let what = "DANGER: the jig did not switch off. Take its power away before you open the lever.\n\
                        Call the person responsible for the jig.";
            s += &self.coloured(RED, what);
            s += "\n";
        }
        s += advice(report);
        s += "\n";
        if report.outcome == Outcome::Pass && !report.not_tested.is_empty() {
            s += "Some tests do not exist yet: the result file lists them.\n";
        }
        s += &format!(
            "Batch {}: {} passed, {} failed\n",
            batch.name,
            batch.count(Outcome::Pass),
            batch.count(Outcome::Fail)
        );
        self.show(&s);
    }

    /// One beep for a good board, three for any other.
    pub(super) async fn sound(&self, outcome: Outcome, site: &dyn Site) {
        /// Long enough to hear three beeps and not one.
        const PAUSE: Duration = Duration::from_millis(400);
        if !self.style.has_sound {
            return;
        }
        self.show("\x07");
        if outcome != Outcome::Pass {
            for _ in 0..2 {
                site.wait(PAUSE).await;
                self.show("\x07");
            }
        }
    }
}

impl Style {
    /// For the terminal on standard error: colour unless `NO_COLOR` is set, both only on a terminal.
    pub fn of_stderr(is_quiet: bool) -> Self {
        let is_terminal = io::IsTerminal::is_terminal(&io::stderr());
        let is_plain = std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty())
            || std::env::var_os("TERM").is_some_and(|v| v == "dumb");
        Style {
            has_colour: is_terminal && !is_plain,
            has_sound: is_terminal && !is_quiet,
        }
    }
}
