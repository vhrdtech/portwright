//! Each bench scene driven through `pw`, as the book's transcripts are: the output is the same on every run.

mod book;
mod book_automation;
mod book_scripting;

use portwright_bench::{Bench, Scene};
use portwright_cli::exit::ExitCode;

/// The transcript of `lines` on a fresh bench with `scene`, checked to come out the same on a second bench.
fn stable_transcript(scene: Scene, lines: &[&str]) -> String {
    let first = Bench::new(scene).transcript(lines);
    let second = Bench::new(scene).transcript(lines);
    assert_eq!(first, second, "two benches with {scene} print the same");
    first
}

#[test]
fn phone_charges() {
    let transcript = stable_transcript(
        Scene::Phone,
        &[
            "pw device list",
            "pw device info",
            "pw power status",
            "pw power meter",
            "pw power totals",
            "pw power watch --interval 500ms --count 4",
            "pw power totals",
        ],
    );
    insta::assert_snapshot!(transcript);
}

#[test]
fn phone_off_then_status_shows_off() {
    let bench = Bench::new(Scene::Phone);
    assert!(bench.run("pw power meter").stdout.contains("mA"));
    let off = bench.run("pw power off");
    assert_eq!(off.code, ExitCode::Success, "{off:?}");
    let status = bench.run("pw power status --format json");
    let json: serde_json::Value = serde_json::from_str(&status.stdout).expect("status prints JSON");
    assert_eq!(json["plug"]["vbus"], "off", "{json}");
    insta::assert_snapshot!(bench.transcript(&["pw power status", "pw power meter"]));
}

#[test]
fn booting_board_powers_up() {
    let transcript = stable_transcript(
        Scene::BootingBoard,
        &[
            "pw power status",
            "pw power on",
            "pw power watch --interval 100ms --count 12",
            "pw power totals",
        ],
    );
    insta::assert_snapshot!(transcript);
}

/// The board's console on the plug UART (CLI-20): its shell answers a piped line; the monitor and `sbu` show who
/// holds SBU.
#[test]
fn booting_board_console() {
    let transcript = stable_transcript(
        Scene::BootingBoard,
        &[
            "pw sbu status",
            "pw sbu orientation",
            "pw power on",
            "echo version | pw uart open --until '> '",
            "echo help | pw uart open --until '> ' --eol crlf",
            "pw sbu status",
            "pw uart break --for 100ms",
            "pw uart break --for 10s",
            "pw uart monitor --for 10ms",
            "pw sbu release",
            "pw uart break",
            "pw uart monitor --for 10ms",
            "pw sbu status",
        ],
    );
    insta::assert_snapshot!(transcript);
}

#[test]
fn i2c_sensor_draws_little() {
    let transcript = stable_transcript(
        Scene::I2cSensor,
        &[
            "pw power meter",
            "pw power totals --reset",
            "pw power cycle --off 500ms",
            "pw power watch --interval 1s --count 3",
            "pw power totals",
        ],
    );
    insta::assert_snapshot!(transcript);
}

#[test]
fn unknown_command_fails_like_the_binary() {
    let bench = Bench::new(Scene::Phone);
    let run = bench.run("pw power of");
    assert_eq!(run.code, ExitCode::BadArgs, "{run:?}");
    assert!(run.stdout.is_empty(), "{run:?}");
    assert!(run.stderr.contains("error"), "{run:?}");
}
