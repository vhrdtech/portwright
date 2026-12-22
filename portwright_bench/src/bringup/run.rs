//! One run: the checks of a setup in the catalogue's order, the safety stops, the board put back, and the result file
//! written before and after every check.

use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use portwright_core::first_flash::Boards;
use portwright_core::image::FirmwareImage;
use portwright_core::lock::{DongleLock, LockOptions};
use portwright_core::{DeviceEntry, Dongle, Error};

use super::catalog::{CHECKS, Check, How, Stage};
use super::report::{
    BoardId, CheckResult, FORMAT, FileError, Report, Verdict, seconds_between, utc,
};
use super::restore::Found;
use super::site::Site;
use super::{Cx, Event, Halt, OnEvent, Setup, TEMPERATURE_NOTE, Which};

/// Ends a run when it is ready: a signal.
pub type Stop = Pin<Box<dyn Future<Output = ()> + Send>>;

/// What a run is asked for.
pub struct Ask {
    pub setup: Setup,
    /// Also the checks whose failure needs a hand at the board.
    pub hands_on: bool,
    /// Firmware for the update check.
    pub image: Option<Arc<FirmwareImage>>,
    /// The result file.
    pub file: PathBuf,
    pub lock: LockOptions,
    pub pw_version: String,
}

/// Why a run did not start or did not come to its end.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    Device(#[from] Error),
    #[error("{0} is finished: name another file with --out")]
    Finished(PathBuf),
    #[error("{file} is of another run ({what} differs): name another file with --out")]
    OtherRun { file: PathBuf, what: &'static str },
    #[error("the board does not answer after `{check}`: {source}")]
    Lost { check: &'static str, source: Error },
}

struct Runner<'a> {
    cx: Cx,
    report: Report,
    ask: &'a Ask,
    stop: Stop,
    stopped: bool,
}

/// Runs the checks of `ask.setup` on the board `entry`, going on from `ask.file` when it holds an unfinished run of
/// it. Answers the report, unfinished when `stop` came first. The board is put back as it was found on every way out
/// on which it still answers.
pub async fn run(
    site: Arc<dyn Site>,
    boards: Boards,
    entry: DeviceEntry,
    ask: &Ask,
    on_event: OnEvent,
    stop: Stop,
) -> Result<Report, RunError> {
    let old = Report::load(&ask.file)?;
    if let Some(old) = &old {
        goes_on(old, &entry, ask)?;
    }
    let _lock = DongleLock::acquire_job(&entry, &ask.lock).await?;
    let first = Dongle::open_entry(entry.clone()).await?;
    let report = match old {
        Some(report) => report,
        None => new_report(&first, site.as_ref(), ask).await?,
    };
    let mut runner = Runner {
        cx: Cx {
            site,
            setup: ask.setup,
            image: ask.image.clone(),
            boards,
            first: Some(first),
            entry,
            second: None,
            values: Vec::new(),
            on_event,
            start_temperature_c: report.start_temperature_c,
            power_stopped: report.power_stopped.clone(),
        },
        report,
        ask,
        stop,
        stopped: false,
    };
    let went = runner.checks().await;
    for which in [Which::Second, Which::First] {
        runner.cx.close(which).await;
    }
    runner.save()?;
    went.map(|()| runner.report)
}

/// Whether `old` is an unfinished run of the same kind on the same board.
fn goes_on(old: &Report, entry: &DeviceEntry, ask: &Ask) -> Result<(), RunError> {
    let other = |what| RunError::OtherRun {
        file: ask.file.clone(),
        what,
    };
    if old.finished {
        return Err(RunError::Finished(ask.file.clone()));
    }
    if old.format != FORMAT {
        return Err(other("the file's format"));
    }
    if old.board.serial != entry.serial {
        return Err(other("the board"));
    }
    if old.setup != ask.setup {
        return Err(other("the setup"));
    }
    if old.hands_on != ask.hands_on {
        return Err(other("--hands-on"));
    }
    Ok(())
}

async fn new_report(d: &Dongle, site: &dyn Site, ask: &Ask) -> Result<Report, Error> {
    let board = d.device().board().await?;
    Ok(Report {
        format: FORMAT,
        pw_version: ask.pw_version.clone(),
        setup: ask.setup,
        hands_on: ask.hands_on,
        started: utc(site.now()),
        board: BoardId {
            serial: d.entry().serial.clone(),
            revision: board.revision.as_str().trim().to_owned(),
            firmware: d.device().firmware_version().await?.to_string(),
        },
        found: Found::read(d).await?,
        temperature_note: TEMPERATURE_NOTE.to_owned(),
        start_temperature_c: None,
        power_stopped: None,
        not_restored: Vec::new(),
        finished: false,
        checks: Vec::new(),
    })
}

