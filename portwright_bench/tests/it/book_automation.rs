//! The `pw` transcripts of the book's Automation pages (`docs/advanced/`), in `docs/generated/advanced/`. Every test
//! here is named `book_output_*`, so that `just book-outputs` finds it. The pages' Python outputs come from
//! `portwright-py/tests/test_book_adv_automation.py`.

use std::time::Duration;

use portwright_bench::{Bench, Scene};

use super::book::check_transcript;
use super::book_scripting::{script_paths, script_transcript};

/// The continuous integration page: the hardware check passes on the booting board with the default limits, and
/// fails with an idle limit under the board's idle current.
#[test]
fn book_output_ci_runner() {
    let pass = script_transcript(Scene::BootingBoard, "hil.sh", &[]);
    assert!(pass.ends_with("PASS\n"), "{pass}");
    book_outputs::check("advanced/ci_runner/pass.txt", &pass);
    let fail = script_transcript(Scene::BootingBoard, "hil.sh", &["800", "40"]);
    assert!(fail.ends_with("FAIL\n[exit 1]\n"), "{fail}");
    assert!(fail.contains("ok    peak"), "{fail}");
    book_outputs::check("advanced/ci_runner/fail.txt", &fail);
}

/// The hardware check powers the board up from off, whatever state the last job left, and leaves it off.
#[test]
fn hil_script_starts_from_off_and_leaves_the_power_off() {
    let (stand_in, file) = script_paths("hil.sh");
    let bench = Bench::new(Scene::BootingBoard).with_pause(Duration::from_millis(200));
    // the last job left the board powered for a minute
    bench.run("pw power on");
    bench.wait(Duration::from_secs(60));
    let out = bench.script(stand_in, "./hil.sh", &file, &[]);
    // a board powered from off shows its inrush as the peak
    assert!(out.contains("ok    peak  6"), "{out}");
    let status = bench.run("pw power status --format json");
    let json: serde_json::Value = serde_json::from_str(&status.stdout).expect("status prints JSON");
    assert_eq!(json["plug"]["vbus"], "off", "{json}");
}

/// The hardware check fails when Portwright cuts the board's power, even with limits the board stays under.
#[test]
fn hil_script_fails_on_a_trip() {
    let out = script_transcript(Scene::Phone, "hil.sh", &["5000", "5000"]);
    assert!(out.contains("FAIL  Portwright cut the power"), "{out}");
    assert!(out.ends_with("FAIL\n[exit 1]\n"), "{out}");
}

/// The workflow on the page runs the script this crate tests through the action, with the limits the page names.
#[test]
fn ci_workflow_runs_the_tested_script() {
    let (_, workflow) = script_paths("hil.yml");
    let workflow = std::fs::read_to_string(workflow).expect("the workflow is readable");
    assert!(
        workflow.contains("uses: vhrdtech/portwright/action@"),
        "{workflow}"
    );
    assert!(workflow.contains("run: ci/hil.sh 800 50"), "{workflow}");
    assert!(workflow.contains("device: board"), "{workflow}");
    for kept in ["current.jsonl", "totals.json"] {
        assert!(workflow.contains(kept), "the workflow keeps {kept}");
    }
}

/// The action's inputs are the ones the page's workflow passes, and its steps install, lock and upload in order.
#[test]
fn action_has_the_inputs_the_workflow_uses() {
    let action = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../action/action.yml");
    let action = std::fs::read_to_string(action).expect("the action is readable");
    for input in ["run:", "device:", "lock-wait:", "artifacts:", "install:"] {
        assert!(action.contains(&format!("\n  {input}")), "input {input}");
    }
    let steps = [
        "cargo install --locked",
        "pw device lock --",
        "actions/upload-artifact",
    ];
    let at: Vec<_> = steps.iter().map(|s| action.find(s).expect(s)).collect();
    assert!(
        at.is_sorted(),
        "install, lock, upload in this order: {at:?}"
    );
}

/// The power-cut page: a power cut of the phone.
#[test]
fn book_output_power_cut_tests() {
    check_transcript(
        "advanced/power_cut_tests/cycle.txt",
        Scene::Phone,
        &[
            "pw power cycle --off 1s",
            "pw power watch --interval 250ms --count 4",
        ],
    );
}

/// The hot-plug script after `pw power on` and the board's boot: the transcript of `./hotplug.sh` with `args`, after a
/// second bench printed the same.
fn hotplug_transcript(args: &[&str]) -> String {
    let (stand_in, file) = script_paths("hotplug.sh");
    let shown = std::iter::once("./hotplug.sh")
        .chain(args.iter().copied())
        .collect::<Vec<_>>()
        .join(" ");
    let run = || {
        let bench = Bench::new(Scene::BootingBoard).with_pause(Duration::from_millis(200));
        bench.run("pw power on");
        bench.wait(Duration::from_secs(2));
        bench.script(stand_in, &shown, &file, args)
    };
    let transcript = run();
    assert_eq!(transcript, run(), "two benches print the same");
    transcript
}

/// The hot-plug section: the board's USB device comes back after each of five cuts of its data lines.
#[test]
fn book_output_hotplug() {
    let out = hotplug_transcript(&["1209:0001", "5"]);
    assert!(out.ends_with("1209:0001 came back 5 times\n"), "{out}");
    assert_eq!(out.matches("listed again after").count(), 5, "{out}");
    book_outputs::check("advanced/power_cut_tests/hotplug.txt", &out);
}

/// The hot-plug script stops at the first round whose device does not come back, with exit code 1.
#[test]
fn hotplug_script_fails_when_the_device_does_not_come_back() {
    let out = hotplug_transcript(&["1209:0002", "3"]);
    assert!(
        out.contains("round 1: 1209:0002 did not come back within 5 s"),
        "{out}"
    );
    assert!(out.ends_with("[exit 1]\n"), "{out}");
}

/// The energy page: the totals around one start-up of the board.
#[test]
fn book_output_energy_per_operation() {
    let bench = || {
        Bench::new(Scene::BootingBoard).transcript(&[
            "pw power totals --reset",
            "pw power on",
            "pw power watch --interval 500ms --count 3",
            "pw power totals --format json",
        ])
    };
    let transcript = bench();
    assert_eq!(transcript, bench(), "two benches print the same");
    book_outputs::check("advanced/energy_per_operation/totals.txt", &transcript);
}
