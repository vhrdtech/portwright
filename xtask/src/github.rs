//! The draft release on GitHub, through `gh`, which has the maintainer's login.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use anyhow::Context as _;
use portwright_core::release::GITHUB_REPO;

/// The releases of `vhrdtech/portwright`.
#[derive(Debug)]
pub(crate) struct GitHub {
    /// `gh`, another program in tests
    pub(crate) program: PathBuf,
}

impl GitHub {
    pub(crate) fn new() -> Self {
        Self {
            program: "gh".into(),
        }
    }

    /// Finds a missing `gh` before any work is done.
    pub(crate) fn check(&self) -> anyhow::Result<()> {
        self.gh(&["--version"], &[])
    }

    /// Uploads `files` to the release `tag`, in place of files with the same names.
    pub(crate) fn upload(&self, tag: &str, files: &[PathBuf]) -> anyhow::Result<()> {
        let args = ["release", "upload", tag, "--repo", GITHUB_REPO, "--clobber"];
        self.gh(&args, files)
    }

    /// Downloads the firmware files of the release `tag`, also of a draft, into the new directory `dir`.
    pub(crate) fn download(&self, tag: &str, dir: &Path) -> anyhow::Result<()> {
        let pattern = "portwright-fw-*";
        let args = [
            "release",
            "download",
            tag,
            "--repo",
            GITHUB_REPO,
            "--pattern",
            pattern,
            "--dir",
        ];
        self.gh(&args, &[dir.to_owned()])
    }

    /// Makes the draft `tag` the latest release, which `pw fw update` takes.
    pub(crate) fn publish(&self, tag: &str) -> anyhow::Result<()> {
        let args = [
            "release",
            "edit",
            tag,
            "--repo",
            GITHUB_REPO,
            "--draft=false",
        ];
        self.gh(&args, &[])
    }

    fn gh(&self, args: &[&str], paths: &[PathBuf]) -> anyhow::Result<()> {
        let program = self.program.display();
        let out = Command::new(&self.program)
            .args(args)
            .args(paths)
            .stdin(Stdio::null())
            .output();
        let out = out.map_err(|e| {
            let text = if e.kind() == ErrorKind::NotFound {
                format!("{program} is not installed: install the GitHub CLI and log in with it")
            } else {
                format!("could not run {program}")
            };
            anyhow::Error::new(e).context(text)
        })?;
        let said = String::from_utf8_lossy(&out.stderr);
        anyhow::ensure!(
            out.status.success(),
            "{program} {}: {}",
            args.join(" "),
            said.trim()
        );
        Ok(())
    }
}

/// The page of the release `tag`.
pub(crate) fn release_page(tag: &str) -> String {
    format!("https://github.com/{GITHUB_REPO}/releases/tag/{tag}")
}

/// Removes what an earlier download left in `dir`, so that only new files are checked.
pub(crate) fn clear_downloads(dir: &Path) -> anyhow::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != ErrorKind::NotFound => {
            Err(e).with_context(|| format!("removing {}", dir.display()))
        }
        _ => Ok(()),
    }
}
