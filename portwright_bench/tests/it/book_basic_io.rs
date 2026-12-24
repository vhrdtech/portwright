//! The Basic part's pages on talking to the device (`docs/basic/serial_console.md`, `i2c.md`, `gpio_adc.md`): their
//! `pw` transcripts in `docs/generated/basic/`, and the behaviour those pages promise.

use portwright_bench::{Bench, Scene};
use portwright_cli::exit::ExitCode;
use portwright_core::mock::Bank;

use super::book::{check_session, check_transcript, check_transcripts};

/// The serial console: a development board's shell on the plug UART, its line settings, the console as JSON lines,
/// waiting for its boot log, a break, the saved line settings, and the header UART with a wire from H1 to H2.
#[test]
fn book_output_serial_console() {
    check_session(
        Scene::BootingBoard,
        &["pw vio set 3.3"],
        &[
            (
                "basic/serial_console/sbu.txt",
                &["pw sbu status", "pw sbu orientation"],
            ),
            (
                "basic/serial_console/open.txt",
                &["pw power on", "echo version | pw uart open --until '> '"],
            ),
            (
                "basic/serial_console/configure.txt",
                &[
                    "pw uart configure 115200 --port plug",
                    "pw uart configure 6000000 --port plug",
                    "pw uart configure 115200 --port plug",
                ],
            ),
            (
                "basic/serial_console/jsonl.txt",
                &["echo help | pw uart open --until '> ' --format jsonl"],
            ),
            (
                "basic/serial_console/expect.txt",
                &[
                    "pw uart expect 'radio: ready' --power-cycle 200ms",
                    "pw uart expect 'app: idle' --fail-on 'image ok' --power-cycle",
                    "pw uart expect 'no such line' --timeout 1s --power-cycle",
                ],
            ),
            (
                "basic/serial_console/release.txt",
                &[
                    "pw uart break",
                    "pw sbu status",
                    "pw sbu release",
                    "pw uart break",
                ],
            ),
            (
                "basic/serial_console/settings.txt",
                &[
                    "pw settings set uart_plug '921600 8N1'",
                    "pw settings set uart_plug '115200 8N1'",
                    "pw settings set uart_plug --back-feed-guard off",
                    "pw settings set uart_plug --back-feed-guard on",
                ],
            ),
            (
                "basic/serial_console/header.txt",
                &["echo hello | pw uart open --port header --until hello"],
            ),
        ],
    );
}

/// I2C: the sensor board's bus scanned, its temperature and configuration registers read, its register pointer
/// set by a write, a missing device, the pull-ups, and the empty header bus.
#[test]
fn book_output_i2c() {
    check_session(
        Scene::I2cSensor,
        &[],
        &[
            (
                "basic/i2c/scan.txt",
                &["pw vio set 3.3", "pw i2c scan", "pw i2c scan --format json"],
            ),
            (
                "basic/i2c/read.txt",
                &[
                    "pw i2c read 0x48 2 --reg 0x00",
                    "pw i2c read 0x48 2 --reg 0x01",
                    "pw i2c read 0x48 2 --reg 0x00 --format json",
                ],
            ),
            (
                "basic/i2c/write.txt",
                &[
                    "pw i2c write 0x48 0x01 0x60 0xa0",
                    "pw i2c write 0x48 0x00",
                    "pw i2c read 0x48 2",
                ],
            ),
            ("basic/i2c/missing.txt", &["pw i2c read 0x50 1"]),
            (
                "basic/i2c/pullups.txt",
                &["pw sbu pullups on", "pw i2c scan", "pw sbu pullups off"],
            ),
            (
                "basic/i2c/header.txt",
                &["pw i2c scan --bus header --format json"],
            ),
        ],
    );
}

/// GPIO on the plug's SBU pins: an input and an output, toggled, then both let go.
#[test]
fn book_output_gpio_sbu() {
    check_session(
        Scene::BootingBoard,
        &[],
        &[
            (
                "basic/gpio_adc/sbu.txt",
                &[
                    "pw vio set 3.3",
                    "pw gpio mode sbu1 input",
                    "pw gpio read sbu1",
                    "pw gpio write sbu2 high",
                    "pw gpio toggle sbu2",
                ],
            ),
            (
                "basic/gpio_adc/sbu_off.txt",
                &["pw gpio mode sbu1 off", "pw gpio mode sbu2 off"],
            ),
        ],
    );
}

/// The internal analog inputs on a phone that charges, read by name, and one of them as JSON.
#[test]
fn book_output_gpio_adc() {
    check_transcript(
        "basic/gpio_adc/adc.txt",
        Scene::Phone,
        &[
            "pw adc read vbus_in current vdda temperature",
            "pw adc read temperature --format json",
        ],
    );
}

/// The SBU pins and H0 as analog inputs on a board that boots: every channel before the board has power, the console
/// on SBU2 and the 1.2 V core supply on H0 once it has.
#[test]
fn book_output_gpio_adc_pins() {
    check_session(
        Scene::BootingBoard,
        &[],
        &[
            ("basic/gpio_adc/all.txt", &["pw adc read"]),
            (
                "basic/gpio_adc/pins.txt",
                &[
                    "pw vio set 3.3",
                    "pw adc read sbu1 sbu2 h0 vbus_plug",
                    "pw power on",
                    "pw adc read sbu1 sbu2 h0 vbus_plug",
                ],
            ),
        ],
    );
}

