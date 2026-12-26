//! What other apps get with this crate: Scopewright links it for its firmware update and allows no bundled C but ring.

use std::process::Command;

/// The names of the crates that a user of portwright-core builds, with the `flags` of cargo.
fn crates(flags: &[&str]) -> Vec<String> {
    let output = Command::new(env!("CARGO"))
        .args(["tree", "-p", env!("CARGO_PKG_NAME"), "-e", "normal,build"])
        .args(["--prefix", "none", "--locked", "--offline"])
        .args(flags)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    let errors = String::from_utf8_lossy(&output.stderr);
    assert!(output.status.success(), "cargo tree: {errors}");
    let tree = String::from_utf8_lossy(&output.stdout);
    let names = tree.lines().filter_map(|line| line.split(' ').next());
    names.map(str::to_owned).collect()
}

#[test]
fn without_elf_no_decoder_is_built() {
    let crates = crates(&["--no-default-features"]);
    for banned in ["cnt_core", "defmt-decoder", "gimli", "ww_report"] {
        let found = crates.iter().any(|name| name == banned);
        assert!(!found, "{banned} is built without the feature elf");
    }
}

#[test]
fn https_brings_ring_and_no_cmake() {
    let crates = crates(&[]);
    assert!(crates.iter().any(|name| name == "ring"), "{crates:?}");
    for banned in ["aws-lc-rs", "aws-lc-sys", "cmake"] {
        let found = crates.iter().any(|name| name == banned);
        assert!(!found, "{banned} came back: see `cargo tree -i {banned}`");
    }
}
