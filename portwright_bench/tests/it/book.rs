//! The book's `pw` transcripts, in `docs/generated/`: each test runs a page's command lines on a fresh bench and
//! checks the file the page includes. A stale file fails; `just book-outputs` writes them all again. Every test here
//! is named `book_output_*`, so that `just book-outputs` finds it; files go under the page's own path. A page that
//! plays a session as a terminal recording gets its `.cast` beside the transcript, from the same run.

use portwright_bench::{Bench, Scene};
use portwright_cli::exit::ExitCode;

/// Checks `docs/generated/<name>` against the transcript of `lines` on a fresh bench with `scene`, after a second
/// bench printed the same.
pub(super) fn check_transcript(name: &str, scene: Scene, lines: &[&str]) {
    let transcript = Bench::new(scene).transcript(lines);
    assert_eq!(
        transcript,
        Bench::new(scene).transcript(lines),
        "two benches with {scene} print the same"
    );
    book_outputs::check(name, &transcript);
}

/// Checks `docs/generated/<stem>.txt` and `<stem>.cast` against the transcript and the recording of `lines` on a
/// fresh bench with `scene`, after a second bench recorded the same.
fn check_recording(stem: &str, scene: Scene, lines: &[&str]) {
    let recording = Bench::new(scene).record(lines);
    assert_eq!(
        recording,
        Bench::new(scene).record(lines),
        "two benches with {scene} record the same"
    );
    book_outputs::check(&format!("{stem}.txt"), &recording.transcript);
    book_outputs::check(&format!("{stem}.cast"), &recording.cast);
}

#[test]
fn book_output_measuring_current() {
    check_recording(
        "basic/measuring_current/phone",
        Scene::Phone,
        &[
            "pw power meter",
            "pw power watch --interval 500ms --count 4",
            "pw power totals",
        ],
    );
}

#[test]
fn book_output_energy_per_operation() {
    check_transcript(
        "advanced/energy_per_operation/for.txt",
        Scene::Phone,
        &["pw power measure --for 500ms"],
    );
    check_transcript(
        "advanced/energy_per_operation/repeat.txt",
        Scene::Phone,
        &["pw power measure --for 300ms --repeat 3"],
    );
}

#[test]
fn book_output_cli_reference() {
    for page in portwright_cli::reference::pages() {
        book_outputs::check(&format!("reference/cli/{}.inc", page.name), &page.markdown);
    }
}

#[test]
fn book_output_exit_codes() {
    book_outputs::check(
        "reference/exit_codes/table.inc",
        &portwright_cli::reference::exit_codes(),
    );
    check_transcript(
        "reference/exit_codes/failures.txt",
        Scene::Phone,
        &[
            "pw --device nosuch info",
            "pw --format json --device nosuch info",
            "pw power frobnicate",
        ],
    );
}

/// Runs `setup` unrecorded on a fresh bench with `scene`, then each part's lines in turn on the same bench, and
/// checks each part's transcript against `docs/generated/<name>`, after a second bench printed the same. A page that
/// shows one session in several blocks takes one part per block.
pub(super) fn check_session(scene: Scene, setup: &[&str], parts: &[(&str, &[&str])]) {
    let session = || {
        let bench = Bench::new(scene);
        for line in setup {
            let run = bench.run(line);
            assert_eq!(run.code, ExitCode::Success, "setup `{line}`: {run:?}");
        }
        parts
            .iter()
            .map(|(_, lines)| bench.transcript(lines))
            .collect::<Vec<_>>()
    };
    let transcripts = session();
    assert_eq!(
        transcripts,
        session(),
        "two benches with {scene} print the same"
    );
    for ((name, _), transcript) in parts.iter().zip(&transcripts) {
        book_outputs::check(name, transcript);
    }
}

#[test]
fn book_output_index() {
    check_transcript("index/status.txt", Scene::Phone, &["pw power status"]);
}

/// The first hour: a phone on the plug with its power off, as after plugging both in.
#[test]
fn book_output_first_hour() {
    check_session(
        Scene::Phone,
        &["pw power off", "pw power totals --reset"],
        &[
            ("intro/first_hour/find.txt", &["pw device list", "pw info"]),
            (
                "intro/first_hour/power_on.txt",
                &["pw power status", "pw power on", "pw power meter"],
            ),
            (
                "intro/first_hour/watch.txt",
                &[
                    "pw power watch --interval 500ms --count 6",
                    "pw power totals",
                ],
            ),
            ("intro/first_hour/off.txt", &["pw power off"]),
        ],
    );
}

