//! Each bench scene driven through `pw`, as the book's transcripts are: the output is the same on every run.

mod basic_power;
mod bench_gate;
mod book;
mod book_advanced;
mod book_automation;
mod book_basic_io;
mod book_can;
mod book_debugging;
mod book_nomicon;
mod book_scripting;
mod bringup;
mod calibrate;
mod hwtest;
mod labs;
mod lock;
mod one_output;
mod pd_log;
mod variants;

use portwright_bench::{Bench, LATEST_RELEASE, MockReleases, Scene, Slot};
use portwright_cli::exit::ExitCode;
use portwright_core::mock::{OtherLine, OtherProtocol};
use portwright_core::release::{FIRST_FLASH_COMMAND, UPDATE_COMMAND};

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
fn cycle_of_an_off_plug_says_what_to_do() {
    let bench = Bench::new(Scene::Phone);
    assert_eq!(bench.run("pw power off").code, ExitCode::Success);
    let cycle = bench.run("pw power cycle");
    assert_eq!(cycle.code, ExitCode::DeviceError, "{cycle:?}");
    assert!(
        cycle
            .stderr
            .contains("nothing to cycle: switch it on first with `pw power on`"),
        "{cycle:?}"
    );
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
            "pw vio set 3.3",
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

/// `uart expect` waits for a boot log line (CLI-35): exit 0 on a match, 1 on a `--fail-on` line, 5 on timeout.
#[test]
fn booting_board_expect() {
    let bench = Bench::new(Scene::BootingBoard);
    assert_eq!(bench.run("pw vio set 3.3").code, ExitCode::Success);
    assert_eq!(bench.run("pw power on").code, ExitCode::Success);
    let ready = bench.run("pw uart expect 'radio: ready' --timeout 10s --power-cycle 100ms");
    assert_eq!(ready.code, ExitCode::Success, "{ready:?}");
    assert_eq!(ready.stdout, "radio: ready, channel 11\n");

    let bench = Bench::new(Scene::BootingBoard);
    assert_eq!(bench.run("pw vio set 3.3").code, ExitCode::Success);
    assert_eq!(bench.run("pw power on").code, ExitCode::Success);
    let regex = bench
        .run("pw uart expect --regex 'channel \\d+' --format jsonl --log boot.log --power-cycle");
    assert_eq!(regex.code, ExitCode::Success, "{regex:?}");
    let json: serde_json::Value = serde_json::from_str(regex.stdout.trim()).unwrap();
    assert_eq!(json["result"], "matched");
    assert_eq!(json["line"], "radio: ready, channel 11");

    let bench = Bench::new(Scene::BootingBoard);
    assert_eq!(bench.run("pw vio set 3.3").code, ExitCode::Success);
    assert_eq!(bench.run("pw power on").code, ExitCode::Success);
    let failed = bench.run("pw uart expect 'app: idle' --fail-on 'image ok' --power-cycle");
    assert_eq!(failed.code, ExitCode::Failure, "{failed:?}");
    assert!(failed.stdout.is_empty(), "{failed:?}");
    assert!(failed.stderr.contains("`image ok` matched"), "{failed:?}");

    let bench = Bench::new(Scene::BootingBoard);
    assert_eq!(bench.run("pw vio set 3.3").code, ExitCode::Success);
    assert_eq!(bench.run("pw power on").code, ExitCode::Success);
    let late = bench.run("pw uart expect 'never printed' --timeout 1500ms --power-cycle");
    assert_eq!(late.code, ExitCode::Timeout, "{late:?}");
    assert!(late.stderr.contains("timed out"), "{late:?}");
}

/// VIO is off after the start: a command on the SBU lines says what to run, and works after it.
#[test]
fn sbu_commands_say_to_set_vio() {
    let bench = Bench::new(Scene::I2cSensor);
    for line in [
        "pw i2c scan",
        "pw sbu pullups on",
        "pw gpio write sbu1 high",
        "echo version | pw uart open --until '> '",
    ] {
        let off = bench.run(line);
        assert_eq!(off.code, ExitCode::DeviceError, "{line}: {off:?}");
        assert_eq!(
            off.stderr,
            "portwright: error: VIO is off, so the SBU lines have no supply: set it to the target's level first, \
             e.g. `pw vio set 3.3`\n",
            "{line}"
        );
    }
    assert_eq!(bench.run("pw vio set 3.3").code, ExitCode::Success);
    assert_eq!(bench.run("pw i2c scan").code, ExitCode::Success);
}

/// The plug UART does not send to a target below VIO, and `pw` says so on stderr (FW-109).
#[test]
fn uart_warns_of_a_target_below_vio() {
    let bench = Bench::new(Scene::BootingBoard);
    bench.with_state(|s| s.target.lines_mv = Some([0, 1_800]));
    assert_eq!(bench.run("pw vio set 3.3").code, ExitCode::Success);
    assert_eq!(bench.run("pw power on").code, ExitCode::Success);
    let expect = "pw uart expect 'never printed' --timeout 1500ms";
    let low = bench.run(expect);
    assert_eq!(low.code, ExitCode::Timeout, "{low:?}");
    assert!(low.stderr.contains("level is below VIO"), "{low:?}");
    assert!(low.stderr.contains("`pw vio detect`"), "{low:?}");

    assert_eq!(bench.run("pw sbu release").code, ExitCode::Success);
    assert_eq!(bench.run("pw vio detect").code, ExitCode::Success);
    let fits = bench.run(expect);
    assert!(!fits.stderr.contains("warning"), "{fits:?}");
}

/// Every io stream prints one JSON object per line under `--format jsonl` and refuses `--format json` where it
/// cannot make one value (CLI-20): the records are what a script reads.
#[test]
fn io_streams_print_jsonl() {
    let bench = Bench::new(Scene::BootingBoard);
    assert_eq!(bench.run("pw vio set 3.3").code, ExitCode::Success);
    assert_eq!(bench.run("pw power on").code, ExitCode::Success);
    let streams = [
        "pw power watch --interval 100ms --count 3 --format jsonl",
        "echo version | pw uart open --until '> ' --format jsonl",
        "pw sbu status --format jsonl",
    ];
    for line in streams {
        let run = bench.run(line);
        assert_eq!(run.code, ExitCode::Success, "{line}: {run:?}");
        assert!(!run.stdout.is_empty(), "{line}: {run:?}");
        for record in run.stdout.lines() {
            let json: serde_json::Value = serde_json::from_str(record)
                .unwrap_or_else(|e| panic!("{line}: `{record}` is not JSON: {e}"));
            assert!(json.is_object(), "{line}: {record}");
        }
    }
    let version = bench.run("echo version | pw uart open --until '> ' --format jsonl");
    insta::assert_snapshot!(version.stdout);
    let json = bench.run("echo version | pw uart open --until '> ' --format json");
    assert_eq!(json.code, ExitCode::Failure, "{json:?}");
    assert!(json.stdout.is_empty(), "{json:?}");
}

/// `trace record` writes the file `trace view` reads (CLI-38): its stdout is the console under text, one JSON
/// record per line under jsonl, and refused under json; the view comes as a table, JSON, or an HTML page.
#[test]
fn trace_record_and_view() {
    let bench = Bench::new(Scene::SensorNode);
    assert_eq!(bench.run("pw vio set 3.3").code, ExitCode::Success);
    assert_eq!(bench.run("pw power on").code, ExitCode::Success);
    let refused = bench.run("pw trace record --for 1s --format json");
    assert_eq!(refused.code, ExitCode::Failure, "{refused:?}");
    assert!(refused.stdout.is_empty(), "{refused:?}");

    let run =
        bench.run("pw trace record --power-cycle --for 1500ms --out node.jsonl --format jsonl");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    let records: Vec<serde_json::Value> = run
        .stdout
        .lines()
        .map(|r| serde_json::from_str(r).unwrap_or_else(|e| panic!("`{r}` is not JSON: {e}")))
        .collect();
    assert_eq!(records[0]["kind"], "header", "{records:?}");
    assert!(records.iter().any(|r| r["kind"] == "meter"));
    assert!(
        records
            .iter()
            .any(|r| r["kind"] == "line" && r["text"] == "wake #1")
    );
    let file = std::fs::read_to_string(bench.dir().join("node.jsonl")).unwrap();
    assert_eq!(
        file.lines().count(),
        records.len(),
        "the file holds what stdout showed"
    );

    let text = bench.run("pw trace view node.jsonl");
    assert_eq!(text.code, ExitCode::Success, "{text:?}");
    assert!(text.stdout.contains("(before the first line)"), "{text:?}");
    assert!(text.stdout.contains("radio: tx 16 bytes"), "{text:?}");

    let json = bench.run("pw trace view node.jsonl --format json");
    assert_eq!(json.code, ExitCode::Success, "{json:?}");
    let view: serde_json::Value = serde_json::from_str(&json.stdout).unwrap();
    let spans = view["spans"].as_array().unwrap();
    assert!(
        spans[0]["text"].is_null(),
        "the span before the first line: {view}"
    );
    let tx = spans
        .iter()
        .find(|l| l["text"] == "radio: tx 16 bytes")
        .unwrap();
    assert_eq!(tx["span_s"], 0.04, "{tx}");
    assert!(tx["peak_a"].as_f64().unwrap() > 0.02, "{tx}");

    let html = bench.run("pw trace view node.jsonl --html node.html");
    assert_eq!(html.code, ExitCode::Success, "{html:?}");
    assert!(html.stdout.is_empty(), "{html:?}");
    let page = std::fs::read_to_string(bench.dir().join("node.html")).unwrap();
    assert!(page.starts_with("<!DOCTYPE html>"), "{page}");
    assert!(page.contains("radio: tx 16 bytes"));

    let missing = bench.run("pw trace view nosuch.jsonl");
    assert_eq!(missing.code, ExitCode::Failure, "{missing:?}");
    assert!(missing.stderr.contains("nosuch.jsonl"), "{missing:?}");
}

/// `uart pty` opens a pty, names it on stdout and ends at `--for`; the path differs on every run, so only its shape
/// is checked here (the round trip is `portwright-core`'s `pty_round_trip_through_the_header_loopback`).
#[cfg(unix)]
#[test]
fn uart_pty_names_its_path() {
    let bench = Bench::new(Scene::BootingBoard);
    let run = bench.run("pw uart pty --port header --for 50ms");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    assert!(run.stdout.trim().starts_with("/dev/"), "{run:?}");
    let jsonl = bench.run("pw uart pty --port header --for 50ms --format jsonl");
    assert_eq!(jsonl.code, ExitCode::Success, "{jsonl:?}");
    let json: serde_json::Value = serde_json::from_str(jsonl.stdout.trim()).unwrap();
    assert_eq!(json["port"], "header");
    // the dongle says which rate its divider settled on
    assert!(json["line"].as_str().unwrap().ends_with(" 8N1"), "{json}");
    assert!(
        json["path"].as_str().unwrap().starts_with("/dev/"),
        "{json}"
    );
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

fn rack() -> Bench {
    Bench::with_dongles(&[
        Slot {
            scene: Scene::Phone,
            label: "rack-1",
            usb_path: "3-1.1",
        },
        Slot {
            scene: Scene::BootingBoard,
            label: "rack-2",
            usb_path: "3-1.2",
        },
        Slot {
            scene: Scene::I2cSensor,
            label: "sensor",
            usb_path: "3-1.4",
        },
    ])
}

#[test]
fn each_runs_on_the_matching_labels_only() {
    let bench = rack();
    let run = bench.run("pw each 'RACK-*' -- power status");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    let lines: Vec<&str> = run.stdout.lines().collect();
    assert_eq!(lines.len(), 2, "{}", run.stdout);
    assert!(lines[0].starts_with("rack-1"), "{}", run.stdout);
    assert!(lines[1].starts_with("rack-2"), "{}", run.stdout);
    // the command really ran on each: the phone's VBUS is on, the board's is off
    assert!(lines[0].contains("on"), "{}", run.stdout);
    assert!(lines[1].contains("off"), "{}", run.stdout);
}

#[test]
fn each_respects_a_dongle_another_job_holds() {
    let bench = rack();
    let _job = bench.hold("ci job 45");
    let run = bench.run("pw --format jsonl each 'rack-*' -- power status");
    assert_eq!(run.code, ExitCode::Failure, "{run:?}");
    let records: Vec<serde_json::Value> = run
        .stdout
        .lines()
        .map(|l| serde_json::from_str(l).expect("a jsonl record"))
        .collect();
    assert_eq!(records.len(), 2, "{}", run.stdout);
    assert_eq!(records[0]["label"], "rack-1");
    assert_eq!(records[0]["exit_name"], "locked", "{}", records[0]);
    assert_eq!(records[1]["ok"], true, "{}", records[1]);
}

#[test]
fn each_changes_only_its_dongles() {
    let bench = rack();
    assert_eq!(
        bench.run("pw each 'rack-2' -- power on").code,
        ExitCode::Success
    );
    let run = bench.run("pw --format jsonl each '*' -- power status --format json");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    let records: Vec<serde_json::Value> = run
        .stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(records.len(), 3);
    assert_eq!(records[1]["label"], "rack-2");
    let status: serde_json::Value =
        serde_json::from_str(records[1]["stdout"].as_str().unwrap()).unwrap();
    assert!(status.to_string().contains("\"on\""), "{status}");
    assert_ne!(records[0]["stdout"], records[1]["stdout"]);
}

#[test]
fn each_json_has_a_record_per_dongle() {
    let bench = rack();
    let run = bench.run("pw --format json each 'rack-*' -- led identify");
    let records: Vec<serde_json::Value> = serde_json::from_str(&run.stdout).expect("json array");
    assert_eq!(records.len(), 2, "{}", run.stdout);
    for r in &records {
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(r["exit"], 0);
    }
    let jsonl = bench.run("pw --format jsonl each 'rack-*' -- led identify");
    assert_eq!(jsonl.stdout.lines().count(), 2);
}

#[test]
fn each_fails_when_one_run_fails() {
    let bench = rack();
    let run = bench.run("pw each 'rack-*' -- power frobnicate");
    assert_eq!(run.code, ExitCode::Failure, "{run:?}");
    assert_eq!(
        run.stdout.lines().count(),
        2,
        "a line per dongle: {}",
        run.stdout
    );
    assert!(run.stdout.contains("exit 2"), "{}", run.stdout);
    assert!(run.stderr.contains("2 of 2 failed"), "{}", run.stderr);
}

/// `settings reset` writes a note before it opens the dongle: the line of a failed run shows the error, whatever colour
/// or format the run has.
#[test]
fn each_shows_the_error_of_a_run_not_its_note() {
    let bench = rack();
    let _job = bench.hold("ci job 45");
    for options in ["", " --color always", " --format json"] {
        let run = bench.run(&format!("pw each 'rack-1' -- settings reset{options}"));
        assert_eq!(run.code, ExitCode::Failure, "{options}: {run:?}");
        assert!(run.stdout.contains("ci job 45"), "{options}: {run:?}");
        assert!(!run.stdout.contains("resetting"), "{options}: {run:?}");
        assert!(!run.stdout.contains("portwright:"), "{options}: {run:?}");
        assert!(!run.stdout.contains('\x1b'), "{options}: {run:?}");
    }
}

#[test]
fn each_without_a_match_is_no_device() {
    let bench = rack();
    let run = bench.run("pw each 'spare-*' -- power status");
    assert_eq!(run.code, ExitCode::NoDevice, "{run:?}");
    assert!(
        run.stderr.contains("rack-1, rack-2, sensor"),
        "{}",
        run.stderr
    );
    let nested = bench.run("pw each '*' -- each '*' -- power status");
    assert_ne!(nested.code, ExitCode::Success);
}

#[test]
fn device_list_tree_nests_dongles_under_their_hub() {
    let bench = rack();
    let run = bench.run("pw device list --tree");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    insta::assert_snapshot!(run.stdout);
    let json: serde_json::Value =
        serde_json::from_str(&bench.run("pw device list --tree --format json").stdout).unwrap();
    assert_eq!(
        json[0]["children"][0]["children"][0]["dongle"]["label"],
        "rack-1"
    );
    let jsonl = bench.run("pw device list --tree --format jsonl").stdout;
    assert!(
        jsonl.lines().all(|l| l.contains("\"hub\":\"3-1\"")),
        "{jsonl}"
    );
}

#[test]
fn fw_update_takes_the_latest_release_once() {
    let bench = Bench::new(Scene::Phone);
    let transcript = bench.transcript(&[
        "pw fw version",
        "pw fw update",
        "pw fw version",
        "pw fw update",
        "pw fw update --format json",
    ]);
    insta::assert_snapshot!(transcript);
    let forced = bench.run("pw fw update --force --format json");
    assert_eq!(forced.code, ExitCode::Success, "{forced:?}");
    let json: serde_json::Value = serde_json::from_str(&forced.stdout).expect("update prints JSON");
    assert_eq!(json["result"], "updated", "{json}");
    assert_eq!(json["release"], "v0.25.0", "{json}");
}

/// CLI-66: a dongle on the wire line before or after this pw's refuses every other command with what fixes it, and is
/// updated by this pw; the book's `older_line.txt` shows the older one.
#[test]
fn fw_update_brings_another_line_to_this_line() {
    for (other, line, listed_as, fix) in [
        (OtherLine::Previous, "older", "older", UPDATE_COMMAND),
        // the USB descriptors have no wire version, so a newer line shows only on connecting
        (OtherLine::Next, "newer", "this_host", "update pw"),
    ] {
        let bench = Bench::other_line(Scene::Phone, other);
        let refused = bench.run("pw power status");
        assert_eq!(refused.code, ExitCode::DeviceError, "{refused:?}");
        assert!(refused.stderr.contains(fix), "{refused:?}");
        let listed = bench.run("pw device list --format json");
        let json: serde_json::Value = serde_json::from_str(&listed.stdout).unwrap();
        assert_eq!(json[0]["api_line"], listed_as, "{json}");
        let update = bench.run("pw fw update --format json");
        assert_eq!(update.code, ExitCode::Success, "{update:?}");
        let json: serde_json::Value = serde_json::from_str(&update.stdout).unwrap();
        assert_eq!(json["old_api"]["line"], line, "{json}");
        assert_eq!(json["new_api"]["line"], "this_host", "{json}");
        let after = bench.run("pw power status");
        assert_eq!(after.code, ExitCode::Success, "{after:?}");
        let json: serde_json::Value =
            serde_json::from_str(&bench.run("pw fw version --format json").stdout).unwrap();
        assert_eq!(json["api_line"], "this_host", "{json}");
    }
}

/// A firmware whose protocol is not this pw's refuses each command, also an update, with what fixes it (CLI-66).
#[test]
fn another_protocol_says_what_to_update() {
    for (protocol, side, fix) in [
        (
            OtherProtocol::Older,
            "firmware is too old for this pw",
            FIRST_FLASH_COMMAND,
        ),
        (
            OtherProtocol::BeforeHello,
            "firmware is too old for this pw",
            FIRST_FLASH_COMMAND,
        ),
        (
            OtherProtocol::Newer,
            "firmware is newer than this pw",
            "update pw",
        ),
        (
            OtherProtocol::Unreadable,
            "cannot tell which side is older",
            "update pw first",
        ),
    ] {
        let bench = Bench::other_protocol(protocol);
        for args in ["pw power status", "pw fw update"] {
            let refused = bench.run(args);
            assert_eq!(refused.code, ExitCode::DeviceError, "{refused:?}");
            for part in [side, fix] {
                assert!(refused.stderr.contains(part), "{part}: {refused:?}");
            }
        }
    }
}

/// The firmware is for rev B only (FW-47): a rev A board is refused before it reboots, also with `--force`, and the
/// message says which release it stays on.
#[test]
fn fw_update_refuses_a_rev_a_board() {
    let bench = Bench::new(Scene::Phone);
    bench.with_state(|s| s.revision = "A".to_owned());
    for args in ["pw fw update", "pw fw update --force"] {
        let refused = bench.run(args);
        assert_eq!(refused.code, ExitCode::DeviceError, "{refused:?}");
        for named in ["revision A", "rev-a-final", "v0.38.0"] {
            assert!(refused.stderr.contains(named), "{named}: {refused:?}");
        }
        bench.with_state(|s| assert!(s.reboots.is_empty(), "{:?}", s.reboots));
    }
}

/// CLI-61: a release is signed for one board revision. A dongle that reports another one, or none, is refused before it
/// reboots, also with `--force`; a file, which is signed for none, is still written.
#[test]
fn fw_update_refuses_a_release_for_another_revision() {
    use portwright_core::mock::release::mock_firmware_elf;
    let elf = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(elf.path(), mock_firmware_elf([0, 26, 0])).unwrap();
    for (revision, named) in [
        (
            "C",
            "the board is revision C, and the release is for revision B",
        ),
        ("", "does not tell the board's revision"),
    ] {
        let bench = Bench::new(Scene::Phone);
        bench.with_state(move |s| s.revision = revision.to_owned());
        for line in ["pw fw update", "pw fw update --force", "pw fw update --all"] {
            let refused = bench.run(line);
            assert_eq!(refused.code, ExitCode::DeviceError, "{refused:?}");
            let told = format!("{}{}", refused.stdout, refused.stderr);
            assert!(told.contains(named), "{named}: {refused:?}");
        }
        bench.with_state(|s| assert!(s.reboots.is_empty(), "{:?}", s.reboots));
        let written = bench.run(&format!("pw fw update {}", elf.path().display()));
        assert_eq!(written.code, ExitCode::Success, "{written:?}");
    }
}

/// An old release offered as the latest: `pw`, released together with the firmware, says that it is newer.
#[test]
fn a_latest_release_older_than_pw_is_warned_about() {
    let word = "the latest release v0.25.0 is older than this pw (0.26.0)";
    for (pw_version, warns) in [("0.26.0", true), ("0.25.0", false)] {
        let bench = Bench::new(Scene::Phone).with_pw_version(pw_version);
        let updated = bench.run("pw fw update");
        assert_eq!(updated.code, ExitCode::Success, "{updated:?}");
        assert_eq!(updated.stderr.contains(word), warns, "{updated:?}");

        let blank = Bench::blank_boards(1).0.with_pw_version(pw_version);
        let flashed = blank.run("pw fw first-flash");
        assert_eq!(flashed.code, ExitCode::Success, "{flashed:?}");
        assert_eq!(flashed.stderr.contains(word), warns, "{flashed:?}");
    }
}

/// FW-104: a board without a boot page, or with one of another flash layout, is refused before it reboots, and the
/// message names the way over. An ELF that is no stamped image is refused as well.
#[test]
fn fw_update_refuses_another_flash_layout() {
    use portwright_core::image::PageInfo;
    let bench = Bench::new(Scene::Phone);
    let other = PageInfo {
        layout: 2,
        version: 1,
    };
    for (boot_page, named) in [
        (None, "has no boot page"),
        (Some(other), "for flash layout 2"),
    ] {
        bench.with_state(move |s| s.boot_page = boot_page);
        let refused = bench.run("pw fw update --force");
        assert_eq!(refused.code, ExitCode::DeviceError, "{refused:?}");
        for named in [named, "nothing was written", FIRST_FLASH_COMMAND] {
            assert!(refused.stderr.contains(named), "{named}: {refused:?}");
        }
    }
    bench.with_state(|s| {
        assert!(s.reboots.is_empty(), "{:?}", s.reboots);
        s.boot_page = None;
    });
    let version = bench.run("pw fw version");
    assert!(version.stdout.contains("boot page none"), "{version:?}");
}

/// A board that runs from the device on its plug refuses `power on` and says why (FW-102), until the device stops.
#[test]
fn power_on_refused_while_the_device_supplies() {
    let bench = Bench::new(Scene::Phone);
    bench.with_state(|s| s.boot_from_plug(5_000));
    let refused = bench.run("pw power on");
    assert_eq!(refused.code, ExitCode::DeviceError, "{refused:?}");
    assert!(
        refused
            .stderr
            .contains("the device on the plug supplies VBUS"),
        "{refused:?}"
    );
    bench.with_state(|s| s.set_plug_supply(0));
    let on = bench.run("pw power on");
    assert_eq!(on.code, ExitCode::Success, "{on:?}");
}

/// A device that holds plug VBUS above the computer's: a power cycle ends off, and `power on` names both voltages
/// (FW-112).
#[test]
fn power_on_refused_toward_the_computer() {
    let bench = Bench::new(Scene::BootingBoard);
    let on = bench.run("pw power on");
    assert_eq!(on.code, ExitCode::Success, "{on:?}");
    bench.with_state(|s| s.set_plug_supply(12_000));
    let cycle = bench.run("pw power cycle");
    assert_eq!(cycle.code, ExitCode::DeviceError, "{cycle:?}");
    assert!(cycle.stderr.contains("above the computer's"), "{cycle:?}");
    let show = bench.run("pw power status --format json");
    assert!(show.stdout.contains("reverse_power"), "{show:?}");
    let refused = bench.run("pw power on");
    assert_eq!(refused.code, ExitCode::DeviceError, "{refused:?}");
    assert!(
        refused
            .stderr
            .contains("the device has plug VBUS at 12 V, above the computer's"),
        "{refused:?}"
    );
    let set = bench.run("pw settings set plug_vbus_reverse_margin 0.5V");
    assert_eq!(set.code, ExitCode::DeviceError, "{set:?}");
    let set = bench.run("pw settings set plug_vbus_reverse_margin 1.5V");
    assert_eq!(set.stdout, "plug_vbus_reverse_margin  1.5 V\n", "{set:?}");
}

#[test]
fn fw_update_all_goes_through_every_dongle() {
    let bench = Bench::with_dongles(&book_scripting::TWO_DONGLES);
    let transcript = bench.transcript(&[
        "pw --device 1 fw update",
        "pw fw update --all",
        "pw fw update --all --format jsonl",
    ]);
    insta::assert_snapshot!(transcript);
}

#[test]
fn fw_update_refuses_a_checksum_mismatch() {
    let bench = Bench::new(Scene::Phone)
        .with_releases(MockReleases::new(LATEST_RELEASE).with_corrupt_image());
    let refused = bench.run("pw fw update --format json");
    assert_eq!(refused.code, ExitCode::Failure, "{refused:?}");
    assert!(refused.stdout.is_empty(), "{refused:?}");
    // nothing was written: the dongle still runs the scene's firmware
    let version = bench.run("pw fw version --format json");
    let json: serde_json::Value =
        serde_json::from_str(&version.stdout).expect("version prints JSON");
    assert_eq!(json["version"], "0.24.0", "{json}");
}

/// CLI-61: a release `pw` cannot trust is refused for an update and a first flash, with nothing written.
#[test]
fn fw_update_refuses_a_release_it_cannot_trust() {
    use portwright_boot::image::{FLASH_START, IMAGE_END};
    const FLASH_BYTES: usize = (IMAGE_END - FLASH_START) as usize;
    let releases = || MockReleases::new(LATEST_RELEASE);
    let old = MockReleases::new([0, 24, 0]);
    for (releases, named) in [
        (releases().without_keys(), "this build has no release key"),
        (
            releases().unsigned(),
            "no signature (`portwright-fw-standard-0.25.0.elf.minisig`)",
        ),
        (
            releases().with_signature_of(&old),
            "the signature does not match the image",
        ),
        // the old release whole, only its names are the new ones
        (
            releases().with_files_of(&old),
            "the signature is for `portwright firmware file=portwright-fw-standard-0.24.0.elf variant=standard version=0.24.0",
        ),
        (
            releases().with_image_of([0, 24, 0]),
            "the image says it is version 0.24.0",
        ),
    ] {
        let bench = Bench::new(Scene::Phone).with_releases(releases.clone());
        for line in ["pw fw update", "pw fw update --force", "pw fw update --all"] {
            let refused = bench.run(line);
            assert_eq!(refused.code, ExitCode::Failure, "{refused:?}");
            assert!(refused.stdout.is_empty(), "{refused:?}");
            assert!(refused.stderr.contains(named), "{named}: {refused:?}");
        }
        bench.with_state(|s| assert!(s.reboots.is_empty(), "{:?}", s.reboots));

        let (blank, boards) = Bench::blank_boards(1);
        let chip = boards.chip(0).unwrap();
        let flash = || chip.rom().memory(FLASH_START, FLASH_BYTES);
        let before = flash();
        let refused = blank.with_releases(releases).run("pw fw first-flash");
        assert_eq!(refused.code, ExitCode::Failure, "{refused:?}");
        assert!(refused.stderr.contains(named), "{named}: {refused:?}");
        assert!(flash() == before, "{named}: the flash changed");
        assert_eq!(chip.option_writes(), 0);
    }
}

#[test]
fn fw_version_says_that_the_latest_release_cannot_be_checked() {
    let bench =
        Bench::new(Scene::Phone).with_releases(MockReleases::new(LATEST_RELEASE).without_keys());
    let version = bench.run("pw fw version");
    assert_eq!(version.code, ExitCode::Success, "{version:?}");
    assert!(
        version
            .stdout
            .contains("not trusted: this build has no release key"),
        "{version:?}"
    );
    assert!(!version.stdout.contains("pw fw update"), "{version:?}");
}

/// An old release, its signature still valid, offered as the latest: a dongle on a newer firmware keeps it.
#[test]
fn fw_update_does_not_go_back_to_an_older_release() {
    let bench = Bench::new(Scene::Phone).with_releases(MockReleases::new([0, 23, 0]));
    let kept = bench.run("pw fw update");
    assert_eq!(kept.code, ExitCode::Success, "{kept:?}");
    assert!(
        kept.stdout
            .contains("newer than the latest release v0.23.0"),
        "{kept:?}"
    );
    let json: serde_json::Value =
        serde_json::from_str(&bench.run("pw fw update --format json").stdout).unwrap();
    assert_eq!(json["result"], "newer", "{json}");
    bench.with_state(|s| assert!(s.reboots.is_empty(), "{:?}", s.reboots));
    // the person can still ask for it
    let forced = bench.run("pw fw update --force --format json");
    assert_eq!(forced.code, ExitCode::Success, "{forced:?}");
    let json: serde_json::Value = serde_json::from_str(&forced.stdout).unwrap();
    assert_eq!(json["new"]["version"], "0.23.0", "{json}");
}

/// A file the person names is written without a key and without a release, and stderr says it is not signed.
#[test]
fn a_local_firmware_is_written_and_named_as_not_signed() {
    use portwright_core::mock::release::mock_firmware_elf;
    let elf = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(elf.path(), mock_firmware_elf([0, 26, 0])).unwrap();
    let path = elf.path().display();
    let releases = MockReleases::new(LATEST_RELEASE).without_keys();
    let bench = Bench::new(Scene::Phone).with_releases(releases.clone());
    let written = bench.run(&format!("pw fw update {path}"));
    assert_eq!(written.code, ExitCode::Success, "{written:?}");
    let word = format!("{path} is not a signed release: no signature is checked");
    assert!(written.stderr.contains(&word), "{written:?}");

    let blank = Bench::blank_boards(1).0.with_releases(releases);
    let flashed = blank.run(&format!("pw fw first-flash {path} --format json"));
    assert_eq!(flashed.code, ExitCode::Success, "{flashed:?}");
    assert!(flashed.stderr.contains(&word), "{flashed:?}");
    let json: serde_json::Value = serde_json::from_str(&flashed.stdout).unwrap();
    assert_eq!(json["release"], serde_json::Value::Null, "{json}");
}

#[test]
fn first_flash_of_a_blank_board() {
    let (bench, boards) = Bench::blank_boards(1);
    insta::assert_snapshot!(bench.transcript(&[
        "pw fw version",
        "pw fw first-flash",
        "pw fw version",
        "pw fw first-flash",
        "pw fw boot-button",
    ]));
    assert_eq!(boards.chip(0).unwrap().option_writes(), 1);
}

#[test]
fn first_flash_json_has_what_was_read_back() {
    let (bench, _boards) = Bench::blank_boards(1);
    let run = bench.run("pw fw first-flash --format json");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    let json: serde_json::Value = serde_json::from_str(&run.stdout).unwrap();
    insta::assert_snapshot!(serde_json::to_string_pretty(&json).unwrap());
}

#[test]
fn first_flash_never_picks_between_boards() {
    let (bench, boards) = Bench::blank_boards(2);
    insta::assert_snapshot!(bench.transcript(&["pw fw first-flash"]));
    let serial = boards.chip(1).unwrap().rom().serial();
    let picked = bench.run(&format!(
        "pw --device {serial} fw first-flash --format json"
    ));
    assert_eq!(picked.code, ExitCode::Success, "{picked:?}");
    let json: serde_json::Value = serde_json::from_str(&picked.stdout).unwrap();
    assert_eq!(json["serial"], serial.as_str(), "{json}");
}

#[test]
fn a_skipped_boot_button_is_set_later() {
    let (bench, boards) = Bench::blank_boards(1);
    insta::assert_snapshot!(bench.transcript(&[
        "pw fw first-flash --no-boot-button",
        "pw fw boot-button",
        "pw fw boot-button --format json",
    ]));
    assert_eq!(boards.chip(0).unwrap().option_writes(), 1);
}

#[test]
fn first_flash_refuses_a_protected_chip() {
    let (bench, boards) = Bench::blank_boards(1);
    // RDP level 1
    boards.chip(0).unwrap().set_optr(0xFFFF_FEBB);
    insta::assert_snapshot!(bench.transcript(&["pw fw first-flash"]));
    assert_eq!(boards.chip(0).unwrap().option_writes(), 0);
}

/// An interrupted update leaves the board in its bootloader (FW-100): the update that finds no dongle names the way on,
/// however the board is asked for.
#[test]
fn an_interrupted_update_names_the_first_flash() {
    let (bench, boards) = book_scripting::interrupted_update();
    let serial = boards.chip(0).unwrap().rom().serial();
    for args in [
        "pw fw update".to_owned(),
        "pw fw update --all".to_owned(),
        format!("pw --device {serial} fw update"),
    ] {
        let missing = bench.run(&args);
        assert_eq!(missing.code, ExitCode::NoDevice, "{missing:?}");
        for named in [FIRST_FLASH_COMMAND, serial.as_str()] {
            assert!(missing.stderr.contains(named), "{named}: {missing:?}");
        }
    }
    let flashed = bench.run("pw fw first-flash");
    assert_eq!(flashed.code, ExitCode::Success, "{flashed:?}");
    assert_eq!(boards.chip(0).unwrap().option_writes(), 1);
}

#[test]
fn fw_offline_says_it_could_not_check() {
    let bench = Bench::new(Scene::Phone).with_releases(MockReleases::new(LATEST_RELEASE).offline());
    let version = bench.run("pw fw version --format json");
    assert_eq!(version.code, ExitCode::Success, "{version:?}");
    let json: serde_json::Value =
        serde_json::from_str(&version.stdout).expect("version prints JSON");
    assert_eq!(json["latest"], serde_json::Value::Null, "{json}");
    assert!(
        json["latest_error"]
            .as_str()
            .is_some_and(|e| e.contains("network is unreachable")),
        "{json}"
    );
    insta::assert_snapshot!(bench.transcript(&["pw fw version", "pw fw update"]));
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

/// `pw device reset-cause --clear` says on stderr what it cleared, through the host's stderr like every diagnostic.
#[test]
fn reset_cause_clear_says_so_on_stderr() {
    let bench = Bench::new(Scene::Phone);
    let run = bench.run("pw device reset-cause --clear");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    assert_eq!(
        run.stderr, "portwright: crash record and boot counter cleared\n",
        "{run:?}"
    );
}

/// `pw debug pin` names the nets of a B153B (FW-92): one without an MCU pin is a usage error, and a board of another
/// revision, whose nets are on other pins, is refused.
#[test]
fn debug_pin_names_are_the_b153bs() {
    let bench = Bench::new(Scene::Phone);
    let b = bench.run("pw debug pin get PWR_EN");
    assert_eq!(b.code, ExitCode::Success, "{b:?}");
    assert!(b.stdout.starts_with("PB13 PWR_EN: "), "{b:?}");
    let relay = bench.run("pw debug pin get RELAY_EN");
    assert_eq!(relay.code, ExitCode::BadArgs, "{relay:?}");
    assert!(relay.stdout.is_empty(), "{relay:?}");
    assert!(
        relay
            .stderr
            .contains("\"RELAY_EN\" is not a net of the B153B"),
        "{relay:?}"
    );
    let pins = bench.run("pw debug pins --format jsonl");
    assert!(pins.stdout.contains(r#""net":"CP_PWM""#), "{pins:?}");

    bench.with_state(|s| s.revision = "A".to_owned());
    for line in ["pw debug pin set PWR_EN high", "pw debug pins"] {
        let a = bench.run(line);
        assert_ne!(a.code, ExitCode::Success, "{a:?}");
        assert!(a.stderr.contains("board revision \"A\""), "{a:?}");
    }
    let typo = bench.run("pw debug pin get NOPE");
    assert_eq!(typo.code, ExitCode::BadArgs, "{typo:?}");
}

/// A setting `pw debug pin set` cannot take is a usage error on `pw`'s stderr, JSON under `--format json`.
#[test]
fn debug_pin_set_reports_a_bad_setting_on_its_stderr() {
    let bench = Bench::new(Scene::Phone);
    let text = bench.run("pw debug pin set PA5 high low");
    assert_eq!(text.code, ExitCode::BadArgs, "{text:?}");
    assert!(text.stderr.contains("a level is given once"), "{text:?}");
    let json = bench.run("pw --format json debug pin set PA5 high low");
    let e: serde_json::Value = serde_json::from_str(json.stderr.trim()).expect("a JSON error");
    assert_eq!(e["error"]["exit"], "bad_args", "{e}");
}

/// Meter lines of a `trace record --format jsonl` run.
fn meter_records(stdout: &str) -> Vec<serde_json::Value> {
    stdout
        .lines()
        .map(|r| {
            serde_json::from_str::<serde_json::Value>(r).unwrap_or_else(|e| panic!("`{r}`: {e}"))
        })
        .filter(|r| r["kind"] == "meter")
        .collect()
}

/// `trace record --every 10ms` keeps every reading (API-71): 3 s give 300, none missed.
#[test]
fn trace_record_every_10ms_keeps_every_reading() {
    let bench = Bench::new(Scene::SensorNode);
    assert_eq!(bench.run("pw vio set 3.3").code, ExitCode::Success);
    assert_eq!(bench.run("pw power on").code, ExitCode::Success);
    let run = bench.run("pw trace record --every 10ms --for 3s --format jsonl");
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    assert!(!run.stderr.contains("missed"), "{}", run.stderr);
    let readings = meter_records(&run.stdout);
    assert_eq!(readings.len(), 300, "{}", run.stderr);
}
