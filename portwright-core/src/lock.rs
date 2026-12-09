//! The host lock of a dongle (CORE-8): an advisory lock per dongle on this PC, so two jobs don't drive one dongle.
//!
//! A lock is a file in [default_dir] named after the dongle's serial number (its path when it has none), locked
//! with the operating system's file lock: the system releases it when the process ends, however it ends. Two kinds:
//!
//! - [LockKind::Exclusive] is a *job* lock: held for a whole job (`pw device lock -- CMD`, Python's `portwright.lock`).
//!   The `pw` commands and Python scripts the job starts know they run under it and skip the lock.
//! - [LockKind::Shared] is taken by every other open ([Dongle::open_with]) for as long as the dongle is open: any
//!   number of commands at once, as the ww hub shares the link, but none while a job holds the dongle.
//!
//! The lock is advisory: a program that never asks (the firmware's own tools, `wire_weaver_cli`) is not stopped. It
//! covers this PC only; dongles shared over a network are CORE-10.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::device::DeviceEntry;
use crate::error::{Error, Result};

/// The environment variable a job lock sets for what it starts: the keys it holds, separated by `,`.
pub const ENV_HELD: &str = "PORTWRIGHT_LOCKED";

/// The environment variable that moves the lock files elsewhere than [default_dir].
pub const ENV_DIR: &str = "PORTWRIGHT_LOCK_DIR";

/// Longest a holder's command is kept in the lock file, in bytes: the file is read by other users.
const LABEL_BYTES_MAX: usize = 200;

/// How often a waiting open tries the lock again.
const POLL_INTERVAL_MS: u64 = 50;

/// What kind of lock a holder takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LockKind {
    /// The dongle for a whole job: nobody else opens it meanwhile.
    Exclusive,
    /// Open for as long as a command runs, alongside other shared holders.
    Shared,
}

/// How to take a lock.
#[derive(Debug, Clone, Default)]
pub struct LockOptions {
    /// How long to wait for the holder to let go. Zero refuses at once.
    pub wait: Duration,
    /// Where the lock files are; [default_dir] when unset.
    pub dir: Option<PathBuf>,
    /// What the holder is, as others see it in a refusal: the command line.
    pub label: String,
}

impl LockOptions {
    /// Wait up to `wait` for the dongle, for a holder called `label`.
    pub fn new(wait: Duration, label: impl Into<String>) -> Self {
        Self {
            wait,
            dir: None,
            label: label.into(),
        }
    }

    /// Keep the lock files in `dir`.
    pub fn in_dir(mut self, dir: PathBuf) -> Self {
        self.dir = Some(dir);
        self
    }
}

/// Who holds an exclusive lock, as the holder wrote it into the lock file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Holder {
    /// The holder's process id on this PC.
    pub pid: u32,
    /// The user it runs as.
    pub user: String,
    /// What it runs: its command line.
    pub command: String,
    /// When it took the lock, seconds since the Unix epoch.
    pub since_unix_s: u64,
}

impl Holder {
    fn this_process(label: &str) -> Self {
        let user = std::env::var("USER")
            .or_else(|_| std::env::var("USERNAME"))
            .unwrap_or_else(|_| "unknown".to_owned());
        let mut command = label.to_owned();
        if command.len() > LABEL_BYTES_MAX {
            let cut = (0..=LABEL_BYTES_MAX)
                .rev()
                .find(|i| command.is_char_boundary(*i))
                .unwrap_or(0);
            command.truncate(cut);
        }
        Self {
            pid: std::process::id(),
            user,
            command,
            since_unix_s: now_unix_s(),
        }
    }

    /// How long the holder has held the lock.
    pub fn held_for(&self) -> Duration {
        Duration::from_secs(now_unix_s().saturating_sub(self.since_unix_s))
    }
}

impl std::fmt::Display for Holder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "`{}` (pid {}, user {}, for {})",
            self.command,
            self.pid,
            self.user,
            elapsed(self.held_for())
        )
    }
}

fn now_unix_s() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `250ms`, `45s`, `3m 12s`, `2h 5m`.
pub(crate) fn elapsed(d: Duration) -> String {
    let s = d.as_secs();
    match s {
        0 if !d.is_zero() => format!("{}ms", d.as_millis()),
        0..60 => format!("{s}s"),
        60..3600 => format!("{}m {}s", s / 60, s % 60),
        _ => format!("{}h {}m", s / 3600, s % 3600 / 60),
    }
}

/// Where lock files are kept unless [LockOptions::dir] or `PORTWRIGHT_LOCK_DIR` says otherwise: one folder in the
/// system's temporary files, shared by every user of the PC, so a second user finds the first one's lock.
pub fn default_dir() -> PathBuf {
    match std::env::var_os(ENV_DIR).filter(|d| !d.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => std::env::temp_dir().join("portwright-locks"),
    }
}