/// A push button on H0 whose contact bounces when it closes: every edge as text, then the presses alone as JSON
/// lines.
#[test]
fn book_output_gpio_watch() {
    let press = |bench: &Bench| {
        let edges_us = [1_200_000, 1_200_180, 1_200_420, 1_310_000];
        bench.with_state(move |s| s.play_pin(Bank::Header, 0, false, &edges_us));
    };
    let session = || {
        let bench = Bench::new(Scene::BootingBoard);
        let mode = bench.transcript(&["pw gpio mode h0 input --pull up"]);
        press(&bench);
        let edges = bench.transcript(&["pw gpio watch h0 --count 4"]);
        press(&bench);
        let falling = "pw gpio watch h0 --edge falling --count 2 --format jsonl";
        vec![mode + &edges, bench.transcript(&[falling])]
    };
    check_transcripts(
        &["basic/gpio_adc/watch.txt", "basic/gpio_adc/watch_jsonl.txt"],
        session,
    );
}

/// `gpio watch` says what to do about a pin that gives no edges, reports losses as a lower bound, and ends with an
/// error when the pin is set to off (CLI-5, API-15).
#[test]
fn gpio_watch_says_why_it_ends() {
    let bench = Bench::new(Scene::BootingBoard);
    let refused = |line: &str, hint: &str| {
        let run = bench.run(line);
        assert_ne!(run.code, ExitCode::Success, "{run:?}");
        assert!(run.stderr.contains(hint), "{run:?}");
        assert!(!run.stderr.contains("#[errors("), "{run:?}");
    };
    refused("pw gpio watch h0", "pw gpio mode h0 input");
    refused("pw gpio watch h1", "--interval 100ms");
    refused("pw gpio watch sbu1", "analog mode");
    refused("pw gpio watch h0 --edge rising --interval 1s", "--interval");

    // the levels of a pin of another function can still be read
    let levels = bench.run("pw gpio watch h1 --interval 100ms --count 1");
    assert_eq!(levels.code, ExitCode::Success, "{levels:?}");

    bench.run("pw gpio mode h0 input");
    let quiet = bench.run("pw gpio watch h0 --duration 50ms");
    assert_eq!(
        (quiet.code, quiet.stdout.as_str()),
        (ExitCode::Success, ""),
        "{quiet:?}"
    );

    // 100 edges in 50 us, 64 of them are taken in 10 ms, then one more edge
    bench.with_state(|s| {
        let mut edges_us: Vec<u64> = (0..100).map(|n| 1_000_000 + n / 2).collect();
        edges_us.push(1_100_000);
        s.play_pin(Bank::Header, 0, true, &edges_us);
    });
    let fast = bench.run("pw gpio watch h0 --count 65");
    assert_eq!(fast.stdout.lines().count(), 65, "{fast:?}");
    assert!(fast.stderr.contains("at least"), "{fast:?}");
}

/// `pw sbu pullups` (CLI-72) switches the pull-ups and reads them back; `status` shows them, `sbu release` switches
/// them off.
#[test]
fn sbu_pullups_switch_and_release() {
    let bench = Bench::new(Scene::I2cSensor);
    let off = bench.run("pw sbu pullups status");
    assert_eq!(
        (off.code, off.stdout.as_str()),
        (ExitCode::Success, "pullups: off\n")
    );
    bench.run("pw vio set 3.3");
    let on = bench.run("pw sbu pullups on");
    assert_eq!(
        (on.code, on.stdout.as_str()),
        (ExitCode::Success, "pullups: on\n")
    );
    let json = bench.run("pw sbu pullups status --format json");
    assert_eq!(json.stdout.trim(), r#"{"pullups":true}"#, "{json:?}");
    assert!(bench.run("pw sbu status").stdout.contains("pullups: on"));
    assert_eq!(bench.run("pw sbu release").code, ExitCode::Success);
    let released = bench.run("pw sbu pullups status");
    assert_eq!(released.stdout, "pullups: off\n", "{released:?}");
    let back_off = bench.run("pw sbu pullups on");
    assert_eq!(back_off.code, ExitCode::Success, "{back_off:?}");
    let switched_off = bench.run("pw sbu pullups off");
    assert_eq!(
        (switched_off.code, switched_off.stdout.as_str()),
        (ExitCode::Success, "pullups: off\n")
    );
}

/// The signal level on the serial console page: VIO off after the start, set to 1.8 V for a device with 1.8 V I/O,
/// and the SBU pins at the new level.
#[test]
fn book_output_vio() {
    check_transcript(
        "basic/serial_console/vio.txt",
        Scene::BootingBoard,
        &["pw vio status", "pw vio set 1.8", "pw sbu status"],
    );
}

/// Finding the level on the serial console page: nothing without the device's power, then its 3.3 V.
#[test]
fn book_output_vio_detect() {
    check_transcript(
        "basic/serial_console/vio_detect.txt",
        Scene::BootingBoard,
        &["pw vio detect", "pw power on", "pw vio detect"],
    );
}
