//! The `pw` transcripts of the book's Debugging pages (`docs/advanced/swd.md`, `swd_memtest.md`, `crash_reports.md`),
//! in `docs/generated/advanced/`. Every test here is named `book_output_*`, so that `just book-outputs` finds it. The
//! board of the booting-board scene is the SWD target behind the mock's probe (CORE-22).

use std::time::Duration;

use portwright_bench::{Bench, Scene};
use portwright_cli::exit::ExitCode;
use portwright_core::mock::{MockDeviceExt as _, ResetCause};
use portwright_core::swd_memtest::{PORTWRIGHT_PROBE, ProbeSource};

use super::book::check_session;

/// The chip of the scene's board, as the pages name it to probe-rs.
const CHIP: &str = "STM32G0B1CETx";

/// The SWD page: the orientation setting, a session that uses it, and the pins handed back.
#[test]
fn book_output_swd() {
    let session = || {
        let bench = Bench::new(Scene::BootingBoard);
        bench.run("pw vio set 3.3");
        let idle = bench.transcript(&["pw power on", "pw swd orientation"]);
        // a probe-rs session, as `probe-rs run` holds it while it runs
        let attached = bench
            .mock()
            .probes()
            .attach(PORTWRIGHT_PROBE, CHIP, 1_000)
            .expect("the powered board answers on SWD");
        let in_use = bench.transcript(&["pw swd orientation", "pw sbu status"]);
        drop(attached);
        let setting = bench.transcript(&["pw swd orientation swapped", "pw swd orientation auto"]);
        let release = bench.transcript(&["pw swd release"]);
        [idle, in_use, setting, release]
    };
    let transcripts = session();
    assert_eq!(transcripts, session(), "two benches print the same");
    let [idle, in_use, setting, release] = transcripts;
    assert!(idle.contains("in use: none"), "{idle}");
    assert!(in_use.contains("in use: normal (SWD session"), "{in_use}");
    assert!(in_use.contains("function: swd"), "{in_use}");
    book_outputs::check("advanced/swd/idle.txt", &idle);
    book_outputs::check("advanced/swd/in_use.txt", &in_use);
    book_outputs::check("advanced/swd/setting.txt", &setting);
    book_outputs::check("advanced/swd/release.txt", &release);
}

/// The SWD page's section on the header: the port set, a session there, and the SBU pins free beside it.
#[test]
fn book_output_swd_header() {
    let session = || {
        let bench = Bench::new(Scene::BootingBoard);
        bench.run("pw vio set 3.3");
        bench.run("pw power on");
        let set = bench.transcript(&["pw swd port header"]);
        let attached = bench
            .mock()
            .probes()
            .attach(PORTWRIGHT_PROBE, CHIP, 1_000)
            .expect("the powered board answers on the header");
        let in_use = bench.transcript(&["pw swd port", "pw sbu status"]);
        let refused = bench.run("pw swd port plug");
        assert_eq!(refused.code, ExitCode::DeviceError, "{refused:?}");
        drop(attached);
        format!("{set}{in_use}")
    };
    let transcript = session();
    assert_eq!(transcript, session(), "two benches print the same");
    assert!(transcript.contains("function: off"), "{transcript}");
    book_outputs::check("advanced/swd/header.txt", &transcript);
}

/// The memtest names VIO as the missing supply, with the exit code of the other SBU functions.
#[test]
fn memtest_without_vio_says_so() {
    let bench = Bench::new(Scene::BootingBoard);
    bench.run("pw power on");
    let run = bench.run("pw swd memtest --chip STM32G0B1CETx --size 16K --seed 1");
    assert_eq!(run.code, ExitCode::DeviceError, "{run:?}");
    assert!(run.stderr.contains("pw vio set 3.3"), "{run:?}");
}

