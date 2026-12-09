//! Each bench scene driven through `pw`, as the book's transcripts are: the output is the same on every run.

mod book;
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

#[test]
fn power_measure_for_a_span_on_the_phone() {
    let transcript = stable_transcript(
        Scene::Phone,
        &[
            "pw power measure --for 500ms",
            "pw power measure --for 300ms --repeat 2",
        ],
    );
    insta::assert_snapshot!(transcript);
}

#[test]
fn power_measure_json_has_the_runs_and_their_mean() {
    let bench = Bench::new(Scene::Phone);
    let run = bench.run("pw power measure --for 300ms --repeat 2 --format json");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    let json: serde_json::Value = serde_json::from_str(&run.stdout).expect("stdout is JSON");
    assert_eq!(json["runs"].as_array().map(Vec::len), Some(2));
    let current = json["mean"]["mean_current_a"].as_f64().unwrap();
    assert!((1.3..1.5).contains(&current), "{json}");
    let time = json["mean"]["time_s"].as_f64().unwrap();
    assert!((0.3..0.5).contains(&time), "{json}");
}

#[test]
fn power_measure_passes_the_commands_exit_code_through() {
    let bench = Bench::new(Scene::Phone);
    let ok = bench.run("pw power measure -- true");
    assert_eq!(ok.code, ExitCode::Success, "{ok:?}");
    assert!(ok.stdout.contains("energy"), "{ok:?}");
    let failed = bench.run("pw power measure -- sh -c 'exit 7'");
    assert_eq!(failed.code, ExitCode::Command(7), "{failed:?}");
    assert!(
        failed.stdout.contains("energy"),
        "the result is printed too: {failed:?}"
    );
    let missing = bench.run("pw power measure -- no-such-command-here");
    assert_eq!(missing.code, ExitCode::Failure, "{missing:?}");
    assert!(missing.stderr.contains("cannot run"), "{missing:?}");
}

#[test]
fn power_measure_command_output_goes_to_stderr() {
    let bench = Bench::new(Scene::Phone);
    let run = bench.run("pw power measure --format json -- echo hello");
    assert!(!run.stdout.contains("hello"), "{run:?}");
    let json: serde_json::Value = serde_json::from_str(&run.stdout).expect("stdout is JSON");
    assert_eq!(json["runs"][0]["exit"], 0);
}

#[test]
fn power_measure_needs_a_command_or_a_span() {
    let bench = Bench::new(Scene::Phone);
    assert_eq!(bench.run("pw power measure").code, ExitCode::BadArgs);
    assert_eq!(
        bench.run("pw power measure --for 1s -- true").code,
        ExitCode::BadArgs
    );
}
