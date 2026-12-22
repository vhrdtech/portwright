//! The test of one board: the steps in their order, the jig and the board put back between them, everything off at the
//! end whatever happened.

use std::sync::Arc;
use std::time::SystemTime;

use portwright_core::image::FirmwareImage;

use super::catalog::{How, IfFailed, STEPS, Start, Step};
use super::jig::JigInfo;
use super::report::{BoardReport, FORMAT, Outcome, not_tested, open_limits};
use super::steps::Work;
use super::{Cx, Event, Halt, OnEvent, Rig};
use crate::bringup::report::{CheckResult, Verdict, seconds_between, utc};
use crate::bringup::run::Stop;

/// What every board of a batch is tested with.
pub struct Ask {
    pub batch: String,
    pub jig: JigInfo,
    /// The firmware the boards get.
    pub image: Arc<FirmwareImage>,
    /// USB path of the jig's port. Needed when other Portwrights are on the computer.
    pub usb_port: Option<String>,
    pub pw_version: String,
}

/// How a step went, beside its values.
enum Went {
    Done,
    /// The board did not start again before the step.
    NoStart(String),
    Board(String),
    Bench(String),
    Stopped,
}

struct Runner<'a> {
    cx: Cx,
    stop: &'a mut Stop,
    /// The board has to be started anew before the next step that needs it.
    needs_fresh: bool,
    /// Why the steps that are left do not run.
    ended: Option<String>,
    has_jig_fault: bool,
    is_stopped: bool,
}

/// Tests the board in the jig. Ends early when `stop` is ready, with [Outcome::Stopped]; `stop` is not to be used
/// again then.
pub async fn test_board(
    rig: Arc<dyn Rig>,
    ask: &Ask,
    on_event: OnEvent,
    stop: &mut Stop,
) -> BoardReport {
    let started = rig.site().now();
    let mut runner = Runner {
        cx: Cx {
            rig,
            image: ask.image.clone(),
            usb_port: ask.usb_port.clone(),
            dongle: None,
            at_start: None,
            serial: None,
            firmware: None,
            values: Vec::new(),
            on_event,
        },
        stop,
        needs_fresh: true,
        ended: None,
        has_jig_fault: false,
        is_stopped: false,
    };
    let mut steps = Vec::with_capacity(STEPS.len());
    for step in STEPS {
        steps.push(runner.step(step).await);
    }
    let not_switched_off = match runner.cx.power_down().await {
        Ok(()) => None,
        Err(Halt::Bench(why) | Halt::Board(why)) => Some(why),
    };
    let has_failed = steps.iter().any(|s| s.verdict == Verdict::Fail);
    let outcome = if runner.is_stopped {
        Outcome::Stopped
    } else if runner.has_jig_fault {
        Outcome::JigFault
    } else if has_failed {
        Outcome::Fail
    } else if not_switched_off.is_some() {
        Outcome::JigFault
    } else {
        Outcome::Pass
    };
    BoardReport {
        format: FORMAT,
        pw_version: ask.pw_version.clone(),
        batch: ask.batch.clone(),
        jig: ask.jig.clone(),
        serial: runner.cx.serial.take(),
        firmware: runner.cx.firmware.take(),
        started: utc(started),
        seconds: seconds_between(started, runner.cx.rig.site().now()),
        outcome,
        not_switched_off,
        steps,
        not_tested: not_tested(),
        open_limits: open_limits(),
    }
}

