//! One board after another: the lever closes, the board is tested, its result is on disk before it is shown, the lever
//! opens for the next one. The batch's own file is written again after every board, so that a batch goes on after a
//! stop of any kind.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use portwright_core::image::FirmwareImage;

use super::jig::{JigError, JigInfo};
use super::operator::View;
use super::report::{BatchLine, BatchReport, FORMAT, Outcome, board_file, not_tested};
use super::run::{self, Ask};
use super::{LOOK_EVERY, Rig};
use crate::bringup::report::{FileError, utc};
use crate::bringup::run::Stop;

/// Name of the batch's own file in its folder.
pub const BATCH_FILE: &str = "batch.json";

/// What a batch is asked for.
pub struct BatchAsk {
    pub name: String,
    /// Folder of the result files; one with the same batch in it is gone on with.
    pub dir: PathBuf,
    /// How many boards to test before the end, `None` to go on until the stop.
    pub boards: Option<usize>,
    /// The firmware the boards get.
    pub image: Arc<FirmwareImage>,
    /// USB path of the jig's port. Needed when other Portwrights are on the computer.
    pub usb_port: Option<String>,
    pub pw_version: String,
}

/// Why a batch ended before its end.
#[derive(Debug, thiserror::Error)]
pub enum BatchError {
    #[error(transparent)]
    File(#[from] FileError),
    #[error(transparent)]
    Jig(#[from] JigError),
    #[error("{path} belongs to {what}: take another folder with --out")]
    Other { path: PathBuf, what: String },
    #[error("the jig did not switch everything off: {0}")]
    NotOff(String),
}

/// Tests boards until `stop` is ready or [BatchAsk::boards] are done. What is on disk and in the answer covers the
/// earlier runs of the same batch too.
pub async fn run_batch(
    rig: Arc<dyn Rig>,
    ask: &BatchAsk,
    view: &View,
    stop: &mut Stop,
) -> Result<BatchReport, BatchError> {
    let jig = rig.jig().info().await?;
    let path = ask.dir.join(BATCH_FILE);
    let mut batch = open_batch(&*rig, ask, jig.clone(), &path)?;
    // the file is there before the first board, so that a folder nobody can write to is found now
    batch.save(&path)?;
    // before a hand goes into the jig
    let off = rig.jig().all_off().await;
    off.map_err(|e| BatchError::NotOff(e.to_string()))?;
    let board = Ask {
        batch: ask.name.clone(),
        jig,
        image: ask.image.clone(),
        usb_port: ask.usb_port.clone(),
        pw_version: ask.pw_version.clone(),
    };
    let mut tested = 0;
    while ask.boards.is_none_or(|n| tested < n) {
        view.insert_board();
        if !lever(&*rig, true, stop).await? {
            break;
        }
        let report = run::test_board(rig.clone(), &board, view.events(), stop).await;
        let file = board_file(&ask.dir, report.serial.as_deref());
        report.save(&file)?;
        let name = file.file_name().unwrap_or(file.as_os_str());
        batch.boards.push(BatchLine {
            serial: report.serial.clone(),
            outcome: report.outcome,
            failed: report.bad().map(|s| s.id.clone()).collect(),
            seconds: report.seconds,
            file: name.to_string_lossy().into_owned(),
        });
        batch.save(&path)?;
        tested += 1;
        view.result(&report, &batch);
        view.sound(report.outcome, rig.site()).await;
        if let Some(why) = report.not_switched_off {
            return Err(BatchError::NotOff(why));
        }
        if report.outcome == Outcome::Stopped || ask.boards == Some(tested) {
            break;
        }
        view.take_board_out();
        if !lever(&*rig, false, stop).await? {
            break;
        }
    }
    Ok(batch)
}

/// The batch as it is on disk, or a new one.
fn open_batch(
    rig: &dyn Rig,
    ask: &BatchAsk,
    jig: JigInfo,
    path: &Path,
) -> Result<BatchReport, BatchError> {
    let Some(found) = BatchReport::load(path)? else {
        return Ok(BatchReport {
            format: FORMAT,
            pw_version: ask.pw_version.clone(),
            name: ask.name.clone(),
            jig,
            started: utc(rig.site().now()),
            boards: vec![],
            not_tested: not_tested(),
        });
    };
    let what = if found.format != FORMAT {
        format!("another version of this program (format {})", found.format)
    } else if found.name != ask.name {
        format!("batch {}", found.name)
    } else if (&found.jig.serial, found.jig.is_simulated) != (&jig.serial, jig.is_simulated) {
        format!("jig {} {}", found.jig.name, found.jig.serial)
    } else {
        return Ok(found);
    };
    let path = path.to_owned();
    Err(BatchError::Other { path, what })
}

/// Waits until the lever is closed, or open. `false` when the stop came first.
async fn lever(rig: &dyn Rig, is_closed: bool, stop: &mut Stop) -> Result<bool, JigError> {
    let moved = async {
        while rig.jig().is_lever_closed().await? != is_closed {
            rig.site().wait(LOOK_EVERY).await;
        }
        Ok::<bool, JigError>(true)
    };
    tokio::select! {
        biased;
        () = &mut *stop => Ok(false),
        went = moved => went,
    }
}