impl Runner<'_> {
    fn save(&mut self) -> Result<(), FileError> {
        self.report.start_temperature_c = self.cx.start_temperature_c;
        self.report.power_stopped = self.cx.power_stopped.clone();
        self.report.save(&self.ask.file)
    }

    async fn checks(&mut self) -> Result<(), RunError> {
        // the file is there before anything is switched: a run that is killed is put back by the next one
        self.save()?;
        self.put_back("the start").await?;
        for check in CHECKS.iter().filter(|c| c.is_in(self.ask.setup)) {
            let done = self.report.result(check.id);
            if done.is_some_and(|r| r.verdict != Verdict::Interrupted) {
                continue;
            }
            if let Some(reason) = self.left_out(check) {
                self.report
                    .put(result(check, Verdict::NotRun, Some(reason)));
                self.save()?;
                continue;
            }
            self.one(check).await?;
            if self.stopped {
                return Ok(());
            }
        }
        self.report.finished = true;
        Ok(())
    }

    fn left_out(&self, check: &Check) -> Option<String> {
        check
            .left_out(self.ask.setup, self.ask.hands_on)
            .or_else(|| {
                let why = self.cx.power_stopped.as_ref()?;
                check
                    .feeds(self.ask.setup)
                    .then(|| format!("power steps are stopped: {why}"))
            })
    }

    /// Carries one check out, puts the board back and files the result.
    async fn one(&mut self, check: &'static Check) -> Result<(), RunError> {
        let started = self.cx.site.now();
        let mut result = result(check, Verdict::Interrupted, None);
        result.started = Some(utc(started));
        self.report.put(result.clone());
        self.save()?;
        (self.cx.on_event)(Event::Start(check));

        let went = self.carry_out(check).await;
        let back = if check.stage == Stage::ReadOnly {
            Ok(())
        } else {
            self.put_back(check.id).await
        };
        if check.feeds(self.ask.setup)
            && back.is_ok()
            && let Err(e) = self.cx.read_temperature("die_temperature_after").await
        {
            self.cx
                .stop_power(format!("die temperature after {}: {e}", check.id));
        }

        result.values = std::mem::take(&mut self.cx.values);
        result.seconds = Some(seconds_between(started, self.cx.site.now()));
        (result.verdict, result.reason) = match went {
            None => (Verdict::Interrupted, Some("the run was stopped".to_owned())),
            Some(Ok(())) => (verdict_of(&result), None),
            Some(Err(Halt::NotRun(why))) => (Verdict::NotRun, Some(why)),
            Some(Err(Halt::Error(e))) => (Verdict::Error, Some(e.to_string())),
        };
        self.report.put(result.clone());
        self.save()?;
        (self.cx.on_event)(Event::End(&result));
        back?;
        self.answers(check.id).await
    }

    /// The check itself, `None` when the stop came first.
    async fn carry_out(&mut self, check: &'static Check) -> Option<Result<(), Halt>> {
        let How::Run(f) = check.how else {
            return Some(Err(Halt::NotRun("not runnable".to_owned())));
        };
        let feeds = check.feeds(self.ask.setup);
        let cx = &mut self.cx;
        let work = async move {
            if feeds {
                cx.read_temperature("die_temperature_before").await?;
                if let Some(why) = &cx.power_stopped {
                    return Err(Halt::NotRun(format!("power steps are stopped: {why}")));
                }
            }
            f(cx).await
        };
        if check.whole {
            return Some(work.await);
        }
        tokio::select! {
            biased;
            () = &mut self.stop => {
                self.stopped = true;
                None
            }
            went = work => Some(went),
        }
    }

    /// Puts the board back as it was found; what could not be is in the report, and stops power.
    async fn put_back(&mut self, after: &'static str) -> Result<(), RunError> {
        self.cx.close(Which::Second).await;
        self.answers(after).await?;
        let failed = match self.cx.first() {
            Ok(d) => self.report.found.put_back(d).await,
            Err(e) => vec![e.to_string()],
        };
        if !failed.is_empty() {
            self.cx
                .stop_power(format!("the board was not put back after {after}"));
            let lines = failed.into_iter().map(|f| format!("after {after}: {f}"));
            self.report.not_restored.extend(lines);
        }
        Ok(())
    }

    /// Makes sure the first board answers, over a new link when the old one is gone.
    async fn answers(&mut self, after: &'static str) -> Result<(), RunError> {
        if let Ok(d) = self.cx.first()
            && d.device().boot_count().await.is_ok()
        {
            return Ok(());
        }
        self.cx.close(Which::First).await;
        match self.cx.connect(Which::First).await {
            Ok(_) => Ok(()),
            Err(source) => Err(RunError::Lost {
                check: after,
                source,
            }),
        }
    }
}

fn result(check: &Check, verdict: Verdict, reason: Option<String>) -> CheckResult {
    CheckResult {
        id: check.id.to_owned(),
        covers: check.covers.to_owned(),
        verdict,
        reason,
        started: None,
        seconds: None,
        values: Vec::new(),
    }
}

/// Fail when any value is out of its limit, pass when one was within and none out, else measured.
fn verdict_of(r: &CheckResult) -> Verdict {
    let any = |v| r.values.iter().any(|x| x.verdict == v);
    if any(Verdict::Fail) {
        Verdict::Fail
    } else if any(Verdict::Pass) {
        Verdict::Pass
    } else {
        Verdict::Measured
    }
}

/// About how long the checks that run take together.
pub fn takes(setup: Setup, hands_on: bool) -> Duration {
    CHECKS
        .iter()
        .filter(|c| c.is_in(setup) && c.left_out(setup, hands_on).is_none())
        .map(|c| c.takes)
        .sum()
}
