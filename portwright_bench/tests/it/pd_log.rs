//! `pw pd log` against the phone scene, whose sink answers the PD source of the mock (CORE-14, CLI-55).

use portwright_bench::{Bench, SCENE_START, Scene};
use portwright_cli::exit::ExitCode;
use serde_json::Value;

/// The messages of a negotiation of the phone, in order.
const NEGOTIATION: [&str; 8] = [
    "source_capabilities",
    "good_crc",
    "request",
    "good_crc",
    "accept",
    "good_crc",
    "ps_rdy",
    "good_crc",
];

/// Logs a negotiation on a fresh bench: the records on stdout and the lines of the file.
fn negotiation() -> (Vec<Value>, Vec<Value>) {
    let bench = Bench::new(Scene::Phone);
    assert_eq!(bench.run("pw pd source on").code, ExitCode::Success);
    let run = bench.run("pw pd log --restart --for 1 --out pd.jsonl --format jsonl");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    let file = std::fs::read_to_string(bench.dir().join("pd.jsonl")).expect("the file is written");
    (records(&run.stdout), records(&file))
}

fn records(lines: &str) -> Vec<Value> {
    lines
        .lines()
        .map(|line| serde_json::from_str(line).unwrap_or_else(|e| panic!("`{line}`: {e}")))
        .collect()
}

#[test]
fn a_negotiation_is_logged_decoded() {
    let (screen, file) = negotiation();
    let messages: Vec<&Value> = screen.iter().filter(|r| r.get("event").is_none()).collect();
    let names: Vec<&str> = messages
        .iter()
        .filter_map(|r| r["decoded"]["header"]["type"].as_str())
        .collect();
    assert_eq!(names, NEGOTIATION);
    assert_eq!(
        messages,
        file.iter().collect::<Vec<_>>(),
        "the file has the messages, not the events"
    );
    let events: Vec<&str> = screen.iter().filter_map(|r| r["event"].as_str()).collect();
    assert_eq!(events, ["vbus", "attached", "vbus"]);
}

/// The computer's time goes evenly with the dongle's, and is the same on every run.
#[test]
fn both_clocks_are_on_every_message() {
    let (_, file) = negotiation();
    let start_us = u64::try_from(SCENE_START.as_micros()).expect("a date of this century");
    let offsets: Vec<u64> = file
        .iter()
        .map(|r| {
            let host_us = r["host_time_us"].as_u64().expect("a time");
            let device_us = r["device_time_us"].as_u64().expect("a time");
            assert!(host_us > start_us, "{r}");
            host_us - device_us
        })
        .collect();
    assert_eq!(offsets, [offsets[0]; NEGOTIATION.len()]);
    assert_eq!(negotiation().1, file);
}

#[test]
fn a_log_without_an_end_or_as_one_json_value_is_refused() {
    let bench = Bench::new(Scene::Phone);
    for (line, reason) in [
        ("pw pd log", "`--for SECONDS`"),
        ("pw pd log --for 1 --format json", "`--format jsonl`"),
        ("pw pd log --for=-1", "--for: "),
        ("pw pd log --for 1 --restart", "the PD source is off"),
    ] {
        let run = bench.run(line);
        assert_eq!(run.code, ExitCode::Failure, "{run:?}");
        assert!(run.stderr.contains(reason), "{run:?}");
        assert!(run.stdout.is_empty(), "{run:?}");
    }
}

#[test]
fn a_log_that_ends_and_never_ends_is_a_usage_error() {
    let run = Bench::new(Scene::Phone).run("pw pd log --follow --for 5");
    assert_eq!(run.code, ExitCode::BadArgs, "{run:?}");
    assert!(run.stderr.contains("cannot be used with"), "{run:?}");
}
