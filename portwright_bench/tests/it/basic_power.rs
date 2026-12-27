//! The Basic part's power and USB data pages (`docs/basic/`): their `pw` transcripts in `docs/generated/basic/`,
//! and the behaviour those pages promise.

use portwright_bench::{Bench, Scene};
use portwright_cli::exit::ExitCode;
use portwright_core::api::VbusState;
use std::time::Duration;

/// VBUS_SW has no current measurement, so `header vbus on` takes no `--trip`; its warning reaches `pw`'s stderr.
#[test]
fn header_vbus_on_warns_and_has_no_trip() {
    let bench = Bench::new(Scene::Phone);
    let trip = bench.run("pw header vbus on --trip 1A");
    assert_eq!(trip.code, ExitCode::BadArgs, "{trip:?}");
    let on = bench.run("pw header vbus on");
    assert_eq!(on.code, ExitCode::Success, "{on:?}");
    assert_eq!(on.stdout, "header vbus: on\n");
    assert!(
        on.stderr
            .contains("not a regulated 5 V supply (measured 4.96 V)"),
        "{on:?}"
    );
    let quiet = bench.run("pw -q header vbus on");
    assert!(quiet.stderr.is_empty(), "{quiet:?}");
}

/// What `pw` switches on stays on when it is done.
#[test]
fn outputs_stay_on_after_pw_exits() {
    let bench = Bench::new(Scene::Phone);
    for line in [
        "pw power on",
        "pw vio set 3.3V",
        "pw header relay on",
        "pw header vbus on",
    ] {
        let run = bench.run(line);
        assert_eq!(run.code, ExitCode::Success, "{run:?}");
    }
    bench.with_state(|s| {
        assert_eq!(s.plug_vbus, VbusState::On);
        assert_eq!(s.header_vbus, VbusState::On);
        assert!(s.relay);
    });
    let status = bench.run("pw power status");
    assert!(status.stdout.contains("on"), "{status:?}");
}

/// A time on the plug (API-89): shown, renewed, ended by a switch-on without one, and the plug off when it is over.
#[test]
fn power_on_for_a_time() {
    let bench = Bench::new(Scene::Phone);
    let run = |line: &str| {
        let run = bench.run(line);
        assert_eq!(run.code, ExitCode::Success, "{run:?}");
        run
    };
    let on = run("pw power on --for 10m");
    assert_eq!(on.stdout, "plug vbus: on   off in 10m\n");
    assert!(on.stderr.is_empty(), "{on:?}");
    assert!(run("pw power status").stdout.contains("off in"));

    let on = run("pw power on");
    assert_eq!(on.stdout, "plug vbus: on\n");
    assert!(on.stderr.contains("ended the time set earlier"), "{on:?}");
    assert!(run("pw power on").stderr.is_empty(), "nothing to end");

    run("pw power on --trip 3A --for 10m");
    let renewed = run("pw --format json power off-in 10s");
    let renewed: serde_json::Value = serde_json::from_str(&renewed.stdout).unwrap();
    assert_eq!(renewed["off_after_s"], 10);
    let status = run("pw power status");
    assert!(
        status.stdout.contains("auto, max 5.50 V / 3.000 A"),
        "the limits stay: {status:?}"
    );
    run("pw power watch --interval 1s --count 12");
    let status = run("pw --format json power status");
    let status: serde_json::Value = serde_json::from_str(&status.stdout).unwrap();
    assert_eq!(status["plug"]["vbus"], "time_up", "{status}");
    assert!(status["plug"]["off_after_s"].is_null(), "{status}");

    run("pw power on --for 10m");
    assert_eq!(run("pw power off-in never").stdout, "plug off in: never\n");
    for wrong in ["pw power on --for 25h", "pw power off-in 0s"] {
        assert_eq!(bench.run(wrong).code, ExitCode::BadArgs, "{wrong}");
    }
}

/// `pw pd source on --for`: the source ends when the time is over; `pw power off-in` renews it while the source runs.
#[test]
fn pd_source_on_for_a_time() {
    let bench = Bench::new(Scene::Phone);
    for line in [
        "pw power off",
        "pw pd source on --for 10m",
        "pw power off-in 1s",
        "pw power watch --interval 100ms --count 15",
    ] {
        let run = bench.run(line);
        assert_eq!(run.code, ExitCode::Success, "{run:?}");
    }
    bench.with_state(|s| {
        assert_eq!(s.pd_source, portwright_core::api::PdSource::Off);
        assert_eq!(s.plug_vbus, VbusState::TimeUp);
    });
}

