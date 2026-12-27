//! `pw-bringup` against mock boards: every check passes on a good board, says so on a bad one, and a run cut in the
//! middle of a check leaves the board as it was found and is gone on with.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::task::Poll;
use std::time::{Duration, SystemTime};

use portwright_bench::bringup::catalog::{CHECKS, How, find};
use portwright_bench::bringup::cli::{self, Bench as Line};
use portwright_bench::bringup::report::{Report, Verdict, summary_path};
use portwright_bench::bringup::restore::Found;
use portwright_bench::bringup::run::{self, Ask, RunError, Stop};
use portwright_bench::bringup::site::{HttpAnswer, HttpAsk, Later, Mbps, Site, UsbSeen};
use portwright_bench::bringup::{Event, OnEvent, Setup};
use portwright_cli::exit::ExitCode;
use portwright_core::api::{CcPolarity, CcPull, CcState, DataPath, HubPhase, VbusState};
use portwright_core::first_flash::Boards;
use portwright_core::image::FirmwareImage;
use portwright_core::lock::LockOptions;
use portwright_core::mock::release::mock_firmware_elf;
use portwright_core::mock::scene::Scene;
use portwright_core::mock::{MockDevice, MockDeviceExt as _, MockState};
use portwright_core::{DeviceEntry, Result};

const HUB: &str = "3-2";
const PLUG: &str = "3-2.2";

/// A change to the state of a mock board.
type Change = fn(&mut MockState);

/// What the computer around the boards does wrong.
#[derive(Clone, Copy, Default)]
struct SiteFaults {
    hub_speed: Option<u32>,
    page_status: Option<u16>,
    /// The serial port opens and says nothing.
    serial_is_silent: bool,
    /// What is on the plug does not come back once data was cut.
    plug_stays_away: bool,
    /// Runs on the board a check restarts, resets or updates before it is listed again.
    on_listing: Option<Change>,
}

/// A bench of mock boards in one of the setups. Time passes only in [Site::wait].
struct Mocks {
    setup: Setup,
    first: MockDevice,
    second: Option<MockDevice>,
    faults: SiteFaults,
    waited_ms: AtomicU32,
    /// Times the data on the plug was found cut.
    cuts: AtomicUsize,
}

impl Mocks {
    async fn on_plug(&self) -> bool {
        let s = self.first.state().await;
        let cut = s.plug_data != DataPath::Connected;
        if cut {
            self.cuts.fetch_add(1, Ordering::Relaxed);
        }
        let away = self.faults.plug_stays_away && self.cuts.load(Ordering::Relaxed) > 0;
        self.setup != Setup::Alone && s.plug_vbus == VbusState::On && !cut && !away
    }
}

impl Site for Mocks {
    fn dongles(&self) -> Later<'_, Result<Vec<DeviceEntry>>> {
        Box::pin(async {
            if let Some(f) = self.faults.on_listing {
                self.second.as_ref().unwrap_or(&self.first).with(f).await;
            }
            let mut listed = vec![self.first.bench_entry_at(&format!("{HUB}.1")).await];
            if let Some(second) = &self.second
                && self.on_plug().await
            {
                listed.push(second.bench_entry_at(&format!("{PLUG}.1")).await);
            }
            Ok(listed)
        })
    }

    fn usb(&self) -> Later<'_, Result<Vec<UsbSeen>>> {
        Box::pin(async {
            let seen = |path: &str, speed| UsbSeen {
                path: path.to_owned(),
                vid: 0xc0de,
                pid: 0xcafe,
                speed: Some(Mbps(speed)),
            };
            let mut all = vec![seen(HUB, self.faults.hub_speed.unwrap_or(480))];
            if self.on_plug().await {
                all.push(seen(PLUG, 480));
            }
            Ok(all)
        })
    }

    fn wait(&self, time: Duration) -> Later<'_, ()> {
        Box::pin(async move {
            let ms = u32::try_from(time.as_millis()).expect("a short wait");
            self.waited_ms.fetch_add(ms, Ordering::Relaxed);
            for mock in std::iter::once(&self.first).chain(&self.second) {
                mock.advance(time).await;
            }
        })
    }

    fn serial_text<'a>(&'a self, path: &'a str, time: Duration) -> Later<'a, Result<String>> {
        assert_eq!(path, format!("{HUB}.1"));
        Box::pin(async move {
            let text = self.first.with(|s| {
                s.serial_open();
                s.serial_read()
            });
            let text = text.await;
            self.wait(time).await;
            self.first.with(|s| s.serial_close()).await;
            Ok(if self.faults.serial_is_silent {
                String::new()
            } else {
                text
            })
        })
    }

    fn http(&self, _device: [u8; 4], ask: HttpAsk) -> Later<'_, Result<HttpAnswer>> {
        let status = match ask {
            HttpAsk::Page => self.faults.page_status.unwrap_or(200),
            HttpAsk::ForeignWebSocket => 403,
        };
        Box::pin(async move {
            // an answer takes at least a turn of the runtime, where a run can be cut
            tokio::task::yield_now().await;
            Ok(HttpAnswer {
                status,
                body_len: 1_234,
            })
        })
    }

    fn default_route_through(&self, _device: [u8; 4]) -> Later<'_, Option<bool>> {
        Box::pin(async { Some(false) })
    }

    fn now(&self) -> SystemTime {
        // 2026-12-22 12:00:00 UTC
        const START_S: u64 = 1_797_940_800;
        let waited = u64::from(self.waited_ms.load(Ordering::Relaxed));
        SystemTime::UNIX_EPOCH + Duration::from_secs(START_S) + Duration::from_millis(waited)
    }
}

