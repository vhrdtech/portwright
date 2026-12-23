//! Build-time helpers that are not part of any shipped crate: man pages and shell completions generated straight
//! from the same [`clap::Command`] the binary parses with, for `cargo deb` / `cargo generate-rpm` to pick up as
//! package assets (PKG-3), the udev rule they install, and the firmware assets of a GitHub release (PKG-14) with their
//! signature (CLI-61).
//!
//! Run via `just package`, `just fw-release`, `just fw-sign` and `just fw-check`; `xtask` is not installed anywhere.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use clap::{CommandFactory, Parser, Subcommand};
use portwright_cli::cli::Cli;
use portwright_cli::completion;
use portwright_core::release;
use portwright_core::signature::{self, RELEASE_KEYS, ReleaseKey};
use portwright_core::udev;

/// The two names the same executable is installed under.
const NAMES: [&str; 2] = ["portwright", "pw"];

#[derive(Parser)]
struct Args {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Write one man page per command/subcommand (portwright.1, portwright-device.1, ...)
    Man {
        #[arg(default_value = "target/dist/man")]
        out_dir: PathBuf,
    },
    /// Write bash, zsh and fish completions for `portwright` and `pw`
    Completions {
        #[arg(default_value = "target/dist/completions")]
        out_dir: PathBuf,
    },
    /// Write the udev rule the packages install: what `pw udev generate` prints
    UdevRule {
        #[arg(default_value = "target/dist/udev")]
        out_dir: PathBuf,
    },
    /// Write a release's firmware assets: `portwright-fw-X.Y.Z.elf` and its `.sha256`, X.Y.Z the workspace version
    FwRelease {
        /// The release tag, refused unless it is `vX.Y.Z` of the workspace version
        #[arg(long)]
        tag: String,
        /// The firmware ELF a release build wrote
        #[arg(default_value = "fw/portwright/target/thumbv6m-none-eabi/release/portwright")]
        elf: PathBuf,
        #[arg(long, default_value = "target/dist/fw")]
        out_dir: PathBuf,
    },
    /// Sign the image `fw-release` wrote: `portwright-fw-X.Y.Z.elf.minisig`, on the maintainer's computer only
    ///
    /// Asks for the key's password. Refuses a checkout that is not exactly the tag, and a key that is not in
    /// `portwright_core::signature::RELEASE_KEYS`: `pw` would refuse the signature.
    FwSign {
        /// The release tag, refused unless it is `vX.Y.Z` of the workspace version
        #[arg(long)]
        tag: String,
        /// The minisign secret key file, protected by a password; `-` reads it from stdin, a pipe from `keepassxc-cli`
        #[arg(long)]
        key: PathBuf,
        #[arg(long, default_value = "target/dist/fw")]
        out_dir: PathBuf,
    },
    /// Check a release's three firmware files as `pw fw update` does, before the release is published
    FwCheck {
        /// The release tag, refused unless it is `vX.Y.Z` of the workspace version
        #[arg(long)]
        tag: String,
        /// Where the files were downloaded to
        #[arg(long, default_value = "target/dist/fw-check")]
        dir: PathBuf,
    },
}

fn main() -> anyhow::Result<()> {
    match Args::parse().command {
        Command::Man { out_dir } => man(&out_dir),
        Command::Completions { out_dir } => completions(&out_dir),
        Command::UdevRule { out_dir } => udev_rule(&out_dir),
        Command::FwRelease { tag, elf, out_dir } => fw_release(&tag, &elf, &out_dir),
        Command::FwSign { tag, key, out_dir } => fw_sign(&tag, &key, &out_dir),
        Command::FwCheck { tag, dir } => fw_check(&tag, &dir),
    }
}

/// The workspace version, when `tag` is its tag.
fn version_of(tag: &str) -> anyhow::Result<semver::Version> {
    let version: semver::Version = env!("CARGO_PKG_VERSION").parse()?;
    anyhow::ensure!(
        tag == format!("v{version}"),
        "tag {tag} is not the workspace version v{version}"
    );
    Ok(version)
}

fn read(path: &Path) -> anyhow::Result<Vec<u8>> {
    std::fs::read(path).with_context(|| format!("reading {}", path.display()))
}

/// The bytes of a firmware ELF that passes the checks `pw fw update` makes before it writes: segments inside the
/// flash, a valid header, and `version` in the image itself, so that an older build is not released as this one.
fn read_firmware(elf: &Path, version: &semver::Version) -> anyhow::Result<Vec<u8>> {
    let bytes = read(elf)?;
    release::release_image(&bytes, &elf.display().to_string(), version)?;
    Ok(bytes)
}