/// Runs `setup` unrecorded on a fresh bench with `scene`, then each part's lines in turn on the same bench, and
/// checks each part's transcript against `docs/generated/<name>`, after a second bench printed the same.
fn check_session(scene: Scene, setup: &[&str], parts: &[(&str, &[&str])]) {
    let session = || {
        let bench = Bench::new(scene);
        for line in setup {
            bench.run(line);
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

/// Switching power: a development board that is not powered yet, switched on, power-cycled, and switched off.
#[test]
fn book_output_switching_power() {
    check_session(
        Scene::BootingBoard,
        &[],
        &[
            (
                "basic/switching_power/on.txt",
                &["pw power status", "pw power on", "pw power meter"],
            ),
            (
                "basic/switching_power/cycle.txt",
                &["pw power cycle --off 2s", "pw power meter"],
            ),
            (
                "basic/switching_power/off.txt",
                &["pw power off", "pw power cycle"],
            ),
        ],
    );
}

/// Switching power for a time: set with the switch-on, shown, renewed, and run out.
#[test]
fn book_output_switching_power_for_a_time() {
    let session = || {
        let bench = Bench::new(Scene::Phone);
        bench.run("pw power off");
        let set = bench.transcript(&[
            "pw power on --for 10m",
            "pw power off-in 30m",
            "pw power status",
        ]);
        bench.run("pw power off-in 1s");
        bench.run("pw power watch --interval 100ms --count 15");
        [set, bench.transcript(&["pw power status"])]
    };
    let [set, over] = session();
    assert_eq!([&set, &over], [&session()[0], &session()[1]]);
    book_outputs::check("basic/switching_power/for.txt", &set);
    book_outputs::check("basic/switching_power/time_up.txt", &over);
}

/// Measuring current: the phone's totals counted from a reset, and the meter as JSON lines for a script.
#[test]
fn book_output_measuring_current_more() {
    check_session(
        Scene::Phone,
        &[],
        &[
            (
                "basic/measuring_current/totals.txt",
                &[
                    "pw power totals --reset",
                    "pw power watch --interval 1s --count 3",
                    "pw power totals",
                ],
            ),
            (
                "basic/measuring_current/jsonl.txt",
                &["pw --format jsonl power watch --interval 1s --count 3"],
            ),
        ],
    );
}

/// Power from the header: VBUS_SW on and off, and the relay pressing a button.
#[test]
fn book_output_header_power() {
    check_session(
        Scene::BootingBoard,
        &[],
        &[
            (
                "basic/header_power/vbus.txt",
                &[
                    "pw header vbus status",
                    "pw header vbus on",
                    "pw power status",
                    "pw header vbus off",
                ],
            ),
            (
                "basic/header_power/relay.txt",
                &[
                    "pw header relay on",
                    "pw header relay off",
                    "pw header relay status",
                ],
            ),
        ],
    );
}

/// The hub: where `pw` finds Portwright's own microcontroller, on port 1 of the hub.
#[test]
fn book_output_hub() {
    check_session(
        Scene::Phone,
        &[],
        &[("basic/hub/path.txt", &["pw device list"])],
    );
}

/// Measuring current: a development board's first 200 ms after power-on, read every 20 ms, and the inrush peak
/// that only its totals caught.
#[test]
fn book_output_measuring_current_boot() {
    let lines = [
        "pw power on",
        "pw power watch --interval 20ms --count 10",
        "pw power totals",
    ];
    let session = || {
        Bench::new(Scene::BootingBoard)
            .with_pause(Duration::from_millis(20))
            .transcript(&lines)
    };
    let transcript = session();
    assert_eq!(transcript, session(), "two benches print the same");
    book_outputs::check("basic/measuring_current/boot.txt", &transcript);
}

/// The inrush of the booting board trips 0.3 A: `power on` says so itself and fails, and a trip delay lets it pass
/// (CLI-87, FW-114).
#[test]
fn power_on_tells_a_trip_and_a_trip_delay_avoids_it() {
    let bench = Bench::new(Scene::BootingBoard);
    let on = bench.run("pw power on --trip 0.3");
    assert_eq!(on.code, ExitCode::Failure, "{on:?}");
    assert!(
        on.stdout
            .starts_with("plug vbus: tripped (over-current)   peak 62"),
        "{on:?}"
    );
    let on = bench.run("pw power on --trip 0.3 --trip-delay 50ms --format json");
    assert_eq!(on.code, ExitCode::Success, "{on:?}");
    let status = bench.run("pw power status");
    assert!(
        status.stdout.contains("0.300 A / 1.65 W, trip delay 50 ms"),
        "{status:?}"
    );
    assert_eq!(bench.run("pw power cycle").code, ExitCode::Success);
    assert_eq!(
        bench.run("pw power on --trip-delay 50ms").code,
        ExitCode::BadArgs,
        "it needs --trip"
    );
    let boot = "pw settings set plug_vbus_at_boot auto --trip 0.3 --trip-delay 50ms";
    let boot = bench.run(boot);
    assert_eq!(boot.code, ExitCode::Success, "{boot:?}");
    assert!(boot.stdout.contains("trip delay 50 ms"), "{boot:?}");
}
