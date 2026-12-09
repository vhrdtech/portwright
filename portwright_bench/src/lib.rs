//! Test harness: runs `pw` command lines in-process against one mock bench scene (CORE-17, CLI-57).
//!
//! A [Bench] holds one mock dongle with a [Scene] on its receptacle. [Bench::run] runs one command line through the
//! CLI's own entry, [portwright_cli::run], on an isolated host: stdout and stderr in buffers, no config files or
//! environment, only this mock as a device. State carries from line to line, as on a real bench.
//!
//! Every line starts at a fixed scene time, [Bench::pause] after the last reading or log line the host got (or
//! after the previous line's start when it got none). The mock's clock runs on while a host still observes after
//! its last reading, for as long as the host takes to stop; starting from the last output instead of from where the
//! clock stopped keeps that host timing out of the next line. Transcripts are the same on every run and PC.

use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use portwright_cli::exit::ExitCode;
use portwright_cli::host::Host;
use portwright_core::DeviceEntry;
use portwright_core::mock::MockDevice;
pub use portwright_core::mock::scene::Scene;

/// Scene time between the end of one command line and the start of the next: about how long a person takes to
/// read the output and type the next command.
pub const PAUSE_DEFAULT: Duration = Duration::from_secs(2);

/// One dongle of a [Bench::fleet]: its scene, label and the USB path it sits on.
#[derive(Clone, Copy, Debug)]
pub struct Unit {
    pub scene: Scene,
    pub label: &'static str,
    /// `3-1.2`: bus 3, behind the hub on port 1, port 2.
    pub usb_path: &'static str,
}

/// One mock dongle with a scene, or several on a hub, and the host `pw` runs on.
pub struct Bench {
    mocks: Vec<MockDevice>,
    runtime: tokio::runtime::Runtime,
    host: Host,
    pause: Duration,
}

/// What one command line printed and its exit code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// Everything on stdout: the data.
    pub stdout: String,
    /// Everything on stderr: errors and warnings.
    pub stderr: String,
    /// The exit code.
    pub code: ExitCode,
}

impl Bench {
    /// A bench with `scene`, on a mock of its own.
    ///
    /// # Panics
    ///
    /// When the thread cannot get a tokio runtime.
    pub fn new(scene: Scene) -> Self {
        let runtime = new_runtime();
        let mock = start(scene);
        let entry = runtime.block_on(mock.bench_entry());
        Bench {
            mocks: vec![mock],
            runtime,
            host: Host::isolated(vec![entry]),
            pause: PAUSE_DEFAULT,
        }
    }

    /// A bench with several dongles, each with its own scene, label, a serial of its own and USB path, as behind a
    /// hub: `pw device list` shows them in the order of their USB paths.
    ///
    /// # Panics
    ///
    /// When the thread cannot get a tokio runtime.
    pub fn fleet(units: &[Unit]) -> Self {
        let runtime = new_runtime();
        let mut mocks = Vec::new();
        let mut entries = Vec::new();
        for (i, unit) in units.iter().enumerate() {
            let mock = start(unit.scene);
            let (label, serial) = (unit.label.to_owned(), format!("0A1B2C3D{:04X}", i + 1));
            runtime.block_on(mock.with(move |s| {
                s.label = label;
                s.serial = serial;
            }));
            let state = runtime.block_on(mock.state());
            entries.push(DeviceEntry::bench_on(
                &mock.entry().path,
                &state.serial,
                &state.label,
                unit.usb_path,
            ));
            mocks.push(mock);
        }
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        for (i, e) in entries.iter_mut().enumerate() {
            e.index = i;
        }
        Bench {
            mocks,
            runtime,
            host: Host::isolated(entries),
            pause: PAUSE_DEFAULT,
        }
    }

    /// The same bench with `pause` between command lines.
    #[must_use]
    pub fn with_pause(mut self, pause: Duration) -> Self {
        self.pause = pause;
        self
    }

    /// The scene time between command lines.
    pub fn pause(&self) -> Duration {
        self.pause
    }

    /// Runs one command line, `pw` first, split as a shell would, then waits [Bench::pause] of scene time.
    ///
    /// # Panics
    ///
    /// When the line does not split or does not start with `pw`, when `pw` prints something that is not UTF-8, or
    /// when the mock's clock ran on past the last output longer than the pause.
    pub fn run(&self, line: &str) -> Run {
        let args = shlex::split(line).unwrap_or_else(|| panic!("`{line}` splits as a shell line"));
        assert_eq!(
            args.first().map(String::as_str),
            Some("pw"),
            "`{line}` starts with pw"
        );
        let starts: Vec<u64> = (0..self.mocks.len()).map(|i| self.clock(i).0).collect();
        let code = portwright_cli::run(args, &self.host);
        let run = Run {
            stdout: String::from_utf8(self.host.stdout.take()).expect("pw prints UTF-8 on stdout"),
            stderr: String::from_utf8(self.host.stderr.take()).expect("pw prints UTF-8 on stderr"),
            code,
        };
        for (i, start_us) in starts.into_iter().enumerate() {
            self.rest_after(i, start_us);
        }
        run
    }

    /// Runs `lines` one after the other and answers them as a person's terminal shows them: each line after `$ `,
    /// its stdout, its stderr, and `[exit N]` when it failed.
    pub fn transcript(&self, lines: &[&str]) -> String {
        let mut out = String::new();
        for line in lines {
            let run = self.run(line);
            out.push_str("$ ");
            out.push_str(line);
            out.push('\n');
            out.push_str(&run.stdout);
            out.push_str(&run.stderr);
            if run.code != ExitCode::Success {
                out.push_str(&format!("[exit {}]\n", run.code.code()));
            }
        }
        out
    }

    /// Moves the scene on by `by`, as if the bench sat that long with nothing typed.
    pub fn wait(&self, by: Duration) {
        for mock in &self.mocks {
            self.runtime.block_on(mock.advance(by));
        }
    }

    /// The first mock, for what `pw` cannot reach.
    pub fn mock(&self) -> &MockDevice {
        &self.mocks[0]
    }

    /// The scene clock and its last output, in µs.
    fn clock(&self, mock: usize) -> (u64, u64) {
        self.runtime
            .block_on(self.mocks[mock].scene_clock())
            .expect("a bench's mock always has a scene")
    }

    /// Sets the scene clock to the pause after the last output since `start_us`.
    fn rest_after(&self, mock: usize, start_us: u64) {
        let (now_us, shown_us) = self.clock(mock);
        let pause_us = u64::try_from(self.pause.as_micros()).expect("a pause under 584,000 years");
        let target_us = start_us.max(shown_us) + pause_us;
        assert!(
            now_us <= target_us,
            "the mock's clock ran {} ms past the last output, longer than the {:?} pause: raise it with with_pause",
            (now_us - start_us.max(shown_us)) / 1_000,
            self.pause
        );
        self.runtime
            .block_on(self.mocks[mock].advance(Duration::from_micros(target_us - now_us)));
    }
}

fn new_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a thread can build a tokio runtime")
}

/// A mock with `scene` on a path of its own: the in-process registry is per process.
fn start(scene: Scene) -> MockDevice {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let path = format!("bench/{scene}/{}", NEXT.fetch_add(1, Ordering::Relaxed));
    MockDevice::start_scene(&path, scene)
}
