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
        }
    }

    /// The sink is a terminal: colour and spinners only go there.
    pub fn is_terminal(&self) -> bool {
        match self {
            Sink::Stdout => io::stdout().is_terminal(),
            Sink::Stderr => io::stderr().is_terminal(),
            Sink::Buffer(_) => false,
        }
    }

    /// What a buffer holds, and empties it; nothing for the process's own streams.
    pub fn take(&self) -> Vec<u8> {
        match self {
            Sink::Buffer(buf) => std::mem::take(
                &mut *buf
                    .lock()
                    .expect("a writer never panics holding the buffer"),
            ),
            Sink::Stdout | Sink::Stderr => vec![],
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

/// What a run of `pw` talks to.
#[derive(Clone, Debug)]
pub struct Host {
    /// Data: tables, JSON, help.
    pub stdout: Sink,
    /// Diagnostics and errors.
    pub stderr: Sink,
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
