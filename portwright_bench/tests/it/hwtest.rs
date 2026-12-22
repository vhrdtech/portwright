//! `pw-hwtest` on the simulated jig: a good board passes every step and uses every operation of the jig, each step
//! with a limit fails on a bad board, a failed safety step or a stop leaves everything off, and a batch goes on.

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::task::Poll;

use portwright_bench::bringup::report::Verdict;
use portwright_bench::bringup::run::Stop;
use portwright_bench::bringup::site::Mbps;
use portwright_bench::hwtest::batch::{BATCH_FILE, BatchAsk, BatchError, run_batch};
use portwright_bench::hwtest::catalog::{IfFailed, STEPS, find};
use portwright_bench::hwtest::cli::{self, Bench};
use portwright_bench::hwtest::jig::{Connector, Contact, Line, Node, OPERATIONS, PlugPin};
use portwright_bench::hwtest::operator::{Style, View};
use portwright_bench::hwtest::report::{BatchReport, BoardReport, Outcome};
use portwright_bench::hwtest::run::{Ask, test_board};
use portwright_bench::hwtest::sim::{Fault, SimRig};
use portwright_bench::hwtest::{Event, OnEvent, Rig};
use portwright_cli::exit::ExitCode;
use portwright_core::image::FirmwareImage;
use portwright_core::mock::release::mock_firmware_elf;

/// The image the boards get, hashed once: a debug build takes half a second for it.
fn image() -> Arc<FirmwareImage> {
    static IMAGE: LazyLock<Arc<FirmwareImage>> = LazyLock::new(|| {
        let elf = mock_firmware_elf([0, 28, 0]);
        Arc::new(FirmwareImage::from_elf(&elf).expect("an image"))
    });
    IMAGE.clone()
}

fn never() -> Stop {
    Box::pin(std::future::pending())
}

/// The test of one board in `rig`.
async fn test_with(rig: &Arc<SimRig>, on_event: OnEvent, mut stop: Stop) -> BoardReport {
    let ask = Ask {
        batch: "test".to_owned(),
        jig: rig.jig().info().await.expect("the jig answers"),
        image: image(),
        usb_port: None,
        pw_version: "0.0.0 (test)".to_owned(),
    };
    test_board(rig.clone(), &ask, on_event, &mut stop).await
}

async fn test_one(fault: Option<Fault>) -> BoardReport {
    let rig = Arc::new(SimRig::new([fault]));
    test_with(&rig, Box::new(|_| {}), never()).await
}

/// Nothing of the jig is on the board.
async fn assert_all_off(rig: &SimRig) {
    let jig = rig.jig();
    for at in [Connector::Receptacle, Connector::Plug] {
        let reading = jig.supply_reading(at).await.expect("the jig answers");
        assert_eq!((reading.volts, reading.amps), (0.0, 0.0), "{at:?}");
    }
    let rail = jig.volts(Node::Rail3v3).await.expect("the jig answers");
    assert_eq!(rail, 0.0, "the board is off");
}

/// Steps that only measure: their limits hold after the calibration, in MCU-4.
const ONLY_MEASURED: [&str; 2] = ["RCPT-2", "VB-4"];

#[tokio::test]
async fn a_good_board_passes_every_step() {
    let rig = Arc::new(SimRig::new([]));
    let report = test_with(&rig, Box::new(|_| {}), never()).await;
    assert_eq!(report.outcome, Outcome::Pass, "{}", report.summary());
    assert!(
        report.serial.is_some(),
        "the board's serial number is known"
    );
    for step in STEPS {
        let r = report.step(step.id).expect("every step has a result");
        if step.waits_for().is_some() {
            assert_eq!(r.verdict, Verdict::NotRun, "{r:?}");
            assert!(r.reason.is_some(), "{} says what it waits for", step.id);
            continue;
        }
        let has_limit = r.values.iter().any(|v| v.limit.is_some());
        assert_eq!(has_limit, !ONLY_MEASURED.contains(&step.id), "{r:#?}");
        for limit in r.values.iter().filter_map(|v| v.limit.as_ref()) {
            assert!(!limit.source.is_empty(), "{}: {limit:?}", step.id);
        }
    }
    assert_all_off(&rig).await;
}

