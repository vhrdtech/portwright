//! The `pw` transcripts of the book's Scripting and Upkeep pages (`docs/basic/`), in `docs/generated/basic/`. Every
//! test here is named `book_output_*`, so that `just book-outputs` finds it.

use std::path::Path;
use std::time::Duration;

use portwright_bench::{Bench, LATEST_RELEASE, MockReleases, Scene, Slot};
use portwright_cli::exit::ExitCode;
use portwright_core::mock::OtherLine;
use portwright_core::mock::blank::{Fault, SimBoards};
use portwright_core::release::FIRST_FLASH_COMMAND;

use super::book::{check_bench, check_transcript};

/// Output formats and exit codes: the phone charging, its readings in each format, and failures.
#[test]
fn book_output_output_and_exit_codes() {
    check_transcript(
        "basic/output_and_exit_codes/json.txt",
        Scene::Phone,
        &["pw power meter", "pw power meter --format json"],
    );
    check_transcript(
        "basic/output_and_exit_codes/list.txt",
        Scene::Phone,
        &[
            "pw device list --format json",
            "pw device list --format jsonl",
        ],
    );
    check_transcript(
        "basic/output_and_exit_codes/jsonl.txt",
        Scene::Phone,
        &[
            "pw power watch --interval 500ms --count 3 --format jsonl",
            "pw power watch --interval 500ms --count 3 --format json",
        ],
    );
    check_transcript(
        "basic/output_and_exit_codes/errors.txt",
        Scene::Phone,
        &[
            "pw header vbus on --allow-voltage 30V",
            "pw --format json header vbus on --allow-voltage 30V",
        ],
    );
}

/// What a test needs to run a script: the stand-in `pw` and the script's path.
pub(super) fn script_paths(script: &str) -> (&'static Path, std::path::PathBuf) {
    // the script finds its tools in /usr/bin and /bin only: a missing jq fails the test, it never passes it
    assert!(
        ["/usr/bin/jq", "/bin/jq"]
            .iter()
            .any(|p| Path::new(p).exists()),
        "jq missing: the book's scripts need it in /usr/bin or /bin"
    );
    let stand_in = Path::new(env!("CARGO_BIN_EXE_bench_pw"));
    let file = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("scripts")
        .join(script);
    (stand_in, file)
}

/// The transcript of `./script args` on a fresh bench with `scene`, after a second bench printed the same. Lines of
/// a script follow each other without a person's pause.
pub(super) fn script_transcript(scene: Scene, script: &str, args: &[&str]) -> String {
    let (stand_in, file) = script_paths(script);
    let shown = std::iter::once(format!("./{script}"))
        .chain(args.iter().map(|a| (*a).to_owned()))
        .collect::<Vec<_>>()
        .join(" ");
    let run = || {
        Bench::new(scene)
            .with_pause(Duration::from_millis(200))
            .script(stand_in, &shown, &file, args)
    };
    let transcript = run();
    assert_eq!(transcript, run(), "two benches with {scene} print the same");
    transcript
}

/// The shell script page: the smoke test passes on the booting board with the default limit, and fails with a
/// limit under the board's inrush current.
#[test]
fn book_output_shell_script() {
    let pass = script_transcript(Scene::BootingBoard, "smoke.sh", &[]);
    assert!(pass.ends_with("PASS\n"), "{pass}");
    book_outputs::check("basic/shell_script/pass.txt", &pass);
    let fail = script_transcript(Scene::BootingBoard, "smoke.sh", &["0.3A"]);
    assert!(fail.ends_with("[exit 1]\n"), "{fail}");
    book_outputs::check("basic/shell_script/fail.txt", &fail);
}

/// The script's `pw` lines reach the bench in order and leave the board's power off, as the trap promises.
#[test]
fn smoke_script_leaves_the_power_off() {
    let (stand_in, file) = script_paths("smoke.sh");
    let bench = Bench::new(Scene::BootingBoard).with_pause(Duration::from_millis(200));
    bench.script(stand_in, "./smoke.sh", &file, &[]);
    let status = bench.run("pw power status --format json");
    let json: serde_json::Value = serde_json::from_str(&status.stdout).expect("status prints JSON");
    assert_eq!(json["plug"]["vbus"], "off", "{json}");
}

/// The firmware update page: the version, an update from the latest release, all dongles, offline, a checksum
/// mismatch, a build without a release key (CLI-61), and a firmware on an older API wire line (CLI-66).
#[test]
fn book_output_firmware_update() {
    check_transcript(
        "basic/firmware_update/version.txt",
        Scene::Phone,
        &["pw fw version", "pw fw version --format json"],
    );
    check_transcript(
        "basic/firmware_update/update.txt",
        Scene::Phone,
        &["pw fw update", "pw fw version"],
    );
    check_bench(
        "basic/firmware_update/all.txt",
        || Bench::with_dongles(&TWO_DONGLES),
        &["pw device list", "pw fw update --all"],
    );
    check_bench(
        "basic/firmware_update/offline.txt",
        || Bench::new(Scene::Phone).with_releases(MockReleases::new(LATEST_RELEASE).offline()),
        &["pw fw version", "pw fw update"],
    );
    check_bench(
        "basic/firmware_update/mismatch.txt",
        || {
            Bench::new(Scene::Phone)
                .with_releases(MockReleases::new(LATEST_RELEASE).with_corrupt_image())
        },
        &["pw fw update"],
    );
    check_bench(
        "basic/firmware_update/no_key.txt",
        || Bench::new(Scene::Phone).with_releases(MockReleases::new(LATEST_RELEASE).without_keys()),
        &["pw fw version", "pw fw update"],
    );
    check_bench(
        "basic/firmware_update/older_line.txt",
        || Bench::other_line(Scene::Phone, OtherLine::Previous),
        &[
            "pw device list",
            "pw fw version",
            "pw device info",
            "pw fw update",
            "pw fw version",
        ],
    );
}