/// A bad board or computer: changes to the mocks before the run.
#[derive(Clone, Copy, Default)]
struct Bad {
    /// On the board the check works on.
    board: Option<Change>,
    site: SiteFaults,
}

struct Bench {
    site: Arc<Mocks>,
    dir: tempfile::TempDir,
}

impl Bench {
    fn new(setup: Setup, faults: SiteFaults) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = || format!("bringup/{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let first = match setup {
            Setup::Device => Scene::Phone.state(),
            Setup::Alone => MockState::default(),
            // the second board's receptacle is a sink
            Setup::Chain => MockState {
                plug_pull: CcPull::Rd,
                crash_test: true,
                ..MockState::default()
            },
        };
        let second = (setup == Setup::Chain).then(|| {
            let mut state = MockState::default();
            state.uid[1] ^= 0x55;
            state.serial = state.uid.iter().map(|b| format!("{b:02X}")).collect();
            MockDevice::start_with(&path(), state)
        });
        let site = Mocks {
            setup,
            first: MockDevice::start_with(&path(), first),
            second,
            faults,
            waited_ms: AtomicU32::new(0),
            cuts: AtomicUsize::new(0),
        };
        Bench {
            site: Arc::new(site),
            dir: tempfile::tempdir().expect("a scratch folder"),
        }
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join("result.json")
    }

    async fn run(&self, on_event: OnEvent, stop: Stop) -> std::result::Result<Report, RunError> {
        let ask = Ask {
            setup: self.site.setup,
            hands_on: true,
            image: Some(image()),
            file: self.file(),
            lock: LockOptions::new(Duration::ZERO, "test").in_dir(self.dir.path().to_owned()),
            pw_version: "0.0.0 (test)".to_owned(),
        };
        let entry = self.site.dongles().await?.remove(0);
        run::run(self.site.clone(), Boards::None, entry, &ask, on_event, stop).await
    }

    async fn run_to_the_end(&self) -> Report {
        let report = self.run(Box::new(|_| {}), never()).await;
        report.expect("a run comes to its end")
    }

    async fn found(&self) -> Found {
        let dongle = self.site.first.open().await.expect("the mock opens");
        let found = Found::read(&dongle).await.expect("the mock answers");
        dongle.close().await.expect("the link closes");
        found
    }
}

/// The image of the update check, hashed once: a debug build takes half a second for it.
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

/// Every check a run with `--hands-on` carries out in `setup`.
fn runnable(setup: Setup) -> impl Iterator<Item = &'static str> {
    CHECKS
        .iter()
        .filter(move |c| c.is_in(setup) && matches!(c.how, How::Run(_)))
        .map(|c| c.id)
}

/// A test of its own per setup, which run side by side.
macro_rules! in_every_setup {
    ($name:ident, $test:path) => {
        mod $name {
            use super::Setup;

            #[tokio::test]
            async fn alone() {
                $test(Setup::Alone).await;
            }
            #[tokio::test]
            async fn chain() {
                $test(Setup::Chain).await;
            }
            #[tokio::test]
            async fn device() {
                $test(Setup::Device).await;
            }
        }
    };
}

