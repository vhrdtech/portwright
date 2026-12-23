use portwright_boot::image::{
    FirmwareVariant, HEADER_START, IMAGE_START, VARIANT_START, VERSION_START, variant_record,
    version_record,
};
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
    println!("cargo:rustc-link-arg=-Tboot_page.x");
    println!("cargo:rustc-link-arg=-Tdefmt.x");
    println!("cargo:rustc-link-arg=-Tcnt.x"); // counters index allocation (cnt crate)

    // GNU build id: the firmware's identity (memory.x keeps it in flash), a host finds the ELF by it
    println!("cargo:rustc-link-arg=--build-id=sha1");

    // Name, version, git commit and build time for ww_firmware_info::firmware_summary!() (device.firmware), with the
    // repository's version in place of this manifest's
    let version = repo_version();
    // DAP_Info names it to a debugger
    println!("cargo:rustc-env=REPO_VERSION={version}");
    let has = |feature: &str| env::var_os(format!("CARGO_FEATURE_{feature}")).is_some();
    // a build with single features is neither: no release takes it, and `pw` reads that it cannot tell
    let variant = match (has("STANDARD"), has("LAB")) {
        (true, false) => Some(FirmwareVariant::Standard),
        (false, true) => Some(FirmwareVariant::Lab),
        _ => None,
    };
    if let Some(variant) = variant {
        // `device.firmware_variant`
        println!("cargo:rustc-env=FIRMWARE_VARIANT={variant}");
    }
    let mut script = boot_page_sections(&version, variant);
    if has("NET") && has("CAN") {
        // refused at the link and not by the compiler: `just fw-lint` checks every feature together
        script.push_str(
            "ASSERT(0, \"no firmware variant has both `net` (standard) and `can` (lab): build with one of them\")\n",
        );
    }
    // not into memory.x: lld takes the one in the current directory first
    fs::write(out.join("boot_page.x"), script).unwrap();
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
}

/// The boot page, room for the image header and the version and variant records behind it (a release is checked with
/// them, CLI-61) as linker script data, so bins and examples get them alike.
fn boot_page_sections(version: &str, variant: Option<FirmwareVariant>) -> String {
    let mut header_area = [0xFF; (IMAGE_START - HEADER_START) as usize];
    let record = version_record(version)
        .unwrap_or_else(|| panic!("version {version} does not fit the version record"));
    header_area[(VERSION_START - HEADER_START) as usize..][..record.len()].copy_from_slice(&record);
    if let Some(record) = variant.map(variant_record) {
        header_area[(VARIANT_START - HEADER_START) as usize..][..record.len()]
            .copy_from_slice(&record);
    }
    let quads = |bytes: &[u8]| -> String {
        bytes
            .as_chunks::<8>()
            .0
            .iter()
            .map(|b| format!("    QUAD({:#018x})\n", u64::from_le_bytes(*b)))
            .collect()
    };
    format!(
        "SECTIONS\n{{\n  .boot_page :\n  {{\n{}  }} > BOOT_PAGE\n  .image_header :\n  {{\n{}  }} > HEADER\n}} INSERT BEFORE .vector_table;\n",
        quads(portwright_boot::BOOT_PAGE),
        quads(&header_area),
    )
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