/// The limits page: the phone charging at about 1.4 A, a trip current under it, then one over it.
#[test]
fn book_output_limits() {
    check_session(
        Scene::Phone,
        &[],
        &[
            (
                "intro/limits/trip.txt",
                &["pw power on --trip 1A", "pw power status"],
            ),
            (
                "intro/limits/rearm.txt",
                &["pw power on --trip 2A", "pw power status"],
            ),
        ],
    );
}

/// Checks `docs/generated/<name>` against the transcript of `lines` on a fresh bench from `bench`, after a second
/// one printed the same.
pub(super) fn check_bench(name: &str, bench: impl Fn() -> Bench, lines: &[&str]) {
    let transcript = bench().transcript(lines);
    assert_eq!(
        transcript,
        bench().transcript(lines),
        "two benches print the same"
    );
    book_outputs::check(name, &transcript);
}

/// The header GPIO and ADC page: the analog channels on the phone scene.
#[test]
fn book_output_gpio_adc() {
    check_transcript(
        "basic/gpio_adc/adc.txt",
        Scene::Phone,
        &[
            "pw adc list",
            "pw adc read",
            "pw adc read vbus_in current",
            "pw adc read temperature --format json",
        ],
    );
}

/// The header pins section of the GPIO and ADC page: the header bank on a rev B dongle, H1 taken from the header
/// UART and given back.
#[test]
fn book_output_gpio_header() {
    check_transcript(
        "basic/gpio_adc/header.txt",
        Scene::Phone,
        &[
            "pw gpio status",
            "pw gpio write h3 high",
            "pw gpio mode h0 input --pull up",
            "pw gpio read h0 h3",
            "pw adc read h0",
            "pw gpio write h1 low",
            "pw gpio status",
            "pw gpio mode h1 off",
            "pw gpio mode h0 off",
            "pw adc read h0",
        ],
    );
}

/// The I2C page: scan the sensor board's bus, read its temperature register, write one, and what a missing device
/// and the empty header bus answer.
#[test]
fn book_output_i2c() {
    check_transcript(
        "basic/i2c/plug.txt",
        Scene::I2cSensor,
        &[
            "pw i2c scan",
            "pw i2c read 0x48 2 --reg 0x00",
            "pw i2c read 0x48 2 --reg 0x01 --format json",
            "pw i2c write 0x48 0x01 0x60 0xa0",
            "pw i2c read 0x50 1",
            "pw i2c scan --bus header",
        ],
    );
}

/// USB data: a board on the plug, powered and booted, its data cut and connected, then cycled with and without its
/// power while the host waits for it.
#[test]
fn book_output_usb_data() {
    check_session(
        Scene::BootingBoard,
        &["pw power on"],
        &[
            (
                "basic/usb_data/switch.txt",
                &["pw usb status", "pw usb disconnect", "pw usb connect"],
            ),
            (
                "basic/usb_data/cycle.txt",
                &["pw usb cycle --off 1s --wait 1209:0001"],
            ),
            (
                "basic/usb_data/with_power.txt",
                &["pw usb cycle --off 1s --with-power --wait 1209:0001"],
            ),
            (
                "basic/usb_data/timeout.txt",
                &["pw usb cycle --wait 1209:0002 --timeout 2s"],
            ),
        ],
    );
}

/// Timed power cuts: a board on the plug, powered, its VBUS cut after a delay and in short dropouts timed by the
/// dongle (FW-32). The plain cycle of the page is in `book_automation.rs`.
#[test]
fn book_output_power_cut_timed() {
    check_session(
        Scene::BootingBoard,
        &["pw power on"],
        &[
            (
                "advanced/power_cut_tests/after.txt",
                &["pw power cycle --off 200ms --after 1s"],
            ),
            (
                "advanced/power_cut_tests/pulse.txt",
                &["pw power pulse --off 100us"],
            ),
            (
                "advanced/power_cut_tests/pulse_json.txt",
                &["pw power pulse --off 5ms --after 1s --format json"],
            ),
        ],
    );
}

#[test]
fn book_output_hub() {
    check_transcript(
        "basic/hub/status.txt",
        Scene::Phone,
        &["pw hub status", "pw hub recover", "pw hub status"],
    );
}

/// The serial console page: the SBU pins, a board's shell on the plug UART as text and as JSON lines.
#[test]
fn book_output_serial_console() {
    check_session(
        Scene::BootingBoard,
        &[],
        &[
            (
                "basic/serial_console/sbu.txt",
                &["pw sbu status", "pw power on", "pw sbu orientation"],
            ),
            (
                "basic/serial_console/open.txt",
                &["echo version | pw uart open --until '> '"],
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
                &["pw sbu release", "pw uart break"],
            ),
        ],
    );
}
