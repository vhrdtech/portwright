//! `pw power calibrate` (CLI-86): points from the dongle, the constants of a file, stored once and replaced on request.

use portwright_bench::{Bench, Scene};
use portwright_cli::exit::ExitCode;
use portwright_core::meter_calibration::{Point, Values, append};

/// Points of a board whose receptacle VBUS reads `offset_v` high and whose other values are right.
fn points(board: &str, offset_v: f64) -> Vec<Point> {
    [(5.0, 0.0), (5.0, 2.0), (20.0, 0.0), (20.0, 3.0)]
        .map(|(vbus, current_a)| {
            let reference = Values {
                vbus_in_v: vbus,
                plug_v: vbus,
                current_a,
            };
            Point {
                board: board.to_owned(),
                reference,
                nominal: Values {
                    vbus_in_v: vbus + offset_v,
                    ..reference
                },
            }
        })
        .to_vec()
}

#[test]
fn a_point_goes_into_the_file_with_the_board_it_is_of() {
    let dir = tempfile::tempdir().expect("a folder for the points");
    let file = dir.path().join("board.jsonl");
    let bench = Bench::new(Scene::Phone);
    let run = bench.run(&format!(
        "pw power calibrate point '{}' --vbus-in 5V --plug 4990mV --current 0 --format json",
        file.display()
    ));
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    let json: serde_json::Value = serde_json::from_str(&run.stdout).expect("point prints JSON");
    assert_eq!(json["point"], 1, "{json}");
    assert_eq!(json["reference"]["plug_v"], 4.99, "{json}");
    let kept = portwright_core::meter_calibration::load(&file).expect("the file is read back");
    assert_eq!(kept.len(), 1);
    assert_eq!(json["board"], kept[0].board.as_str());
    // one point is no calibration, and says so
    assert!(run.stderr.contains("no calibration yet"), "{run:?}");
}

#[test]
fn constants_are_stored_once_and_replaced_on_request() {
    let dir = tempfile::tempdir().expect("a folder for the points");
    let bench = Bench::new(Scene::Phone);
    let info = bench.run("pw device info --format json");
    let info: serde_json::Value = serde_json::from_str(&info.stdout).expect("info prints JSON");
    let uid = info["uid"].as_str().expect("info has the UID");
    let file_of = |name: &str, board: &str, offset_v: f64| {
        let file = dir.path().join(name);
        for point in points(board, offset_v) {
            append(&file, &point).expect("the point is written");
        }
        file.display().to_string()
    };
    let first = file_of("first.jsonl", uid, 0.02);
    let second = file_of("second.jsonl", uid, 0.03);
    let other = file_of("other.jsonl", "00", 0.02);

    let run = bench.run(&format!("pw power calibrate write '{other}'"));
    assert_eq!(run.code, ExitCode::Failure, "another board's: {run:?}");

    let run = bench.run(&format!("pw power calibrate write '{first}' --format json"));
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
    let json: serde_json::Value = serde_json::from_str(&run.stdout).expect("write prints JSON");
    assert_eq!(json["constants"]["vbus_in_offset_mv"], 20, "{json}");

    let run = bench.run(&format!("pw power calibrate write '{second}'"));
    assert_eq!(run.code, ExitCode::DeviceError, "{run:?}");
    assert!(run.stderr.contains("--replace"), "{run:?}");
    let run = bench.run(&format!("pw power calibrate write '{second}' --replace"));
    assert_eq!(run.code, ExitCode::Success, "{run:?}");
}

#[test]
fn show_says_what_the_points_leave_open() {
    let dir = tempfile::tempdir().expect("a folder for the points");
    let file = dir.path().join("board.jsonl");
    for point in &points("00", 0.02)[..2] {
        append(&file, point).expect("the point is written");
    }
    let bench = Bench::new(Scene::Phone);
    let show = format!("pw power calibrate show '{}'", file.display());
    let text = bench.run(&show);
    assert_eq!(text.code, ExitCode::Success, "{text:?}");
    let json = bench.run(&format!("{show} --format json"));
    let json: serde_json::Value = serde_json::from_str(&json.stdout).expect("show prints JSON");
    assert_eq!(json["vbus_offset_measured"], false, "{json}");
    let warnings = json["warnings"].as_array().expect("a list of warnings");
    // VBUS only near 5 V, no current offset at 20 V, one load
    assert_eq!(warnings.len(), 3, "{json}");
    for warning in warnings {
        let warning = warning.as_str().expect("a warning is text");
        assert!(text.stdout.contains(warning), "{warning}: {text:?}");
    }
}

#[test]
fn a_wrong_point_is_named_with_the_way_to_drop_it() {
    let dir = tempfile::tempdir().expect("a folder for the points");
    let file = dir.path().join("board.jsonl");
    let mut wrong = points("00", 0.02);
    wrong[3].reference.vbus_in_v = 2.0;
    for point in &wrong {
        append(&file, point).expect("the point is written");
    }
    let run = Bench::new(Scene::Phone).run(&format!(
        "pw power calibrate show '{}'",
        file.display()
    ));
    assert_eq!(run.code, ExitCode::Failure, "{run:?}");
    assert!(run.stderr.contains("points 3 and 4"), "{run:?}");
    assert!(run.stderr.contains("delete the line"), "{run:?}");
}