/// A clock above the bit loop's is capped, and the memtest prints the one in use.
#[test]
fn memtest_prints_the_clock_in_use() {
    let bench = Bench::new(Scene::BootingBoard);
    bench.run("pw vio set 3.3");
    bench.run("pw power on");
    let run = bench.run("pw swd memtest --chip STM32G0B1CETx --speed 10000 --size 16K --seed 1");
    assert!(run.stdout.contains("3000 kHz"), "{run:?}");
    assert!(!run.stdout.contains("10000 kHz"), "{run:?}");
}

/// The memtest page: a clean run at the default clock, a target without power, and the clock at which the link
/// starts to flip bits.
#[test]
fn book_output_swd_memtest() {
    check_session(
        Scene::BootingBoard,
        &["pw vio set 3.3"],
        &[(
            "advanced/swd_memtest/no_power.txt",
            &["pw swd memtest --chip STM32G0B1CETx"],
        )],
    );
    check_session(
        Scene::BootingBoard,
        &["pw vio set 3.3", "pw power on"],
        &[
            (
                "advanced/swd_memtest/pass.txt",
                &["pw swd memtest --chip STM32G0B1CETx --size 16K --seed 42"],
            ),
            (
                "advanced/swd_memtest/speeds.txt",
                &[
                    "pw swd memtest --chip STM32G0B1CETx --speed 1000,2000,3000 \
                     --pattern checkerboard,random --size 64K --seed 42",
                ],
            ),
        ],
    );
}

/// The memtest finds bit errors only above the board's clean clock, and exits with 1 for them.
#[test]
fn memtest_fails_only_above_the_clean_clock() {
    let bench = Bench::new(Scene::BootingBoard);
    bench.run("pw vio set 3.3");
    bench.run("pw power on");
    let clean = bench.run("pw swd memtest --chip STM32G0B1CETx --speed 2000 --size 64K --seed 7");
    assert_eq!(clean.code, ExitCode::Success, "{clean:?}");
    let fast = bench.run("pw swd memtest --chip STM32G0B1CETx --speed 3000 --size 64K --seed 7");
    assert_eq!(fast.code, ExitCode::Failure, "{fast:?}");
    assert!(fast.stdout.contains("FAIL"), "{fast:?}");
    // the session ends with the command: the pins are free again
    let orientation = bench.run("pw swd orientation");
    assert!(
        orientation.stdout.contains("in use: none"),
        "{orientation:?}"
    );
}

/// The probe does not connect while the plug UART holds SBU.
#[test]
fn memtest_refuses_sbu_held_by_the_uart() {
    let bench = Bench::new(Scene::BootingBoard);
    bench.run("pw vio set 3.3");
    bench.run("pw power on");
    bench.wait(Duration::from_secs(2));
    bench.run("echo version | pw uart open --until '> '");
    let run = bench.run("pw swd memtest --chip STM32G0B1CETx --size 16K --seed 1");
    assert_ne!(run.code, ExitCode::Success, "{run:?}");
    assert!(run.stderr.contains("another function holds SBU"), "{run:?}");
}

/// The crash reports page: the board's fault report on its console, and Portwright's own crash record.
#[test]
fn book_output_crash_reports() {
    check_session(
        Scene::BootingBoard,
        &[
            "pw vio set 3.3",
            "pw power on",
            "pw uart expect 'app: idle' --power-cycle",
        ],
        &[(
            "advanced/crash_reports/console.txt",
            &["echo selftest | pw uart open --until 'app: idle'"],
        )],
    );
    let own = || {
        let bench = Bench::new(Scene::Phone);
        bench.with_state(|s| {
            s.last_reset_cause = ResetCause::Panic;
            "attempt to divide by zero".clone_into(&mut s.last_reset_message);
            s.boot_count = 1;
        });
        bench.transcript(&[
            "pw device reset-cause",
            "pw device reset-cause --clear",
            "pw device reset-cause",
        ])
    };
    let transcript = own();
    assert_eq!(transcript, own(), "two benches print the same");
    book_outputs::check("advanced/crash_reports/reset_cause.txt", &transcript);
}