/// The key a dongle is locked under: its serial number, or its path when it has none (a mock).
pub fn key_of(entry: &DeviceEntry) -> String {
    let raw = if entry.serial.is_empty() {
        &entry.path
    } else {
        &entry.serial
    };
    raw.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// A lock held on a dongle; released when dropped.
#[derive(Debug)]
pub struct DongleLock {
    file: File,
    key: String,
    kind: LockKind,
}

impl DongleLock {
    /// Takes the job lock of `entry`, waiting up to `options.wait`: [Error::Locked] when another holder keeps it past
    /// that, a job or any command that has the dongle open.
    pub async fn acquire_job(entry: &DeviceEntry, options: &LockOptions) -> Result<DongleLock> {
        Self::take(entry, LockKind::Exclusive, options)
            .await?
            .ok_or_else(|| Error::Link("a job lock was not taken".to_owned()))
    }

    /// Takes the shared lock of `entry` for an open dongle, waiting up to `options.wait` while a job holds it.
    ///
    /// `Ok(None)` when this process runs under a job that holds the lock (`PORTWRIGHT_LOCKED` names the dongle): nothing to take.
    pub async fn acquire_shared(
        entry: &DeviceEntry,
        options: &LockOptions,
    ) -> Result<Option<DongleLock>> {
        Self::take(entry, LockKind::Shared, options).await
    }

    async fn take(
        entry: &DeviceEntry,
        kind: LockKind,
        options: &LockOptions,
    ) -> Result<Option<DongleLock>> {
        let key = key_of(entry);
        if kind == LockKind::Shared && held_by_job(&key, std::env::var(ENV_HELD).ok().as_deref()) {
            return Ok(None);
        }
        let dir = options.dir.clone().unwrap_or_else(default_dir);
        let file = open_file(&dir, &key).map_err(|e| lock_io(&key, &dir, e))?;
        let deadline = tokio::time::Instant::now() + options.wait;
        loop {
            if try_lock(&file, kind).map_err(|e| lock_io(&key, &dir, e))? {
                break;
            }
            if tokio::time::Instant::now() >= deadline {
                return Err(Error::Locked {
                    holder: read_holder(&dir, &key),
                    serial: key,
                    waited: options.wait,
                });
            }
            tokio::time::sleep(Duration::from_millis(POLL_INTERVAL_MS)).await;
        }
        let lock = DongleLock { file, key, kind };
        lock.write_holder(&options.label)
            .map_err(|e| lock_io(&lock.key, &dir, e))?;
        Ok(Some(lock))
    }

    /// The key it is held under.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// An exclusive holder's record goes into the file; a shared one wipes a dead job's.
    fn write_holder(&self, label: &str) -> std::io::Result<()> {
        let mut file = &self.file;
        file.set_len(0)?;
        file.rewind()?;
        if self.kind == LockKind::Exclusive {
            let text =
                toml::to_string(&Holder::this_process(label)).map_err(std::io::Error::other)?;
            file.write_all(text.as_bytes())?;
        }
        Ok(())
    }
}

impl Drop for DongleLock {
    fn drop(&mut self) {
        if self.kind == LockKind::Exclusive {
            // the record is only true while the lock is held; the unlock itself follows when the file closes
            _ = self.file.set_len(0);
        }
    }
}

/// The process runs under a job that holds `key`: `held` is the value of [ENV_HELD].
fn held_by_job(key: &str, held: Option<&str>) -> bool {
    held.is_some_and(|v| v.split(',').any(|k| k == key))
}

/// The value of [ENV_HELD] for what a job starting a command under the lock of `key` hands down.
pub fn env_held_with(key: &str) -> String {
    match std::env::var(ENV_HELD).ok().filter(|v| !v.is_empty()) {
        Some(outer) => format!("{outer},{key}"),
        None => key.to_owned(),
    }
}

fn open_file(dir: &Path, key: &str) -> std::io::Result<File> {
    if !dir.exists() {
        std::fs::create_dir_all(dir)?;
        shared_mode(dir, 0o1777);
    }
    let path = dir.join(format!("{key}.lock"));
    let created = !path.exists();
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)?;
    if created {
        shared_mode(&path, 0o666);
    }
    Ok(file)
}

/// Lets every user of the PC take the lock: only the creator may change the mode, the others find it set.
#[cfg(unix)]
fn shared_mode(path: &Path, mode: u32) {
    use std::os::unix::fs::PermissionsExt;
    _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode));
}

#[cfg(not(unix))]
fn shared_mode(_path: &Path, _mode: u32) {}

