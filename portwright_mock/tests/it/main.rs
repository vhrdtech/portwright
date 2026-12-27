//! The mock stays usable without the host library's dependencies (CORE-35).

use std::process::Command;

/// Crates a user of the mock alone must not get: USB, HTTP and what `portwright-core` reads files with. `toml` is not
/// here: `wire_weaver_client` and the API's macros bring it.
const BANNED: [&str; 12] = [
    "chrono",
    "cnt_core",
    "defmt-decoder",
    "minisign",
    "minisign-verify",
    "nusb",
    "portwright-core",
    "probe-rs",
    "ruzstd",
    "serde_json",
    "ureq",
    "ww_report",
];

/// Banned but for one user: on Linux `wire_weaver_client` reads the clock of its holds with it.
const RUSTIX: (&str, &str) = ("rustix", "wire_weaver_client");

/// Crates that compile C in a build script, so a build dependency counts too.
const C_BUILD: [&str; 6] = ["aws-lc-rs", "aws-lc-sys", "bindgen", "cc", "cmake", "ring"];

/// The names `cargo tree` prints for this crate with `args`.
fn tree(args: &[&str]) -> Vec<String> {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "-p", env!("CARGO_PKG_NAME")])
        .args(args)
        .args(["--prefix", "none", "--locked", "--offline"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    let tree = String::from_utf8_lossy(&output.stdout);
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "cargo tree: {errors}");
    tree.lines()
        .filter_map(|line| line.split(' ').next())
        .map(str::to_owned)
        .collect()
}

/// The banned crates in this crate's tree along `edges`, by name.
fn found(edges: &str, banned: &[&str]) -> Vec<String> {
    let mut packages = tree(&["-e", edges]);
    assert!(
        packages.iter().any(|p| p == "wire_weaver_client"),
        "{packages:?}"
    );
    packages.retain(|p| banned.contains(&p.as_str()));
    packages
}

#[test]
fn no_dependency_of_the_host_library() {
    let none = Vec::<String>::new();
    let help = "came back: see `cargo tree -p portwright_mock -i NAME`";
    assert_eq!(found("normal", &BANNED), none, "{help}");
    assert_eq!(found("normal,build", &C_BUILD), none, "{help}");
}

#[test]
fn rustix_comes_from_wire_weaver_only() {
    let (rustix, user) = RUSTIX;
    // the crate itself, then who depends on it; nothing where the platform's tree has none
    let users = tree(&["-e", "normal", "-i", rustix, "--depth", "1"]);
    let others: Vec<_> = users
        .iter()
        .filter(|p| *p != rustix && *p != user)
        .collect();
    assert!(others.is_empty(), "{rustix} came back: {others:?}");
}
