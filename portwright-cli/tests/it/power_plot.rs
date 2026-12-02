//! `power plot` (CLI-56) outside a terminal and with a bad window.

use super::portwright;

#[test]
fn refuses_a_pipe_before_looking_for_a_dongle() {
    let out = portwright(&["power", "plot"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("needs a terminal on stdout"), "{stderr}");
    assert!(stderr.contains("power watch --format jsonl"), "{stderr}");
    assert!(out.stdout.is_empty());
}

#[test]
fn refuses_json() {
    let out = portwright(&["--format", "json", "power", "plot"]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(1), "{stderr}");
    assert!(stderr.contains("draws charts"), "{stderr}");
}

#[test]
fn window_out_of_range_is_a_usage_error() {
    for window in ["50ms", "2h"] {
        let out = portwright(&["power", "plot", "--window", window]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{window}: {stderr}");
        assert!(stderr.contains("from 100ms to 1h"), "{stderr}");
    }
}

#[test]
fn help_names_the_keys() {
    let out = portwright(&["power", "plot", "--help"]);
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success());
    assert!(
        stdout.contains("q quits") && stdout.contains("pw power plot --samples"),
        "{stdout}"
    );
}