/// Checks the tag and the image, then writes the image and its checksum file under the names `pw fw update` looks
/// for (`portwright_core::release`). A signature from an earlier run is removed: it is of another image.
fn fw_release(tag: &str, elf: &Path, out_dir: &Path) -> anyhow::Result<()> {
    let version = version_of(tag)?;
    let bytes = read_firmware(elf, &version)?;
    let (elf_name, checksum_name) = release::asset_names(&version);
    std::fs::create_dir_all(out_dir)?;
    let old_signature = out_dir.join(release::signature_name(&elf_name));
    match std::fs::remove_file(&old_signature) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            return Err(e).with_context(|| format!("removing {}", old_signature.display()));
        }
        _ => {}
    }
    std::fs::write(out_dir.join(&elf_name), &bytes)?;
    std::fs::write(
        out_dir.join(&checksum_name),
        release::checksum_file(&elf_name, &bytes),
    )?;
    println!(
        "xtask: wrote {elf_name} and {checksum_name} to {}",
        out_dir.display()
    );
    Ok(())
}

/// Signs the image in `out_dir` with the secret key in `key`, and writes the signature next to it.
fn fw_sign(tag: &str, key: &Path, out_dir: &Path) -> anyhow::Result<()> {
    let version = version_of(tag)?;
    ensure_keys(RELEASE_KEYS)?;
    ensure_checkout_is(tag)?;
    let (elf_name, _) = release::asset_names(&version);
    let bytes = read_firmware(&out_dir.join(&elf_name), &version)?;
    let statement = signature::statement(&elf_name, &version);
    // what the password is asked for, before it is asked
    println!("xtask: signing `{statement}`");
    let checksum = release::checksum_file(&elf_name, &bytes);
    print!("xtask: SHA-256 {checksum}");
    let secret = secret_key(key)?;
    let (signature, signed_by) = sign(&secret, &bytes, &statement, RELEASE_KEYS)?;
    let name = release::signature_name(&elf_name);
    std::fs::write(out_dir.join(&name), signature)?;
    println!(
        "xtask: wrote {name} to {}, key {signed_by}",
        out_dir.display()
    );
    Ok(())
}

/// The secret key in the file `key`, or from stdin for `-`: a program that pipes it in has asked for its own password
/// by then. The key's password is asked on the terminal.
fn secret_key(key: &Path) -> anyhow::Result<minisign::SecretKey> {
    let text = if key.as_os_str() == "-" {
        std::io::read_to_string(std::io::stdin()).context("reading the secret key from stdin")?
    } else {
        std::fs::read_to_string(key)
            .with_context(|| format!("reading the secret key {}", key.display()))?
    };
    anyhow::ensure!(
        !text.is_empty(),
        "no secret key on stdin: the program before the pipe failed"
    );
    minisign::SecretKeyBox::from_string(&text)
        .and_then(|sealed| sealed.into_secret_key(None))
        .context("opening the secret key")
}

/// Checks the firmware files of the release `tag` in `dir`, as `pw` will once it is published.
fn fw_check(tag: &str, dir: &Path) -> anyhow::Result<()> {
    let version = version_of(tag)?;
    ensure_keys(RELEASE_KEYS)?;
    let signed_by = check(&version, dir, RELEASE_KEYS)?;
    println!("xtask: {tag} can be published: all three files are there, signed by key {signed_by}");
    Ok(())
}

/// The name of the key among `accepted` that signed the firmware files of release `version` in `dir`.
fn check(version: &semver::Version, dir: &Path, accepted: &[ReleaseKey]) -> anyhow::Result<String> {
    let (elf_name, checksum_name) = release::asset_names(version);
    let elf = read(&dir.join(&elf_name))?;
    let checksum = read(&dir.join(checksum_name))?;
    let signature = read(&dir.join(release::signature_name(&elf_name)))?;
    let checked = release::check_files(accepted, version, &elf, &checksum, &signature)
        .context("pw would refuse this release")?;
    Ok(checked.signed_by)
}

fn ensure_keys(keys: &[ReleaseKey]) -> anyhow::Result<()> {
    anyhow::ensure!(
        !keys.is_empty(),
        "RELEASE_KEYS in portwright-core/src/signature.rs is empty: no pw would accept the signature"
    );
    Ok(())
}

