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
use portwright_core::mock::MockDevice;
pub use portwright_core::mock::scene::Scene;

/// Scene time between the end of one command line and the start of the next: about how long a person takes to
/// read the output and type the next command.
pub const PAUSE_DEFAULT: Duration = Duration::from_secs(2);

/// One mock dongle with a scene, and the host `pw` runs on.
pub struct Bench {
    mock: MockDevice,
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
        // the in-process registry is per process: every bench needs its own path
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let path = format!("bench/{scene}/{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a thread can build a tokio runtime");
        let mock = MockDevice::start_scene(&path, scene);
        let entry = runtime.block_on(mock.bench_entry());
        Bench {
            mock,
            runtime,
            host: Host::isolated(vec![entry]),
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

    /// Runs one command line, `pw` first, split as a shell would, then waits [Bench::pause] of scene time. A line
    /// `echo TEXT | pw ...` gives `pw` TEXT and a line end on stdin, as a shell does.
    ///
    /// # Panics
    ///
    /// When the line does not split or does not start with `pw` (or `echo ... | pw`), when `pw` prints something that is not UTF-8, or
    /// when the mock's clock ran on past the last output longer than the pause.
    pub fn run(&self, line: &str) -> Run {
        let mut args =
            shlex::split(line).unwrap_or_else(|| panic!("`{line}` splits as a shell line"));
        // `echo TEXT | pw ...`: TEXT and a line end on pw's stdin
        let mut input = Vec::new();
        if args.first().map(String::as_str) == Some("echo") {
            let bar = args
                .iter()
                .position(|a| a == "|")
                .unwrap_or_else(|| panic!("`{line}` pipes echo into pw"));
            input = args[1..bar].join(" ").into_bytes();
            input.push(b'\n');
            args.drain(..=bar);
        }
        self.host.stdin.set(&input);
        assert_eq!(
            args.first().map(String::as_str),
            Some("pw"),
            "`{line}` starts with pw"
        );
        let (start_us, _) = self.clock();
        let code = portwright_cli::run(args, &self.host);
        let run = Run {
            stdout: String::from_utf8(self.host.stdout.take()).expect("pw prints UTF-8 on stdout"),
            stderr: String::from_utf8(self.host.stderr.take()).expect("pw prints UTF-8 on stderr"),
            code,
        };
        self.rest_after(start_us);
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
        self.runtime.block_on(self.mock.advance(by));
    }

    /// The mock, for what `pw` cannot reach.
    pub fn mock(&self) -> &MockDevice {
        &self.mock
    }

    /// The scene clock and its last output, in µs.
    fn clock(&self) -> (u64, u64) {
        self.runtime
            .block_on(self.mock.scene_clock())
            .expect("a bench's mock always has a scene")
    }

    /// Sets the scene clock to the pause after the last output since `start_us`.
    fn rest_after(&self, start_us: u64) {
        let (now_us, shown_us) = self.clock();
        let pause_us = u64::try_from(self.pause.as_micros()).expect("a pause under 584,000 years");
        let target_us = start_us.max(shown_us) + pause_us;
        assert!(
            now_us <= target_us,
            "the mock's clock ran {} ms past the last output, longer than the {:?} pause: raise it with with_pause",
            (now_us - start_us.max(shown_us)) / 1_000,
            self.pause
        );
        self.wait(Duration::from_micros(target_us - now_us));
    }
}
