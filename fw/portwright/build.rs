use std::path::PathBuf;
use std::{env, fs};

fn main() {
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    // Put memory.x on the linker search path (link.x from cortex-m-rt INCLUDEs it)
    fs::write(out.join("memory.x"), include_bytes!("memory.x")).unwrap();
    println!("cargo:rustc-link-search={}", out.display());
    println!("cargo:rerun-if-changed=memory.x");

    println!("cargo:rustc-link-arg=--nmagic");
    println!("cargo:rustc-link-arg=-Tlink.x");
    println!("cargo:rustc-link-arg=-Tdefmt.x");
    println!("cargo:rustc-link-arg=-Tcnt.x"); // counters index allocation (cnt crate)

    // GNU build id: the firmware's identity (memory.x keeps it in flash), a host finds the ELF by it
    println!("cargo:rustc-link-arg=--build-id=sha1");

    // Name, version, git commit and build time for ww_firmware_info::firmware_summary!() (device.firmware), with the
    // repository's version in place of this manifest's
    let version = repo_version();
    let (core, pre) = version.split_once('-').unwrap_or((&version, ""));
    let mut parts = core.split('.');
    let mut part = || {
        parts
            .next()
            .unwrap_or_else(|| panic!("version {version} is not X.Y.Z"))
            .to_owned()
    };
    let (major, minor, patch) = (part(), part(), part());
    for (key, value) in ww_firmware_info::build::facts() {
        let value = match key {
            "WW_FW_VERSION_MAJOR" => major.clone(),
            "WW_FW_VERSION_MINOR" => minor.clone(),
            "WW_FW_VERSION_PATCH" => patch.clone(),
            "WW_FW_VERSION_PRE" => pre.to_owned(),
            _ => value,
        };
        println!("cargo:rustc-env={key}={value}");
    }
    // the commit and dirty flag stay fresh, as ww_firmware_info::build::emit() keeps them
    if let Ok(out) = std::process::Command::new("git")
        .args(["rev-parse", "--git-dir"])
        .output()
        && out.status.success()
    {
        let dir = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        println!("cargo:rerun-if-changed={dir}/HEAD");
        println!("cargo:rerun-if-changed={dir}/index");
    }
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");

    // `swd_host`: the SWD host runs, feature `swd-host` on a board whose SBU path it knows. Rev B's is not built yet
    // (FW-97): there the feature changes nothing.
    println!("cargo::rustc-check-cfg=cfg(swd_host)");
    if env::var_os("CARGO_FEATURE_SWD_HOST").is_some()
        && env::var_os("CARGO_FEATURE_REV_A").is_some()
    {
        println!("cargo::rustc-cfg=swd_host");
    }
}

/// The repository's version, `[workspace.package] version` of its root Cargo.toml: the firmware and the CLI are
/// released together under one version (CLI-60, PKG-14), so the firmware reports that one.
fn repo_version() -> String {
    let root =
        PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"))
            .join("../../Cargo.toml");
    println!("cargo:rerun-if-changed={}", root.display());
    let text =
        fs::read_to_string(&root).unwrap_or_else(|e| panic!("reading {}: {e}", root.display()));
    let mut in_package = false;
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line == "[workspace.package]";
        } else if in_package
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "version"
        {
            return value.trim().trim_matches('"').to_owned();
        }
    }
    panic!("{} has no [workspace.package] version", root.display())
}
