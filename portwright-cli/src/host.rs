//! Where a run of `pw` reads and writes (CLI-57): the process's own stdout, stderr, config files, environment and USB
//! devices, or buffers and a fixed device list, so a test runs several command lines in-process against one mock.

use std::io::{self, IsTerminal, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use portwright_core::DeviceEntry;
use portwright_core::first_flash::Boards;
use portwright_core::release::{GithubReleases, ReleaseSource};
use portwright_core::swd_memtest::ProbeSource;
use portwright_core::swd_memtest::probe::ProbeRs;

/// Where one of `pw`'s output streams goes.
#[derive(Clone, Debug)]
pub enum Sink {
    /// The process's stdout.
    Stdout,
    /// The process's stderr.
    Stderr,
    /// Kept in memory, for a test to read.
    Buffer(Arc<Mutex<Vec<u8>>>),
    /// Handed to a test's [Tap] as `pw` writes it, so the test sees when each piece came.
    Tap(Arc<dyn Tap>),
}

/// Takes what `pw` writes to a [Sink::Tap], one write at a time.
pub trait Tap: std::fmt::Debug + Send + Sync {
    /// Takes one write.
    fn write(&self, data: &[u8]);

    /// The terminal the tap stands for, if any (PKG-16): `pw` then writes to it as to a terminal, in 16 colours
    /// whatever this process's environment says, so a recording is the same on every PC.
    fn terminal(&self) -> Option<TapTerminal> {
        None
    }

    /// Takes the last screen of a full-screen view (`power plot`) as plain text, as it stood when the view quit:
    /// what a transcript shows of the view.
    fn last_screen(&self, _text: &str) {}
}

/// A terminal a [Tap] stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TapTerminal {
    /// Its width in characters.
    pub columns: u16,
    /// Its height in lines.
    pub rows: u16,
    /// How long a full-screen view (`power plot`) runs, in the dongle's time, before it quits as on `q`.
    pub view_for: std::time::Duration,
}

impl Sink {
    /// An empty buffer.
    pub fn buffer() -> Self {
        Sink::Buffer(Arc::default())
    }

    /// A writer to the sink.
    pub fn writer(&self) -> Box<dyn Write + Send> {
        match self {
            Sink::Stdout => Box::new(io::stdout()),
            Sink::Stderr => Box::new(io::stderr()),
            Sink::Buffer(buf) => Box::new(BufferWriter(buf.clone())),
            Sink::Tap(tap) => Box::new(TapWriter(tap.clone())),
        }
    }

    /// The sink is a terminal: colour and spinners only go there.
    pub fn is_terminal(&self) -> bool {
        match self {
            Sink::Stdout => io::stdout().is_terminal(),
            Sink::Stderr => io::stderr().is_terminal(),
            Sink::Buffer(_) => false,
            Sink::Tap(tap) => tap.terminal().is_some(),
        }
    }

    /// The terminal a tap stands for; none for the process's own streams and a buffer.
    pub fn tap_terminal(&self) -> Option<TapTerminal> {
        match self {
            Sink::Tap(tap) => tap.terminal(),
            Sink::Stdout | Sink::Stderr | Sink::Buffer(_) => None,
        }
    }

    /// Hands a full-screen view's last screen to a tap ([Tap::last_screen]); nothing for any other sink.
    pub fn last_screen(&self, text: &str) {
        if let Sink::Tap(tap) = self {
            tap.last_screen(text);
        }
    }

    /// What a buffer holds, and empties it; nothing for the process's own streams and a tap.
    pub fn take(&self) -> Vec<u8> {
        match self {
            Sink::Buffer(buf) => std::mem::take(
                &mut *buf
                    .lock()
                    .expect("a writer never panics holding the buffer"),
            ),
            Sink::Stdout | Sink::Stderr | Sink::Tap(_) => vec![],
        }
    }
}

struct BufferWriter(Arc<Mutex<Vec<u8>>>);

impl Write for BufferWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0
            .lock()
            .expect("a writer never panics holding the buffer")
            .extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct TapWriter(Arc<dyn Tap>);