in_every_setup!(every_check_passes_on_a_good_board, super::passes);
in_every_setup!(every_check_with_a_limit_fails_out_of_it, super::fails);
in_every_setup!(a_cut_in_any_check_puts_the_board_back, super::cut);
in_every_setup!(a_failed_safety_check_stops_power, super::stops_power);

async fn passes(setup: Setup) {
    let bench = Bench::new(setup, SiteFaults::default());
    let found = bench.found().await;
    let report = bench.run_to_the_end().await;
    assert!(report.is_good(), "{setup}:\n{}", report.summary());
    for id in runnable(setup) {
        let r = report.result(id).expect("every check has a result");
        assert!(
            matches!(r.verdict, Verdict::Pass | Verdict::Measured),
            "{setup}: {r:?}"
        );
        assert!(!r.values.is_empty(), "{setup}: {id} has values");
    }
    // what is not carried out is there too, with its reason
    for c in CHECKS.iter().filter(|c| c.is_in(setup)) {
        let r = report.result(c.id).expect("every check has a result");
        assert!(r.verdict != Verdict::NotRun || r.reason.is_some(), "{r:?}");
    }
    assert_eq!(bench.found().await, found, "{setup}: left as found");
    assert_eq!(
        Report::load(&bench.file()).expect("the file reads"),
        Some(report)
    );
}

/// How each check that has a limit gets a value out of it.
fn bad(id: &str) -> Option<Bad> {
    let board = |f: Change| Bad {
        board: Some(f),
        ..Bad::default()
    };
    let site = |site| Bad { site, board: None };
    let on_listing = |f: Change| {
        site(SiteFaults {
            on_listing: Some(f),
            ..SiteFaults::default()
        })
    };
    Some(match id {
        "vdda" => board(|s| s.faults.vdda_mv = Some(3_000)),
        "identity" => board(|s| s.revision = "C".to_owned()),
        "boot-record" => board(|s| {
            if let Some(page) = &mut s.boot_page {
                page.layout += 1;
            }
        }),
        "button-level" => board(|s| s.faults.button_mv = Some(1_000)),
        "button-action" => board(|s| s.faults.button_action_lost = true),
        "HUB-1" => site(SiteFaults {
            hub_speed: Some(12),
            ..SiteFaults::default()
        }),
        "network" => site(SiteFaults {
            page_status: Some(500),
            ..SiteFaults::default()
        }),
        "serial-port" => site(SiteFaults {
            serial_is_silent: true,
            ..SiteFaults::default()
        }),
        "plug-cc" => board(|s| {
            s.faults.plug_cc = Some(CcState {
                polarity: CcPolarity::Cc1,
                pull: CcPull::Ra,
            })
        }),
        "setting-write" => board(|s| s.faults.setting_lost = true),
        "data-switch" | "relay" => board(|s| s.faults.switches_stuck = true),
        "vio-levels" => {
            board(|s| s.vio_fault_on_set = Some(portwright_core::mock::VioFault::Level))
        }
        "header-vbus" | "plug-vbus" | "plug-vbus-cycle" | "plug-off-after" | "device-current" => {
            board(|s| s.faults.vbus_trips = true)
        }
        "sbu-push-pull" | "sbu-open-drain" => board(|s| s.faults.sbu_shorted = true),
        "device-data-cut" => site(SiteFaults {
            plug_stays_away: true,
            ..SiteFaults::default()
        }),
        "second-board-start" => on_listing(|s| s.hub.phase = HubPhase::Lost),
        "second-board-data-cut" => on_listing(|s| s.boot_count += 1),
        "restart" => on_listing(|s| {
            if s.reboots.contains(&ww_dfu::BootTarget::App) {
                s.boot_count = 9;
            }
        }),
        "crash-power-off" => board(|s| s.faults.crash_holds_plug = true),
        "hub-recover" => on_listing(|s| {
            if s.hub.recoveries > 0 {
                s.hub.phase = HubPhase::Lost;
            }
        }),
        "firmware-update" => on_listing(|s| {
            if s.reboots.contains(&ww_dfu::BootTarget::Updater) {
                s.settings.button_action = portwright_core::api::ButtonAction::ToggleVbus;
            }
        }),
        _ => return None,
    })
}