impl Runner<'_> {
    /// Carries `step` out, unless it has to wait or the test has ended.
    async fn step(&mut self, step: &'static Step) -> CheckResult {
        let not_run = |why| CheckResult::new(step.id, step.covers, Verdict::NotRun, Some(why));
        let f = match step.how {
            How::WaitsFor(what) => return not_run(format!("waits for {what}")),
            How::Run(f) => f,
        };
        if let Some(why) = &self.ended {
            return not_run(why.clone());
        }
        let started = self.cx.rig.site().now();
        (self.cx.on_event)(Event::Start(step));
        let went = self.carry_out(step, f).await;
        let result = self.finish(step, went, started).await;
        (self.cx.on_event)(Event::End(step, &result));
        result
    }

    async fn carry_out(
        &mut self,
        step: &'static Step,
        f: for<'c> fn(&'c mut Cx) -> Work<'c>,
    ) -> Went {
        let needs_fresh = std::mem::take(&mut self.needs_fresh);
        let cx = &mut self.cx;
        let work = async move {
            let ready = match step.start {
                Start::Off => cx.power_down().await,
                Start::On if needs_fresh || cx.dongle.is_none() => cx.power_up().await,
                Start::On => Ok(()),
            };
            match ready {
                Ok(()) => {}
                Err(Halt::Board(why)) => return Went::NoStart(why),
                Err(Halt::Bench(why)) => return Went::Bench(why),
            }
            match f(cx).await {
                Ok(()) => Went::Done,
                Err(Halt::Board(why)) => Went::Board(why),
                Err(Halt::Bench(why)) => Went::Bench(why),
            }
        };
        if step.whole {
            return work.await;
        }
        tokio::select! {
            biased;
            () = &mut *self.stop => {
                self.is_stopped = true;
                Went::Stopped
            }
            went = work => went,
        }
    }

    /// Turns what happened into the step's result, and makes the jig and the board ready for the next step or ends
    /// the test.
    async fn finish(&mut self, step: &Step, went: Went, started: SystemTime) -> CheckResult {
        let mut result = CheckResult::new(step.id, step.covers, Verdict::Pass, None);
        result.values = std::mem::take(&mut self.cx.values);
        (result.verdict, result.reason) = match went {
            Went::Done => (result.verdict_of_values(), None),
            Went::NoStart(why) => {
                self.end(step);
                let why = format!("the board does not start again: {why}");
                (Verdict::Fail, Some(why))
            }
            Went::Board(why) => {
                self.needs_fresh = true;
                (Verdict::Fail, Some(why))
            }
            Went::Bench(why) => {
                self.has_jig_fault = true;
                self.end(step);
                (Verdict::Error, Some(why))
            }
            Went::Stopped => {
                let why = "the test was stopped".to_owned();
                self.ended = Some(why.clone());
                (Verdict::Interrupted, Some(why))
            }
        };
        if result.verdict == Verdict::Fail && step.if_failed != IfFailed::GoOn {
            self.end(step);
        }
        let back = if self.ended.is_some() || self.needs_fresh {
            // at once: a board that failed gets no more power than it must
            self.cx.power_down().await
        } else {
            self.put_back().await
        };
        match back {
            Ok(()) => {}
            Err(Halt::Board(why)) => {
                self.needs_fresh = true;
                result.verdict = Verdict::Fail;
                result.reason = Some(format!("not back as before the step: {why}"));
            }
            // whether everything is off is asked again at the end of the test
            Err(Halt::Bench(why)) if self.ended.is_none() => {
                self.has_jig_fault = true;
                self.end(step);
                if result.verdict != Verdict::Fail {
                    result.verdict = Verdict::Error;
                    result.reason = Some(why);
                }
            }
            Err(Halt::Bench(_)) => {}
        }
        let now = self.cx.rig.site().now();
        result.started = Some(utc(started));
        result.seconds = Some(seconds_between(started, now));
        result
    }

    fn end(&mut self, step: &Step) {
        self.ended = Some(format!("the test ended at {}", step.id));
    }

    /// The jig lets go of the board, and the board's outputs are as after its start.
    async fn put_back(&mut self) -> Result<(), Halt> {
        self.cx.jig().release().await?;
        let (Some(found), Some(d)) = (&self.cx.at_start, &self.cx.dongle) else {
            return Ok(());
        };
        let failed = found.put_back(d).await;
        if failed.is_empty() {
            Ok(())
        } else {
            Err(Halt::Board(failed.join("; ")))
        }
    }
}