/// The signature file of `image` with `statement`, and the name of the key among `accepted` that `pw` checks it with.
fn sign(
    secret: &minisign::SecretKey,
    image: &[u8],
    statement: &str,
    accepted: &[ReleaseKey],
) -> anyhow::Result<(String, String)> {
    let kind = secret.algorithm();
    anyhow::ensure!(
        kind == minisign::KeyAlgorithm::Ed25519,
        "the secret key is an {kind} key, and pw accepts only Ed25519 ones: `minisign -G -E` makes one"
    );
    let signature = minisign::sign(None, secret, image, Some(statement), None)
        .context("signing the image")?
        .into_string();
    // the check `pw` makes, so a signature it would refuse is never uploaded
    let key = signature::verify(accepted, image, &signature, statement)
        .context("pw would refuse this signature")?;
    Ok((signature, key.name.clone().into_owned()))
}

/// Refuses to go on unless the checkout is the commit of `tag`, without changes.
fn ensure_checkout_is(tag: &str) -> anyhow::Result<()> {
    let changes = git(&["status", "--porcelain"])?;
    anyhow::ensure!(
        changes.is_empty(),
        "the checkout has uncommitted changes:\n{changes}"
    );
    let head = git(&["rev-parse", "HEAD"])?;
    let tag_commit = format!("refs/tags/{tag}^{{commit}}");
    let tagged = git(&["rev-parse", "--verify", &tag_commit])?;
    anyhow::ensure!(
        head == tagged,
        "the checkout is at {head}, tag {tag} is {tagged}"
    );
    Ok(())
}

/// What `git` prints for `args`, without the last line end.
fn git(args: &[&str]) -> anyhow::Result<String> {
    let out = std::process::Command::new("git")
        .args(args)
        .output()
        .context("running git")?;
    anyhow::ensure!(
        out.status.success(),
        "git {}: {}",
        args.join(" "),
        String::from_utf8_lossy(&out.stderr).trim_end()
    );
    Ok(String::from_utf8(out.stdout)?.trim_end().to_owned())
}

fn man(out_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(out_dir)?;
    clap_mangen::generate_to(Cli::command(), out_dir)?;
    println!("xtask: wrote man pages to {}", out_dir.display());
    Ok(())
}

/// The rule under the file name `pw udev` looks for, so `pw udev status` finds the packaged one current.
fn udev_rule(out_dir: &Path) -> anyhow::Result<()> {
    let name = Path::new(udev::DEFAULT_RULES_PATH)
        .file_name()
        .context("the udev rules path has no file name")?;
    let path = out_dir.join(name);
    std::fs::create_dir_all(out_dir)?;
    std::fs::write(&path, udev::generate(&udev::Access::Uaccess))?;
    println!("xtask: wrote {}", path.display());
    Ok(())
}

/// Per-shell completion filename convention: bash takes the bare command name, zsh prefixes
/// it with `_`, fish appends `.fish`.
fn completion_filename(shell: &str, name: &str) -> anyhow::Result<String> {
    Ok(match shell {
        "bash" => name.to_string(),
        "zsh" => format!("_{name}"),
        "fish" => format!("{name}.fish"),
        other => anyhow::bail!("no completions for shell {other:?}"),
    })
}