/// Checks no document gives a limit for: their values are measured.
const ONLY_MEASURED: [&str; 5] = [
    "temperature",
    "calibration",
    "sense-inputs",
    "sbu-adc",
    "sbu-i2c-scan",
];

/// Puts the file of a whole run on a good board, `done`, in the bench's folder, with only the check `id` left to do.
async fn leave_only(bench: &Bench, done: &Report, id: &str) {
    let mut left = done.clone();
    left.board.serial = bench.site.first.state().await.serial;
    left.finished = false;
    left.checks.retain(|c| c.id != id);
    left.save(&bench.file()).expect("the file is written");
}

/// A whole run on a good board.
async fn whole_run(setup: Setup) -> Report {
    Bench::new(setup, SiteFaults::default())
        .run_to_the_end()
        .await
}

async fn fails(setup: Setup) {
    let done = whole_run(setup).await;
    for id in runnable(setup) {
        let Some(bad) = bad(id) else {
            assert!(ONLY_MEASURED.contains(&id), "{id} has no bad board");
            continue;
        };
        let bench = Bench::new(setup, bad.site);
        if let Some(f) = bad.board {
            bench.site.first.with(f).await;
        }
        // the switches in front of the one under test trip or stick as well: only it gets a run
        leave_only(&bench, &done, id).await;

        let report = bench.run_to_the_end().await;
        let r = report.result(id).expect("the check has a result");
        assert_eq!(r.verdict, Verdict::Fail, "{setup}: {r:#?}");
        assert!(!report.is_good(), "{setup}: {id}");
    }
}

/// Values after which a cut comes while an output is on; `None` cuts at the first answer waited for.
fn cut_after(id: &str, setup: Setup) -> Option<usize> {
    let check = find(id).expect("a check");
    if check.feeds(setup) {
        // the first is the die temperature
        Some(2)
    } else if matches!(id, "data-switch" | "restart" | "hub-recover") {
        Some(1)
    } else {
        None
    }
}

/// Stops a run in the middle of the check `id`.
fn cut_in(id: &'static str, setup: Setup) -> (OnEvent, Stop) {
    // polls or values left until the cut, once the check started
    let left = Arc::new(Mutex::new(None::<usize>));
    let after = cut_after(id, setup);
    let on_event = {
        let left = left.clone();
        Box::new(move |event: Event<'_>| {
            let mut left = left.lock().expect("no test panicked");
            match event {
                Event::Start(c) if c.id == id => *left = Some(after.unwrap_or(1)),
                Event::Value(_) if after.is_some() => {
                    *left = left.map(|n| n.saturating_sub(1));
                }
                _ => {}
            }
        })
    };
    let stop = Box::pin(std::future::poll_fn(move |_| {
        let mut left = left.lock().expect("no test panicked");
        match *left {
            Some(0) => Poll::Ready(()),
            Some(n) if after.is_none() => {
                *left = Some(n - 1);
                Poll::Pending
            }
            _ => Poll::Pending,
        }
    }));
    (on_event, stop)
}

async fn cut(setup: Setup) {
    let done = whole_run(setup).await;
    for id in runnable(setup) {
        let bench = Bench::new(setup, SiteFaults::default());
        leave_only(&bench, &done, id).await;
        let found = bench.found().await;
        let (on_event, stop) = cut_in(id, setup);
        let cut = bench.run(on_event, stop).await.expect("a cut is no error");
        let whole = find(id).expect("a check").whole;
        if whole {
            let r = cut.result(id).expect("the check has a result");
            assert_eq!(r.verdict, Verdict::Pass, "{setup}: {id} is not cut short");
        } else {
            let r = cut.result(id).expect("the cut check is in the file");
            assert_eq!(r.verdict, Verdict::Interrupted, "{setup}: {r:#?}");
            assert!(!cut.finished, "{setup}: {id}");
        }
        assert_eq!(bench.found().await, found, "{setup}: cut in {id}");
        assert_eq!(cut.not_restored, Vec::<String>::new(), "{setup}: {id}");
        let on_disk = Report::load(&bench.file()).expect("the file reads");
        assert_eq!(on_disk.as_ref(), Some(&cut), "{setup}: {id}");
        if !cut.finished {
            let report = bench.run_to_the_end().await;
            assert!(report.is_good(), "{setup}: {id}:\n{}", report.summary());
            assert_eq!(report.started, cut.started, "{setup}: the same run");
        }
    }
}

