//! Where a run of `pw` reads and writes (CLI-57): the process's own stdout, stderr, config files, environment and USB
//! devices, or buffers and a fixed device list, so a test runs several command lines in-process against one mock.

use std::io::{self, IsTerminal, Write};
use std::sync::{Arc, Mutex};

use portwright_core::DeviceEntry;
use portwright_core::release::{GithubReleases, ReleaseSource};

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
            Sink::Buffer(_) | Sink::Tap(_) => false,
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
        }
        rx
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
    /// Where firmware releases come from (CLI-60): GitHub for the process, none or the mock's for a test.
    pub releases: Option<Arc<dyn ReleaseSource>>,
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
            releases: Some(Arc::new(GithubReleases::new(concat!(
                "portwright/",
                env!("CARGO_PKG_VERSION")
            )))),
        }
    }

    /// Buffers for stdout and stderr, only `devices`, no config files, environment or network: the same answer on
    /// every PC.
    pub fn isolated(devices: Vec<DeviceEntry>) -> Self {
        Host {
            stdout: Sink::buffer(),
            stderr: Sink::buffer(),
            stdin: Source::empty(),
            devices: Some(devices),
            reads_config: false,
            releases: None,
        }
    }

    /// The same host with firmware releases from `releases`.
    #[must_use]
    pub fn with_releases(mut self, releases: Arc<dyn ReleaseSource>) -> Self {
        self.releases = Some(releases);
        self
    }
}