/// `Ok(false)`: somebody else holds it.
fn try_lock(file: &File, kind: LockKind) -> std::io::Result<bool> {
    let r = match kind {
        LockKind::Exclusive => file.try_lock(),
        LockKind::Shared => file.try_lock_shared(),
    };
    match r {
        Ok(()) => Ok(true),
        Err(std::fs::TryLockError::WouldBlock) => Ok(false),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

fn read_holder(dir: &Path, key: &str) -> Option<Holder> {
    let mut text = String::new();
    File::open(dir.join(format!("{key}.lock")))
        .ok()?
        .take(4096)
        .read_to_string(&mut text)
        .ok()?;
    toml::from_str(&text).ok()
}

fn lock_io(key: &str, dir: &Path, e: std::io::Error) -> Error {
    Error::Link(format!("lock of dongle {key} in {}: {e}", dir.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(serial: &str) -> DeviceEntry {
        let mut e = DeviceEntry::bench("sim/lock", serial, "", "9-9");
        e.serial = serial.to_owned();
        e
    }

    fn options(dir: &Path, label: &str) -> LockOptions {
        LockOptions::new(Duration::ZERO, label).in_dir(dir.to_path_buf())
    }

    #[tokio::test]
    async fn a_second_job_is_refused_naming_the_holder() {
        let dir = tempfile::tempdir().unwrap();
        let _job = DongleLock::acquire_job(&entry("A1"), &options(dir.path(), "pw power on"))
            .await
            .unwrap();
        // the first lock is the process's own: a second exclusive request is another holder all the same
        let err = DongleLock::acquire_job(&entry("A1"), &options(dir.path(), "second"))
            .await
            .unwrap_err();
        let Error::Locked { serial, holder, .. } = &err else {
            panic!("{err:?}");
        };
        assert_eq!(serial, "A1");
        let holder = holder.as_ref().expect("the holder wrote its record");
        assert_eq!(holder.command, "pw power on");
        assert_eq!(holder.pid, std::process::id());
        assert!(err.to_string().contains("`pw power on`"), "{err}");
    }

    #[tokio::test]
    async fn another_dongle_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let _a = DongleLock::acquire_job(&entry("A1"), &options(dir.path(), "a"))
            .await
            .unwrap();
        DongleLock::acquire_job(&entry("B2"), &options(dir.path(), "b"))
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn shared_holders_coexist_and_keep_a_job_out() {
        let dir = tempfile::tempdir().unwrap();
        let s1 = DongleLock::acquire_shared(&entry("S1"), &options(dir.path(), "one"))
            .await
            .unwrap()
            .expect("a lock");
        let _s2 = DongleLock::acquire_shared(&entry("S1"), &options(dir.path(), "two"))
            .await
            .unwrap()
            .expect("a lock");
        let err = DongleLock::acquire_job(&entry("S1"), &options(dir.path(), "job"))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Locked { holder: None, .. }), "{err:?}");
        drop(s1);
    }

    #[tokio::test]
    async fn a_released_lock_leaves_no_record() {
        let dir = tempfile::tempdir().unwrap();
        let job = DongleLock::acquire_job(&entry("R1"), &options(dir.path(), "job"))
            .await
            .unwrap();
        drop(job);
        // a shared holder blocking a later job names nobody: the record of the finished job is gone
        let _s = DongleLock::acquire_shared(&entry("R1"), &options(dir.path(), "s"))
            .await
            .unwrap();
        let err = DongleLock::acquire_job(&entry("R1"), &options(dir.path(), "job2"))
            .await
            .unwrap_err();
        assert!(matches!(err, Error::Locked { holder: None, .. }), "{err:?}");
    }

    #[tokio::test]
    async fn a_waiting_open_gets_the_lock_when_the_holder_lets_go() {
        let dir = tempfile::tempdir().unwrap();
        let job = DongleLock::acquire_job(&entry("W1"), &options(dir.path(), "job"))
            .await
            .unwrap();
        let waiting =
            LockOptions::new(Duration::from_secs(60), "waiter").in_dir(dir.path().to_path_buf());
        let e = entry("W1");
        let waiter = tokio::spawn(async move { DongleLock::acquire_job(&e, &waiting).await });
        // the 60 s is a bound, not the outcome: the waiter ends as soon as the job lets go
        tokio::task::yield_now().await;
        drop(job);
        let lock = waiter.await.unwrap().unwrap();
        assert_eq!(lock.key(), "W1");
    }

    #[test]
    fn under_a_job_a_shared_open_needs_no_lock() {
        assert!(held_by_job("J1", Some("J1")));
        assert!(held_by_job("J1", Some("X9,J1")));
        assert!(!held_by_job("J1", Some("J10")));
        assert!(!held_by_job("J1", None));
    }

    #[test]
    fn keys_are_file_names() {
        let mut e = entry("");
        e.path = "sim/0".into();
        assert_eq!(key_of(&e), "sim_0");
        assert_eq!(key_of(&entry("0A1B-2C")), "0A1B-2C");
        assert_eq!(env_held_with("X"), "X");
    }

    #[test]
    fn elapsed_reads_naturally() {
        assert_eq!(elapsed(Duration::from_millis(250)), "250ms");
        assert_eq!(elapsed(Duration::from_secs(45)), "45s");
        assert_eq!(elapsed(Duration::from_secs(192)), "3m 12s");
        assert_eq!(elapsed(Duration::from_secs(7500)), "2h 5m");
    }
}