/// The checks after `id` that feed something are left out, and say why.
fn assert_power_stopped(report: &Report, setup: Setup) {
    let why = report.power_stopped.as_ref().expect("power is stopped");
    for c in CHECKS.iter().filter(|c| c.is_in(setup) && c.feeds(setup)) {
        if !matches!(c.how, How::Run(_)) {
            continue;
        }
        let r = report.result(c.id).expect("every check has a result");
        assert_eq!(r.verdict, Verdict::NotRun, "{r:?}");
        assert!(
            r.reason.as_ref().is_some_and(|t| t.contains(why)),
            "{why}: {r:?}"
        );
    }
    let read = report.result("sense-inputs").expect("a result");
    assert_eq!(read.verdict, Verdict::Measured, "reading goes on");
}

async fn stops_power(setup: Setup) {
    let hot: Change = |s| s.temperature.coord.value = 70_000;
    let rail: Change = |s| s.faults.vdda_mv = Some(3_500);
    for fault in [hot, rail] {
        let bench = Bench::new(setup, SiteFaults::default());
        bench.site.first.with(fault).await;
        assert_power_stopped(&bench.run_to_the_end().await, setup);
    }
}

#[tokio::test]
async fn a_rise_of_25_degrees_stops_power_in_a_run_that_goes_on() {
    let bench = Bench::new(Setup::Alone, SiteFaults::default());
    let (on_event, stop) = cut_in("vdda", Setup::Alone);
    let cut = bench.run(on_event, stop).await.expect("a cut is no error");
    assert_eq!(cut.start_temperature_c, Some(30.0));
    bench
        .site
        .first
        .with(|s| s.temperature.coord.value = 55_000)
        .await;
    let report = bench.run_to_the_end().await;
    let first = report.result("vio-levels").expect("a result");
    assert_eq!(first.verdict, Verdict::NotRun, "{first:?}");
    assert!(
        report
            .power_stopped
            .is_some_and(|w| w.contains("55 °C, 25 °C above the start"))
    );
}

#[tokio::test]
async fn a_tripped_switch_stops_the_power_steps_after_it() {
    let bench = Bench::new(Setup::Alone, SiteFaults::default());
    bench.site.first.with(|s| s.faults.vbus_trips = true).await;
    let report = bench.run_to_the_end().await;
    let verdict = |id| report.result(id).map(|r| r.verdict);
    assert_eq!(verdict("header-vbus"), Some(Verdict::Fail));
    assert_eq!(verdict("plug-vbus"), Some(Verdict::NotRun));
    assert_eq!(verdict("restart"), Some(Verdict::Pass), "feeds nothing");
}

/// Nothing reaches a phone but 5 V on the plug: VIO, pull-ups and SBU stay off in every event of the run.
#[tokio::test]
async fn a_device_on_the_plug_gets_no_vio_and_no_sbu() {
    let bench = Bench::new(Setup::Device, SiteFaults::default());
    let before = bench.site.first.state().await;
    // VIO that is switched on even once would leave this fault behind
    bench
        .site
        .first
        .with(|s| s.vio_fault_on_set = Some(portwright_core::mock::VioFault::Level))
        .await;
    let report = bench.run_to_the_end().await;
    assert!(report.is_good(), "{}", report.summary());
    let after = bench.site.first.state().await;
    assert_eq!(after.vio_fault, None);
    assert_eq!(after.plug_breaks, before.plug_breaks);
    assert!(!after.sbu_pull_ups());
}

/// `vio_at_boot` moves what `restart` expects of VIO; a board that does not follow it fails.
#[tokio::test]
async fn a_restart_follows_the_setting_vio_at_boot() {
    let done = whole_run(Setup::Alone).await;
    let cases: [(Option<Change>, Verdict); 3] = [
        (None, Verdict::Pass),
        (Some(|s| s.vio_mv = 0), Verdict::Fail),
        (
            Some(|s| s.fail_vio(portwright_core::mock::VioFault::Level)),
            Verdict::Fail,
        ),
    ];
    for (on_listing, verdict) in cases {
        let faults = SiteFaults {
            on_listing,
            ..SiteFaults::default()
        };
        let bench = Bench::new(Setup::Alone, faults);
        let set = |s: &mut MockState| {
            s.settings.vio_at_boot = ww_si::Volt::milli(1_800);
            s.vio_settle_reads = 3;
        };
        bench.site.first.with(set).await;
        leave_only(&bench, &done, "restart").await;
        let report = bench.run_to_the_end().await;
        let r = report.result("restart").expect("a result");
        assert_eq!(r.verdict, verdict, "{r:#?}");
        assert_eq!(bench.site.first.state().await.vio_mv, 0, "put back");
    }
}

