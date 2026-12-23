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
use portwright_core::udev;

mod firmware;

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
        Command::FwRelease { tag, elf, out_dir } => firmware::fw_release(&tag, &elf, &out_dir),
        Command::FwSign { tag, key, out_dir } => firmware::fw_sign(&tag, &key, &out_dir),
        Command::FwCheck { tag, dir } => firmware::fw_check(&tag, &dir),
    }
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
}