/// A fault of the board must fail each step of its list.
async fn each_fails(faults: impl IntoIterator<Item = (&'static [&'static str], Fault)>) {
    for (steps, fault) in faults {
        let report = test_one(Some(fault)).await;
        assert_eq!(report.outcome, Outcome::Fail, "{fault:?}");
        for id in steps {
            let r = report.step(id).expect("the step has a result");
            assert_eq!(r.verdict, Verdict::Fail, "{fault:?}: {r:#?}");
        }
    }
}

const A5: Line = Line::Plug(PlugPin::A5);
const B5: Line = Line::Plug(PlugPin::B5);

/// Steps with a limit, and a fault that takes them out of it, by part of the board.
const POWER: &[(&[&str], Fault)] = &[
    (&["PLUG-7"], Fault::OpenContact(Contact("B6"))),
    (&["PWR-1"], Fault::OverLimit),
    (&["PWR-2"], Fault::Node(Node::Rail3v3, 3.0)),
    (&["PWR-3"], Fault::PlugDiodeOpen),
    (&["MCU-1"], Fault::NotOnUsb),
    (&["MCU-2", "UI-2"], Fault::NoButton),
    (
        &["MCU-3", "HUB-3", "HDR-4"],
        Fault::Board(|s| s.faults.switches_stuck = true),
    ),
    (&["UI-1"], Fault::RedLedOff),
    (&["SYS-1", "SBU-2"], Fault::Node(Node::Vio, 1.0)),
];
const USB: &[(&[&str], Fault)] = &[
    (&["HUB-1"], Fault::HubSpeed(Mbps(12))),
    (&["HUB-2"], Fault::EchoLoses(1)),
    (&["HUB-4"], Fault::Node(Node::HubVbusSense, 3.0)),
    (&["HUB-5"], Fault::Node(Node::HubReset, 3.3)),
    (&["RCPT-1"], Fault::ReceptacleCcOpen),
    (&["RCPT-3"], Fault::ProbeSilent),
    (&["RCPT-4", "PLUG-5"], Fault::RestartsOnOvervoltage),
    (&["PLUG-1", "PLUG-2"], Fault::Ohms(A5, Some(10_000.0))),
    (&["PLUG-3"], Fault::Ohms(B5, None)),
    (&["PLUG-4"], Fault::NoContract),
    (
        &["PLUG-6"],
        Fault::Node(Node::Line(Line::Plug(PlugPin::A6)), 1.0),
    ),
];
const SIGNALS: &[(&[&str], Fault)] = &[
    (&["SBU-1"], Fault::Node(Node::ChargePump, 3.0)),
    (&["SBU-3"], Fault::Board(|s| s.faults.sbu_shorted = true)),
    (&["SBU-4", "SBU-6"], Fault::SbuOpen),
    (
        &["SBU-5"],
        Fault::Node(Node::Line(Line::Plug(PlugPin::A8)), 3.0),
    ),
    (&["HDR-1", "HDR-6", "HDR-1-again"], Fault::HeaderOpen),
    (&["HDR-2"], Fault::PulseMa(20.0)),
    (&["HDR-3"], Fault::FeedsBack),
];
const VBUS: &[(&[&str], Fault)] = &[
    (
        &["VB-1", "HDR-5"],
        Fault::Board(|s| s.faults.vbus_trips = true),
    ),
    (&["VB-2"], Fault::InhibitOpen),
    (&["VB-3"], Fault::MeterOneWay),
    (&["VB-6"], Fault::RestartsWhenFed),
    (&["MCU-4"], Fault::MeterGain(1.2)),
];