/// With `vio_at_boot` saved no check restarts a board that has a device on its plug: VIO would come up there.
#[tokio::test]
async fn a_saved_vio_level_leaves_restarts_out_with_a_device_on_the_plug() {
    let bench = Bench::new(Setup::Device, SiteFaults::default());
    let set = |s: &mut MockState| s.settings.vio_at_boot = ww_si::Volt::milli(1_800);
    bench.site.first.with(set).await;
    let report = bench.run_to_the_end().await;
    for id in ["restart", "firmware-update"] {
        let r = report.result(id).expect("a result");
        assert_eq!(r.verdict, Verdict::NotRun, "{r:#?}");
        let reason = r.reason.as_deref().unwrap_or_default();
        assert!(reason.contains("vio_at_boot"), "{id}: {reason}");
    }
    let state = bench.site.first.state().await;
    assert!(state.reboots.is_empty(), "{:?}", state.reboots);
    assert_eq!(state.vio_mv, 0);
}

/// A released image does not crash on demand, with the debug level or without: nothing is written to the hub.
#[tokio::test]
async fn a_released_image_is_not_asked_to_crash() {
    let bench = Bench::new(Setup::Chain, SiteFaults::default());
    let released = |s: &mut MockState| {
        s.crash_test = false;
        s.hub_regs = vec![0; 256];
    };
    bench.site.first.with(released).await;
    let report = bench.run_to_the_end().await;
    let r = report.result("crash-power-off").expect("a result");
    assert_eq!(r.verdict, Verdict::NotRun, "{r:#?}");
    let reason = r.reason.as_deref().unwrap_or_default();
    assert!(reason.contains("crash-test"), "{reason}");
    let state = bench.site.first.state().await;
    assert_eq!(state.hub_regs, vec![0; 256]);
}

#[tokio::test]
async fn a_board_above_5_v_switches_nothing_through() {
    let bench = Bench::new(Setup::Alone, SiteFaults::default());
    let nine_volts = |s: &mut MockState| s.reading.vbus_in = ww_si::Volt::milli(9_000);
    bench.site.first.with(nine_volts).await;
    let report = bench.run_to_the_end().await;
    for id in [
        "header-vbus",
        "plug-vbus",
        "plug-vbus-cycle",
        "plug-off-after",
    ] {
        let r = report.result(id).expect("a result");
        assert_eq!(r.verdict, Verdict::NotRun, "{r:?}");
        assert!(r.reason.as_ref().is_some_and(|t| t.contains("9.00 V")));
    }
}

/// Collects what a command line writes to stderr.
#[derive(Clone, Default)]
struct Kept(Arc<Mutex<Vec<u8>>>);

