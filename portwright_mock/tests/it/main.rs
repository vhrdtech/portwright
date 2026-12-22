//! The mock stays usable without the host library's dependencies (CORE-35).

use std::process::Command;

/// Crates a user of the mock alone must not get: USB, HTTP and what `portwright-core` reads files with. `toml` is not
/// here: `wire_weaver_client` and the API's macros bring it.
const BANNED: [&str; 13] = [
    "chrono",
    "cnt_core",
    "defmt-decoder",
    "minisign",
    "minisign-verify",
    "nusb",
    "portwright-core",
    "probe-rs",
    "rustix",
    "ruzstd",
    "serde_json",
    "ureq",
    "ww_report",
];

/// Crates that compile C in a build script, so a build dependency counts too.
const C_BUILD: [&str; 6] = ["aws-lc-rs", "aws-lc-sys", "bindgen", "cc", "cmake", "ring"];

/// The banned crates in this crate's tree along `edges`, by name.
fn found(edges: &str, banned: &[&str]) -> Vec<String> {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "-p", env!("CARGO_PKG_NAME"), "-e", edges])
        .args(["--prefix", "none", "--locked", "--offline"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    let tree = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "cargo tree: {errors}");
    let packages: Vec<&str> = tree
        .lines()
        .filter_map(|line| line.split(' ').next())
        .collect();
    assert!(packages.contains(&"wire_weaver_client"), "{tree}");
    let found = packages.iter().filter(|p| banned.contains(*p));
    found.map(|p| (*p).to_owned()).collect()
}

#[test]
fn no_dependency_of_the_host_library() {
    let none = Vec::<String>::new();
    let help = "came back: see `cargo tree -p portwright_mock -i NAME`";
    assert_eq!(found("normal", &BANNED), none, "{help}");
    assert_eq!(found("normal,build", &C_BUILD), none, "{help}");
}