/// The same page's boards without firmware (CLI-82).
#[test]
fn book_output_first_flash() {
    check_bench(
        "basic/firmware_update/first_flash.txt",
        || Bench::blank_boards(1).0,
        &["pw fw first-flash", "pw fw version"],
    );
    check_bench(
        "basic/firmware_update/first_flash_several.txt",
        || Bench::blank_boards(2).0,
        &["pw fw first-flash", "pw --device path:3-2.2 fw first-flash"],
    );
    check_bench(
        "basic/firmware_update/boot_button_later.txt",
        || Bench::blank_boards(1).0,
        &["pw fw first-flash --no-boot-button", "pw fw boot-button"],
    );
}

/// A board whose firmware update lost its power halfway, plugged in again (FW-100).
pub(super) fn interrupted_update() -> (Bench, SimBoards) {
    let (bench, boards) = Bench::blank_boards(1);
    let flashed = bench.run("pw fw first-flash");
    assert_eq!(flashed.code, ExitCode::Success, "{flashed:?}");
    let chip = boards.chip(0).expect("the bench has one board");
    // past the erase, inside the write
    chip.fail_at(40, Fault::PowerCut);
    let stopped = bench.run("pw fw update --force");
    assert_eq!(stopped.code, ExitCode::Failure, "{stopped:?}");
    assert!(
        stopped.stderr.contains(FIRST_FLASH_COMMAND),
        "{stopped:?}"
    );
    chip.power_cycle();
    (bench, boards)
}

/// The same page's way on after an interrupted update (FW-100).
#[test]
fn book_output_interrupted_update() {
    check_bench(
        "basic/firmware_update/interrupted.txt",
        || interrupted_update().0,
        &["pw fw update", "pw fw first-flash"],
    );
}

/// Two dongles on one computer: a phone on one, a board on the other, both labelled.
pub(super) const TWO_DONGLES: [Slot; 2] = [
    Slot {
        scene: Scene::Phone,
        label: "phone",
        usb_path: "3-2.1",
    },
    Slot {
        scene: Scene::BootingBoard,
        label: "board",
        usb_path: "3-1.4.1",
    },
];

/// The several dongles page: listing them, picking one, and labelling one.
#[test]
fn book_output_several_dongles() {
    let session = || {
        let bench = Bench::with_dongles(&TWO_DONGLES);
        [
            bench.transcript(&["pw device list", "pw power meter"]),
            bench.transcript(&[
                "pw --device 1 power meter",
                "pw --device board power meter",
                "pw --device 0035 power meter",
            ]),
            bench.transcript(&[
                "pw --device board device label rack-3 --notes \"nRF52 board, shelf 3\"",
                "pw --device board device label",
            ]),
        ]
    };
    let transcripts = session();
    assert_eq!(transcripts, session(), "two benches print the same");
    let names = ["list.txt", "select.txt", "label.txt"];
    for (name, transcript) in names.iter().zip(&transcripts) {
        book_outputs::check(&format!("basic/several_dongles/{name}"), transcript);
    }
}

/// Three dongles behind one hub, two labelled `rack-N`.
const RACK: [Slot; 3] = [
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
];

/// The several dongles page: the USB tree, and one command on a group of dongles.
#[test]
fn book_output_several_dongles_each() {
    let session = || {
        let tree = Bench::with_dongles(&TWO_DONGLES).transcript(&["pw device list --tree"]);
        let rack = Bench::with_dongles(&RACK);
        [
            tree,
            rack.transcript(&[
                "pw each 'rack-*' -- power status",
                "pw each '*' -- power on",
            ]),
            rack.transcript(&[
                "pw each '*' -- power frobnicate",
                "pw each 'spare-*' -- power status",
            ]),
        ]
    };
    let transcripts = session();
    assert_eq!(transcripts, session(), "two benches print the same");
    let names = ["tree.txt", "each.txt", "failed.txt"];
    for (name, transcript) in names.iter().zip(&transcripts) {
        book_outputs::check(&format!("basic/several_dongles/{name}"), transcript);
    }
}

/// A bench with several dongles numbers them in USB path order and gives each its own serial number.
#[test]
fn several_dongles_have_their_own_serials() {
    let bench = Bench::with_dongles(&TWO_DONGLES);
    let list = bench.run("pw device list --format json");
    let json: serde_json::Value = serde_json::from_str(&list.stdout).expect("list prints JSON");
    let dongles = json.as_array().expect("a list");
    assert_eq!(dongles.len(), 2, "{json}");
    assert_eq!(dongles[0]["path"], "3-1.4.1", "{json}");
    assert_eq!(dongles[0]["label"], "board", "{json}");
    assert_eq!(dongles[1]["label"], "phone", "{json}");
    assert_ne!(dongles[0]["serial"], dongles[1]["serial"], "{json}");
    let one = Bench::new(Scene::Phone).run("pw device list --format json");
    let one: serde_json::Value = serde_json::from_str(&one.stdout).expect("list prints JSON");
    assert_eq!(
        dongles[1]["serial"], one[0]["serial"],
        "the first slot keeps the serial of a bench with one dongle"
    );
}