impl Write for Kept {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .expect("no test panicked")
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// One `pw-bringup` line: exit code, stdout, progress.
async fn line(bench: &Bench, args: &[&str]) -> (ExitCode, String, String) {
    let progress = Kept::default();
    let given = Line {
        site: bench.site.clone(),
        boards: Boards::None,
        stop: never(),
        lock_dir: Some(bench.dir.path().to_owned()),
        progress: Box::new(progress.clone()),
    };
    let args: Vec<OsString> = std::iter::once("pw-bringup")
        .chain(args.iter().copied())
        .map(OsString::from)
        .collect();
    let mut out = Vec::new();
    let code = cli::main(args, given, &mut out).await;
    let err = progress.0.lock().expect("no test panicked").clone();
    let text = |b| String::from_utf8(b).expect("text is UTF-8");
    (code, text(out), text(err))
}

fn name(path: &Path) -> &str {
    path.to_str().expect("a scratch path is UTF-8")
}

#[tokio::test]
async fn a_run_leaves_a_file_without_personal_data_and_is_not_repeated() {
    let bench = Bench::new(Setup::Alone, SiteFaults::default());
    bench
        .site
        .first
        .with(|s| s.label = "Sam's dongle".to_owned())
        .await;
    let file = bench.file();
    let run = ["run", "--setup", "alone", "--out", name(&file)];
    let (code, out, progress) = line(&bench, &run).await;
    assert_eq!(code, ExitCode::Success, "{out}{progress}");
    assert!(progress.contains("vio-levels ... pass\n"), "{progress}");
    let json = std::fs::read_to_string(&file).expect("the file is there");
    let summary = std::fs::read_to_string(summary_path(&file)).expect("so is the summary");
    assert!(out.starts_with(&summary), "{out}");
    for text in [&json, &summary] {
        for personal in ["Sam", name(bench.dir.path()), "/home/"] {
            assert!(!text.contains(personal), "{personal} is in {text}");
        }
    }
    let restart: serde_json::Value = serde_json::from_str(&json).expect("JSON");
    let checks = restart["checks"].as_array().expect("checks");
    let restart = checks.iter().find(|c| c["id"] == "restart");
    assert_eq!(restart.expect("listed")["verdict"], "not_run");

    let (code, _, _) = line(&bench, &run).await;
    assert_eq!(code, ExitCode::BadArgs, "a finished file is not replaced");
}

#[tokio::test]
async fn a_failed_check_is_exit_1() {
    let bench = Bench::new(Setup::Alone, SiteFaults::default());
    bench
        .site
        .first
        .with(|s| s.faults.button_mv = Some(500))
        .await;
    let file = bench.file();
    let (code, out, _) = line(&bench, &["run", "--setup", "alone", "--out", name(&file)]).await;
    assert_eq!(code, ExitCode::Failure, "{out}");
    assert!(out.contains("pa7 0.500 V (at least 2.400 V)"), "{out}");
}

#[tokio::test]
async fn a_file_of_another_board_is_refused() {
    let bench = Bench::new(Setup::Alone, SiteFaults::default());
    let (on_event, stop) = cut_in("vdda", Setup::Alone);
    bench.run(on_event, stop).await.expect("a cut is no error");
    bench
        .site
        .first
        .with(|s| s.serial = "OTHER".to_owned())
        .await;
    let other = bench.run(Box::new(|_| {}), never()).await;
    let what = match other {
        Err(RunError::OtherRun { what, .. }) => what,
        r => panic!("{r:?}"),
    };
    assert_eq!(what, "the board");
}

#[tokio::test]
async fn the_list_has_every_check_once() {
    let bench = Bench::new(Setup::Alone, SiteFaults::default());
    let (code, out, _) = line(&bench, &["list", "--format", "json"]).await;
    assert_eq!(code, ExitCode::Success);
    let list: Vec<BTreeMap<String, serde_json::Value>> =
        serde_json::from_str(&out).expect("a JSON list");
    let ids: Vec<_> = list.iter().map(|c| c["id"].clone()).collect();
    let want: Vec<_> = CHECKS.iter().map(|c| c.id).collect();
    assert_eq!(ids, want);
    let (_, text, _) = line(&bench, &["list"]).await;
    for id in want {
        assert!(text.contains(id), "{id} is not in\n{text}");
    }
}

/// The outputs the book page `advanced/bring_up` includes; `just book-outputs` writes them.
#[tokio::test]
async fn book_output_bring_up() {
    let bench = Bench::new(Setup::Alone, SiteFaults::default());
    let (code, list, _) = line(&bench, &["list", "--setup", "alone"]).await;
    assert_eq!(code, ExitCode::Success);
    book_outputs::check(
        "advanced/bring_up/list.txt",
        &format!("$ ./pw-bringup list --setup alone\n{list}"),
    );

    let file = bench.dir.path().join("board1.json");
    let (code, out, progress) =
        line(&bench, &["run", "--setup", "alone", "--out", name(&file)]).await;
    assert_eq!(code, ExitCode::Success, "{out}");
    let out = out
        .replace(&format!("{}/", name(bench.dir.path())), "")
        // the commit and the build differ from build to build
        .replace(portwright_cli::cli::VERSION, "0.40.0 (1a2b3c4)");
    let page = format!("$ ./pw-bringup run --setup alone --out board1.json\n{progress}\n{out}");
    book_outputs::check("advanced/bring_up/run.txt", &page);
}