#[tokio::test]
async fn faults_of_supplies_and_controls_fail_their_steps() {
    each_fails(POWER.iter().copied()).await;
}

#[tokio::test]
async fn faults_of_usb_and_cable_detection_fail_their_steps() {
    each_fails(USB.iter().copied()).await;
}

#[tokio::test]
async fn faults_of_the_signal_lines_fail_their_steps() {
    each_fails(SIGNALS.iter().copied()).await;
}

#[tokio::test]
async fn faults_of_the_vbus_switches_fail_their_steps() {
    each_fails(VBUS.iter().copied()).await;
}

#[test]
fn every_step_with_a_limit_has_a_bad_board() {
    let all = [POWER, USB, SIGNALS, VBUS].concat();
    let covered: BTreeSet<&str> = all
        .iter()
        .flat_map(|(ids, _)| ids.iter().copied())
        .collect();
    let runnable = STEPS.iter().filter(|s| s.waits_for().is_none());
    let expected: BTreeSet<&str> = runnable
        .map(|s| s.id)
        .filter(|id| !ONLY_MEASURED.contains(id))
        .collect();
    assert_eq!(covered, expected);
}

#[tokio::test]
async fn a_failed_safety_step_ends_the_test_with_everything_off() {
    for (id, fault) in [
        ("PLUG-7", Fault::OpenContact(Contact("B2"))),
        ("PWR-1", Fault::OverLimit),
        ("PWR-2", Fault::Node(Node::Rail3v8, 5.0)),
    ] {
        let rig = Arc::new(SimRig::new([Some(fault)]));
        let report = test_with(&rig, Box::new(|_| {}), never()).await;
        assert_eq!(report.outcome, Outcome::Fail, "{id}");
        assert_eq!(find(id).map(|s| s.if_failed), Some(IfFailed::Unsafe));
        let at = report.steps.iter().position(|s| s.id == id);
        let after = &report.steps[at.expect("the step has a result") + 1..];
        assert!(
            after.iter().all(|s| s.verdict == Verdict::NotRun),
            "nothing runs after {id}:\n{}",
            report.summary()
        );
        assert_all_off(&rig).await;
    }
}

#[tokio::test]
async fn a_jig_that_refuses_says_nothing_about_the_board() {
    let report = test_one(Some(Fault::Refuses("swd_idcode"))).await;
    assert_eq!(report.outcome, Outcome::JigFault, "{}", report.summary());
    let r = report.step("RCPT-3").expect("the step has a result");
    assert_eq!(r.verdict, Verdict::Error, "{r:?}");
    assert!(report.steps.iter().all(|s| s.verdict != Verdict::Fail));
}

/// The test of a good board, stopped when `id` starts.
async fn stopped_at(id: &'static str) -> BoardReport {
    let has_come = Arc::new(AtomicBool::new(false));
    let sees = has_come.clone();
    let on_event: OnEvent = Box::new(move |event: Event<'_>| {
        if matches!(event, Event::Start(step) if step.id == id) {
            sees.store(true, Ordering::Relaxed);
        }
    });
    // nothing wakes it: the runner asks for the stop first in every step
    let stop: Stop = Box::pin(std::future::poll_fn(move |_| {
        if has_come.load(Ordering::Relaxed) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }));
    let rig = Arc::new(SimRig::new([]));
    let report = test_with(&rig, on_event, stop).await;
    assert_all_off(&rig).await;
    report
}

#[tokio::test]
async fn a_stop_ends_the_step_and_switches_everything_off() {
    let report = stopped_at("VB-3").await;
    assert_eq!(report.outcome, Outcome::Stopped);
    let r = report.step("VB-3").expect("the step has a result");
    assert_eq!(r.verdict, Verdict::Interrupted, "{r:?}");
}

#[tokio::test]
async fn a_stop_waits_until_the_firmware_is_written() {
    let report = stopped_at("MCU-1").await;
    assert_eq!(report.outcome, Outcome::Stopped);
    let r = report.step("MCU-1").expect("the step has a result");
    assert_eq!(r.verdict, Verdict::Pass, "{r:?}");
}

