//! Build-time helpers that are not part of any shipped crate: man pages and shell completions generated straight
//! from the same [`clap::Command`] the binary parses with, for `cargo deb` / `cargo generate-rpm` to pick up as
//! package assets (PKG-3), and the firmware assets of a GitHub release (PKG-14).
//!
//! Run via `just package` and `just fw-release`; `xtask` is not installed anywhere.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::Context as _;
use clap::{CommandFactory, Parser, Subcommand};
use portwright_cli::cli::Cli;
use portwright_cli::completion;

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
}

fn main() -> anyhow::Result<()> {
    match Args::parse().command {
        Command::Man { out_dir } => man(&out_dir),
        Command::Completions { out_dir } => completions(&out_dir),
        Command::FwRelease { tag, elf, out_dir } => fw_release(&tag, &elf, &out_dir),
    }
}

/// Checks the tag and the image, then writes the image and its checksum file under the names `pw fw update` looks
/// for (`portwright_core::release`).
fn fw_release(tag: &str, elf: &Path, out_dir: &Path) -> anyhow::Result<()> {
    let version: semver::Version = env!("CARGO_PKG_VERSION").parse()?;
    anyhow::ensure!(
        tag == format!("v{version}"),
        "tag {tag} is not the workspace version v{version}"
    );
    let bytes = std::fs::read(elf).with_context(|| format!("reading {}", elf.display()))?;
    // the same checks `pw fw update` makes before it writes: an ELF with segments inside the flash
    portwright_core::update::FirmwareImage::from_elf(&bytes)
        .with_context(|| format!("{} is no firmware image", elf.display()))?;
    let (elf_name, checksum_name) = portwright_core::release::asset_names(&version);
    std::fs::create_dir_all(out_dir)?;
    std::fs::write(out_dir.join(&elf_name), &bytes)?;
    std::fs::write(
        out_dir.join(&checksum_name),
        portwright_core::release::checksum_file(&elf_name, &bytes),
    )?;
    println!(
        "xtask: wrote {elf_name} and {checksum_name} to {}",
        out_dir.display()
    );
    Ok(())
}

fn man(out_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(out_dir)?;
    clap_mangen::generate_to(Cli::command(), out_dir)?;
    println!("xtask: wrote man pages to {}", out_dir.display());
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