impl Write for TapWriter {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Where `pw` reads its input from (`uart open`).
#[derive(Clone, Debug)]
pub enum Source {
    /// The process's stdin.
    Stdin,
    /// These bytes, then the end of the input.
    Bytes(Arc<Mutex<Vec<u8>>>),
    /// What a person types at a terminal, a line at a time, for a test of a question.
    Typed(Arc<Mutex<Vec<u8>>>),
}

impl Source {
    /// No input: ends at once.
    pub fn empty() -> Self {
        Source::Bytes(Arc::default())
    }

    /// The source is a terminal: a person types, so `pw` greets and waits for Ctrl-C.
    pub fn is_terminal(&self) -> bool {
        match self {
            Source::Stdin => io::stdin().is_terminal(),
            Source::Bytes(_) => false,
            Source::Typed(_) => true,
        }
    }

    /// Sets what a buffer source gives next.
    pub fn set(&self, bytes: &[u8]) {
        if let Source::Bytes(buf) = self {
            *buf.lock()
                .expect("a reader never panics holding the buffer") = bytes.to_vec();
        }
    }

    /// The input as a channel of pieces, closed at its end. Stdin is read on a thread of its own that nothing waits
    /// for, so a command can end while a terminal read is still blocked.
    pub fn pieces(&self) -> tokio::sync::mpsc::Receiver<Vec<u8>> {
        let (tx, rx) = tokio::sync::mpsc::channel(16);
        match self {
            Source::Stdin => {
                std::thread::spawn(move || {
                    let mut stdin = io::stdin().lock();
                    let mut buf = vec![0u8; 4096];
                    loop {
                        match io::Read::read(&mut stdin, &mut buf) {
                            Ok(0) | Err(_) => break,
                            Ok(n) => {
                                if tx.blocking_send(buf[..n].to_vec()).is_err() {
                                    break;
                                }
                            }
                        }
                    }
                });
            }
            Source::Bytes(buf) => {
                let bytes = std::mem::take(
                    &mut *buf
                        .lock()
                        .expect("a reader never panics holding the buffer"),
                );
                if !bytes.is_empty() {
                    _ = tx.try_send(bytes);
                }
            }
            Source::Typed(buf) => {
                let mut typed = buf
                    .lock()
                    .expect("a reader never panics holding the buffer");
                let line_end = typed.iter().position(|&b| b == b'\n');
                let line: Vec<u8> = typed.drain(..line_end.map_or(0, |end| end + 1)).collect();
                if !line.is_empty() {
                    _ = tx.try_send(line);
                }
            }
        }
        rx
    }
}

/// The computer's clock, as `pw pd log` puts it beside the dongle's.
pub trait Clock: std::fmt::Debug + Send + Sync {
    /// The time now.
    fn now(&self) -> SystemTime;
}

/// The clock of the operating system.
#[derive(Clone, Copy, Debug)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

/// What a run of `pw` talks to.
#[derive(Clone, Debug)]
pub struct Host {
    /// Data: tables, JSON, help.
    pub stdout: Sink,
    /// Diagnostics and errors.
    pub stderr: Sink,
    /// Input: what `uart open` sends.
    pub stdin: Source,
    /// The devices `pw` finds; `None` lists USB (and `PORTWRIGHT_MOCK` in builds with the `mock` feature).
    pub devices: Option<Vec<DeviceEntry>>,
    /// Config files and `PORTWRIGHT_*` variables count; an isolated host sees only the flags typed.
    pub reads_config: bool,
    /// The version of this `pw`: a latest release older than it is warned about (CLI-61). 0.0.0 for an isolated host, so
    /// that no release is older.
    pub pw_version: String,
    /// Where firmware releases come from (CLI-60): GitHub for the process, none or the mock's for a test.
    pub releases: Option<Arc<dyn ReleaseSource>>,
    /// Where debug probes come from (`swd memtest`): USB through probe-rs for the process, none or a mock's for a
    /// test.
    pub probes: Option<Arc<dyn ProbeSource>>,
    /// Where boards in the STM32 ROM bootloader are looked for (CLI-82): USB for the process, no board or simulated
    /// ones for a test.
    pub rom_boards: Boards,
    /// The computer's time: the system's for the process, a bench's own for a test.
    pub clock: Arc<dyn Clock>,
    /// Where the dongle lock files are (CORE-8); `None` is `PORTWRIGHT_LOCK_DIR`, else the system's temporary folder.
    pub lock_dir: Option<PathBuf>,
    /// The folder a relative file argument (`--out`, `--log`) is in; `None` is the process's working directory.
    pub dir: Option<PathBuf>,
    /// Keeps an isolated host's own lock folder until the last copy of the host is dropped.
    _lock_dir_guard: Option<Arc<tempfile::TempDir>>,
}

impl Host {
    /// The process: its stdout, stderr, config files, environment and USB devices.
    pub fn process() -> Self {
        Host {
            stdout: Sink::Stdout,
            stderr: Sink::Stderr,
            stdin: Source::Stdin,
            devices: None,
            reads_config: true,
            pw_version: env!("CARGO_PKG_VERSION").to_owned(),
            releases: Some(Arc::new(GithubReleases::new(concat!(
                "portwright/",
                env!("CARGO_PKG_VERSION")
            )))),
            probes: Some(Arc::new(ProbeRs)),
            rom_boards: Boards::Usb,
            clock: Arc::new(SystemClock),
            lock_dir: None,
            dir: None,
            _lock_dir_guard: None,
        }
    }