/// A terminal that keeps what it shows.
#[derive(Clone, Default)]
struct Screen(Arc<Mutex<Vec<u8>>>);

impl Screen {
    fn text(&self) -> String {
        let shown = self.0.lock().expect("no test panicked");
        String::from_utf8(shown.clone()).expect("text")
    }

    fn view(&self) -> View {
        let style = Style {
            has_colour: false,
            has_sound: true,
        };
        View::new(Box::new(self.clone()), style)
    }
}

impl Write for Screen {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .expect("no test panicked")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn batch(name: &str, dir: &Path, boards: usize) -> BatchAsk {
    BatchAsk {
        name: name.to_owned(),
        dir: dir.to_owned(),
        boards: Some(boards),
        image: image(),
        usb_port: None,
        pw_version: "0.0.0 (test)".to_owned(),
    }
}

#[tokio::test]
async fn a_batch_keeps_a_file_per_board_and_is_gone_on_with() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let screen = Screen::default();
    let rig = Arc::new(SimRig::new([None, Some(Fault::HeaderOpen)]));
    let ask = batch("first", dir.path(), 2);
    let done = run_batch(rig.clone(), &ask, &screen.view(), &mut never()).await;
    let done = done.expect("the batch comes to its end");
    assert_eq!(done.count(Outcome::Pass), 1);
    assert_eq!(done.count(Outcome::Fail), 1);
    assert_ne!(done.boards[0].serial, done.boards[1].serial);
    for line in &done.boards {
        let report = BoardReport::load(&dir.path().join(&line.file)).expect("the file reads");
        let report = report.expect("every board has a file");
        assert_eq!(
            (report.outcome, &report.serial),
            (line.outcome, &line.serial)
        );
    }
    assert_eq!(done.failures()[0], ("HDR-1", 1));

    let names: BTreeSet<&str> = OPERATIONS.iter().map(|o| o.name).collect();
    assert_eq!(rig.used(), names, "the runs use every operation listed");

    // the first board again, from a new start of the program
    let rig = Arc::new(SimRig::new([]));
    let ask = batch("first", dir.path(), 1);
    let again = run_batch(rig, &ask, &screen.view(), &mut never()).await;
    let again = again.expect("the batch goes on");
    assert_eq!(again.matings(), 3);
    assert_eq!(again.count(Outcome::Pass), 1, "one board, tested twice");
    assert_ne!(again.boards[0].file, again.boards[2].file);
    let on_disk = BatchReport::load(&dir.path().join(BATCH_FILE)).expect("the file reads");
    assert_eq!(on_disk, Some(again));
}

#[tokio::test]
async fn a_folder_of_another_batch_is_left_alone() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let view = Screen::default().view();
    let first = batch("first", dir.path(), 0);
    let went = run_batch(Arc::new(SimRig::new([])), &first, &view, &mut never()).await;
    went.expect("an empty batch");
    let other = batch("other", dir.path(), 1);
    let went = run_batch(Arc::new(SimRig::new([])), &other, &view, &mut never()).await;
    assert!(matches!(went, Err(BatchError::Other { .. })), "{went:?}");
}

