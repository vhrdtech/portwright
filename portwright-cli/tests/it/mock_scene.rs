//! `PORTWRIGHT_MOCK=SCENE` (CLI-57): the binary built for tests has the `mock` feature through its dev-dependencies.

use super::portwright_with;

#[test]
fn phone_scene_shows_a_charging_phone() {
    let out = portwright_with(
        &["power", "meter", "--format", "json"],
        &[("PORTWRIGHT_MOCK", "phone")],
    );
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(0), "{stderr}");
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("meter prints JSON");
    let current_ma = json["current_ma"].as_f64().expect("a current");
    assert!((1300.0..1500.0).contains(&current_ma), "{json}");
    let again = portwright_with(
        &["power", "meter", "--format", "json"],
        &[("PORTWRIGHT_MOCK", "phone")],
    );
    assert_eq!(out.stdout, again.stdout, "a fresh scene reads the same");
}

#[test]
fn unknown_scene_names_the_scenes() {
    let out = portwright_with(&["device", "list"], &[("PORTWRIGHT_MOCK", "toaster")]);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(3), "{stderr}");
    assert!(
        stderr.contains("phone, booting-board, i2c-sensor"),
        "{stderr}"
    );
}