    /// Buffers for stdout and stderr, only `devices`, no config files, environment or network: the same answer on
    /// every PC.
    ///
    /// # Panics
    ///
    /// When the system has no temporary folder to keep the host's lock files in.
    pub fn isolated(devices: Vec<DeviceEntry>) -> Self {
        let lock_dir = tempfile::tempdir().expect("the system has a temporary folder");
        Host {
            lock_dir: Some(lock_dir.path().to_path_buf()),
            _lock_dir_guard: Some(Arc::new(lock_dir)),
            stdout: Sink::buffer(),
            stderr: Sink::buffer(),
            stdin: Source::empty(),
            devices: Some(devices),
            reads_config: false,
            pw_version: "0.0.0".to_owned(),
            releases: None,
            probes: None,
            rom_boards: Boards::None,
            clock: Arc::new(SystemClock),
            dir: None,
        }
    }

    /// A run inside this one (`pw each`, CLI-36): its own output buffers and only `devices`, no config files or
    /// variables, but this host's firmware releases and lock folder, so a dongle another job holds stays held (CORE-8).
    pub fn child(&self, devices: Vec<DeviceEntry>) -> Self {
        Host {
            stdout: Sink::buffer(),
            stderr: Sink::buffer(),
            stdin: Source::empty(),
            devices: Some(devices),
            reads_config: false,
            pw_version: self.pw_version.clone(),
            releases: self.releases.clone(),
            probes: self.probes.clone(),
            rom_boards: self.rom_boards.clone(),
            clock: self.clock.clone(),
            lock_dir: self.lock_dir.clone(),
            dir: self.dir.clone(),
            _lock_dir_guard: self._lock_dir_guard.clone(),
        }
    }

    /// Where the file argument `path` is: in [Host::dir] when it is relative and the host has one.
    pub fn path(&self, path: &std::path::Path) -> PathBuf {
        match &self.dir {
            Some(dir) if path.is_relative() => dir.join(path),
            _ => path.to_path_buf(),
        }
    }

    /// The same host with firmware releases from `releases`.
    #[must_use]
    pub fn with_releases(mut self, releases: Arc<dyn ReleaseSource>) -> Self {
        self.releases = Some(releases);
        self
    }

    /// The same host with the boards in the ROM bootloader from `boards`.
    #[must_use]
    pub fn with_rom_boards(mut self, boards: Boards) -> Self {
        self.rom_boards = boards;
        self
    }

    /// The same host with the computer's time from `clock`.
    #[must_use]
    pub fn with_clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// The same host with debug probes from `probes`.
    #[must_use]
    pub fn with_probes(mut self, probes: Arc<dyn ProbeSource>) -> Self {
        self.probes = Some(probes);
        self
    }
}