#[tokio::test]
async fn the_operator_sees_and_hears_the_result() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let screen = Screen::default();
    let unsafe_board = Some(Fault::OverLimit);
    let jig_fault = Some(Fault::Refuses("volts"));
    let faults = [
        None,
        Some(Fault::HubSpeed(Mbps(12))),
        unsafe_board,
        jig_fault,
    ];
    let ask = batch("seen", dir.path(), faults.len());
    let rig = Arc::new(SimRig::new(faults));
    let went = run_batch(rig, &ask, &screen.view(), &mut never()).await;
    went.expect("the batch comes to its end");

    let text = screen.text();
    let tests: Vec<&str> = text.split("Put the next board").skip(1).collect();
    let [good, bad, dangerous, untested] = tests[..] else {
        panic!("four boards:\n{text}");
    };
    let beeps = |s: &str| s.matches('\x07').count();
    assert!(good.contains("GOOD boards"), "{good}");
    assert!(good.contains("SIMULATED"), "{good}");
    assert_eq!(beeps(good), 1);
    assert!(bad.contains("FAILED: USB hub (HUB-1)"), "{bad}");
    assert!(bad.contains("FAILED boards") && !bad.contains("DANGER"));
    assert_eq!(beeps(bad), 3);
    assert!(dangerous.contains("do not connect it"), "{dangerous}");
    assert!(untested.contains("NOT tested"), "{untested}");
    assert!(untested.contains("1 passed, 2 failed"), "{untested}");
}

#[tokio::test]
async fn a_jig_that_stays_on_ends_the_batch() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let screen = Screen::default();
    let rig = Arc::new(SimRig::new([None, Some(Fault::Refuses("all_off"))]));
    let ask = batch("on", dir.path(), 5);
    let went = run_batch(rig, &ask, &screen.view(), &mut never()).await;
    assert!(matches!(went, Err(BatchError::NotOff(_))), "{went:?}");
    assert!(screen.text().contains("the jig did not switch off"));
    let on_disk = BatchReport::load(&dir.path().join(BATCH_FILE)).expect("the file reads");
    assert_eq!(on_disk.map(|b| b.boards.len()), Some(2));
}

/// One command line without a jig.
async fn line(args: &[&str]) -> (ExitCode, String) {
    let bench = Bench {
        rig: None,
        stop: never(),
        operator: Box::new(io::sink()),
        style: |_| Style::default(),
    };
    let args = ["pw-hwtest"].iter().chain(args).map(OsString::from);
    let mut out = Vec::new();
    let code = cli::main(args.collect(), bench, &mut out).await;
    (code, String::from_utf8(out).expect("text"))
}

#[tokio::test]
async fn the_command_line_runs_a_simulated_batch() {
    let dir = tempfile::tempdir().expect("a scratch folder");
    let folder = dir.path().join("b1");
    let folder = folder.to_str().expect("a UTF-8 path");
    let run = ["run", "--simulated", "--batch", "b1", "--out", folder];
    let (code, out) = line(&run).await;
    assert_eq!(code, ExitCode::Success, "{out}");
    assert!(out.contains("PASS       1\n"), "{out}");
    assert!(out.contains("SIMULATED"), "{out}");
}

#[tokio::test]
async fn a_run_that_cannot_start_is_refused() {
    let (code, _) = line(&["run", "--batch", "b1"]).await;
    assert_eq!(code, ExitCode::BadArgs, "there is no driver of the jig");
    let (code, _) = line(&["run", "--simulated", "--batch", "../b1"]).await;
    assert_eq!(code, ExitCode::BadArgs, "a batch is a folder's name");
}

#[tokio::test]
async fn the_list_has_the_steps_and_the_jigs_operations() {
    let (code, text) = line(&["list"]).await;
    assert_eq!(code, ExitCode::Success);
    let (code, json) = line(&["list", "--format", "json"]).await;
    assert_eq!(code, ExitCode::Success);
    let json: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    assert_eq!(json["steps"].as_array().map(Vec::len), Some(STEPS.len()));
    assert_eq!(
        json["jig_operations"].as_array().map(Vec::len),
        Some(OPERATIONS.len())
    );
    for step in STEPS {
        assert!(text.contains(step.id), "{} is listed", step.id);
    }
}

#[tokio::test]
async fn every_shell_gets_a_completion_script() {
    for shell in ["bash", "zsh", "fish"] {
        let (code, script) = line(&["completions", shell]).await;
        assert_eq!(code, ExitCode::Success, "{shell}");
        assert!(script.contains("pw-hwtest"), "{shell}: {script}");
    }
}