fn completions(out_dir: &Path) -> anyhow::Result<()> {
    for shell in ["bash", "zsh", "fish"] {
        let dir = out_dir.join(shell);
        std::fs::create_dir_all(&dir)?;
        for name in NAMES {
            let path = dir.join(completion_filename(shell, name)?);
            let mut script = Vec::new();
            completion::registration(shell, name, &mut script)?;
            std::fs::File::create(&path)?.write_all(&script)?;
        }
    }
    println!("xtask: wrote completions to {}", out_dir.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use minisign::{KeyAlgorithm, KeyPair};
    use portwright_core::mock::release::mock_firmware_elf;

    use super::*;

    /// Both packages install the file `udev-rule` writes by default, under the name `pw udev status` looks for.
    #[test]
    fn packages_install_the_generated_udev_rule() {
        let Command::UdevRule { out_dir } = Args::parse_from(["xtask", "udev-rule"]).command else {
            panic!("`udev-rule` is another command");
        };
        let name = Path::new(udev::DEFAULT_RULES_PATH).file_name().unwrap();
        let written = out_dir.join(name);
        let written = written.to_str().unwrap();
        let installed = Path::new(udev::VENDOR_RULES_DIRS[0]).join(name);
        let installed = installed.to_str().unwrap();

        let manifest = include_str!("../../portwright-cli/Cargo.toml");
        let deb = format!(
            r#"["../{written}", "{}", "644"]"#,
            installed.trim_start_matches('/')
        );
        let rpm = format!(r#"{{ source = "{written}", dest = "{installed}", mode = "644" }}"#);
        for asset in [deb, rpm] {
            assert!(manifest.contains(&asset), "no asset {asset}");
        }
    }

    /// A key pair made for one test run only, and its public half as an accepted key.
    fn test_key() -> (KeyPair, ReleaseKey) {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519).unwrap();
        let key = ReleaseKey {
            name: "test-only".into(),
            public_key: pair.pk.to_base64().into(),
        };
        (pair, key)
    }

    #[test]
    fn a_signature_made_here_is_one_pw_accepts() {
        let (pair, key) = test_key();
        let (signature, signed_by) =
            sign(&pair.sk, b"image", "statement", std::slice::from_ref(&key)).unwrap();
        assert_eq!(signed_by, "test-only");
        signature::verify(&[key], b"image", &signature, "statement").unwrap();
    }

    #[test]
    fn a_key_pw_does_not_accept_signs_nothing() {
        let (pair, _) = test_key();
        let (_, other) = test_key();
        let e = sign(&pair.sk, b"image", "statement", &[other]).unwrap_err();
        assert_eq!(e.to_string(), "pw would refuse this signature");
    }

    /// minisign 2 makes such a key unless `-E` asks for Ed25519.
    #[test]
    fn another_kind_of_key_signs_nothing() {
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::SlhDsa).unwrap();
        let (_, key) = test_key();
        let e = sign(&pair.sk, b"image", "statement", &[key]).unwrap_err();
        assert_eq!(
            e.to_string(),
            "the secret key is an SLH-DSA key, and pw accepts only Ed25519 ones: `minisign -G -E` makes one"
        );
    }

    const TAG: &str = concat!("v", env!("CARGO_PKG_VERSION"));

    /// A firmware ELF of `version` in `dir`.
    fn firmware(dir: &Path, version: &semver::Version) -> PathBuf {
        let number = |n: u64| u32::try_from(n).unwrap();
        let path = dir.join("portwright");
        let version = [version.major, version.minor, version.patch].map(number);
        std::fs::write(&path, mock_firmware_elf(version)).unwrap();
        path
    }

    #[test]
    fn a_release_is_published_only_with_all_three_files_that_match() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("fw");
        let version = version_of(TAG).unwrap();
        let elf = firmware(dir.path(), &version);
        let (pair, key) = test_key();
        let keys = [key];
        let (elf_name, checksum_name) = release::asset_names(&version);
        let signature_path = out.join(release::signature_name(&elf_name));

        fw_release(TAG, &elf, &out).unwrap();
        let e = check(&version, &out, &keys).unwrap_err();
        assert!(e.to_string().contains(".elf.minisig"), "{e}");

        let statement = signature::statement(&elf_name, &version);
        let image = std::fs::read(&elf).unwrap();
        let (signature, _) = sign(&pair.sk, &image, &statement, &keys).unwrap();
        std::fs::write(&signature_path, signature).unwrap();
        assert_eq!(check(&version, &out, &keys).unwrap(), "test-only");
        let (_, other) = test_key();
        let e = check(&version, &out, &[other]).unwrap_err();
        assert_eq!(e.to_string(), "pw would refuse this release");

        // the next build is another image: the old signature must not be uploaded with it
        fw_release(TAG, &elf, &out).unwrap();
        assert!(!signature_path.exists());

        std::fs::remove_file(out.join(&checksum_name)).unwrap();
        let e = check(&version, &out, &keys).unwrap_err();
        assert!(e.to_string().contains(&checksum_name), "{e}");
    }

    /// An ELF left from an earlier version, where the build was expected to write.
    #[test]
    fn an_image_of_another_version_is_not_released() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("fw");
        let elf = firmware(dir.path(), &semver::Version::new(0, 0, 1));
        let e = fw_release(TAG, &elf, &out).unwrap_err();
        assert!(e.to_string().contains("says it is version 0.0.1"), "{e}");
        assert!(!out.exists());
    }

    #[test]
    fn signing_needs_a_release_key_in_the_build() {
        let e = ensure_keys(&[]).unwrap_err();
        assert!(e.to_string().contains("RELEASE_KEYS"), "{e}");
    }

    #[test]
    fn only_the_tag_of_the_workspace_version_is_released() {
        assert_eq!(format!("v{}", version_of(TAG).unwrap()), TAG);
        assert!(version_of("v0.0.1").is_err());
    }
}
