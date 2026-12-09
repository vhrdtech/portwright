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
//!
//! Each piece of output carries the scene time it came at ([Piece]), so [Bench::record] also writes a terminal
//! recording of the session ([cast]), the same on every run as the transcript.

pub mod cast;

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use portwright_cli::exit::ExitCode;
use portwright_cli::host::{Host, Sink, Tap};
use portwright_core::mock::MockDevice;
pub use portwright_core::mock::scene::Scene;

/// Scene time between the end of one command line and the start of the next: about how long a person takes to
/// read the output and type the next command.
pub const PAUSE_DEFAULT: Duration = Duration::from_secs(2);

/// One mock dongle with a scene, and the host `pw` runs on.
pub struct Bench {
    mock: Arc<MockDevice>,
    runtime: tokio::runtime::Runtime,
    host: Host,
    tape: Arc<Tape>,
    pause: Duration,
}

/// What one command line printed and its exit code.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Run {
    /// The command line.
    pub line: String,
    /// The scene time the line started at.
    pub start: Duration,
    /// Everything on stdout: the data.
    pub stdout: String,
    /// Everything on stderr: errors and warnings.
    pub stderr: String,
    /// stdout and stderr together, piece by piece as `pw` wrote them.
    pub pieces: Vec<Piece>,
    /// The exit code.
    pub code: ExitCode,
}

/// One write of `pw` and the scene time it came at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Piece {
    /// The scene time: the line's start, or the last reading or log line the mock sent when that is later.
    pub at: Duration,
    /// The stream it went to.
    pub stream: Stream,
    /// What was written.
    pub text: String,
}

/// One of `pw`'s output streams.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    /// Data.
    Stdout,
    /// Diagnostics and errors.
    Stderr,
}

/// A session's transcript and its terminal recording.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    /// What [Bench::transcript] answers.
    pub transcript: String,
    /// The same session as an asciicast v2 file ([cast]).
    pub cast: String,
}

/// Where both of `pw`'s streams write while a line runs: each write with its scene time.
struct Tape {
    mock: Arc<MockDevice>,
    /// The running line's start, in µs of scene time.
    start_us: AtomicU64,
    pieces: Mutex<Vec<(u64, Stream, Vec<u8>)>>,
}

impl std::fmt::Debug for Tape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tape").finish_non_exhaustive()
    }
}

impl Tape {
    fn write(&self, stream: Stream, data: &[u8]) {
        let at_us = self
            .start_us
            .load(Ordering::Acquire)
            .max(self.mock.scene_sent_us());
        let mut pieces = self
            .pieces
            .lock()
            .expect("a writer never panics holding the tape");
        match pieces.last_mut() {
            // writeln! writes a line in several calls: one piece while nothing new came from the mock
            Some((last_us, last_stream, text)) if *last_us == at_us && *last_stream == stream => {
                text.extend_from_slice(data);
            }
            _ => pieces.push((at_us, stream, data.to_vec())),
        }
    }

    /// The pieces since the last take.
    fn take(&self) -> Vec<Piece> {
        std::mem::take(
            &mut *self
                .pieces
                .lock()
                .expect("a writer never panics holding the tape"),
        )
        .into_iter()
        .map(|(at_us, stream, bytes)| Piece {
            at: Duration::from_micros(at_us),
            stream,
            text: String::from_utf8(bytes).expect("pw prints UTF-8"),
        })
        .collect()
    }
}

/// One of the tape's streams, as `pw`'s host sees it.
#[derive(Debug)]
struct TapeStream {
    tape: Arc<Tape>,
    stream: Stream,
}

impl Tap for TapeStream {
    fn write(&self, data: &[u8]) {
        self.tape.write(self.stream, data);
    }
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
        let mock = Arc::new(MockDevice::start_scene(&path, scene));
        let entry = runtime.block_on(mock.bench_entry());
        let tape = Arc::new(Tape {
            mock: mock.clone(),
            start_us: AtomicU64::new(0),
            pieces: Mutex::default(),
        });
        let sink = |stream| {
            Sink::Tap(Arc::new(TapeStream {
                tape: tape.clone(),
                stream,
            }))
        };
        let host = Host {
            stdout: sink(Stream::Stdout),
            stderr: sink(Stream::Stderr),
            ..Host::isolated(vec![entry])
        };
        Bench {
            mock,
            runtime,
            host,
            tape,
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
        let (start_us, _) = self.clock();
        self.tape.start_us.store(start_us, Ordering::Release);
        let code = portwright_cli::run(args, &self.host);
        let pieces = self.tape.take();
        let text_of = |stream| {
            pieces
                .iter()
                .filter(|piece| piece.stream == stream)
                .map(|piece| piece.text.as_str())
                .collect()
        };
        let run = Run {
            line: line.to_owned(),
            start: Duration::from_micros(start_us),
            stdout: text_of(Stream::Stdout),
            stderr: text_of(Stream::Stderr),
            pieces,
            code,
        };
        self.rest_after(start_us);
        run
    }

    /// Runs `lines` one after the other and answers them as a person's terminal shows them: each line after `$ `,
    /// its stdout, its stderr, and `[exit N]` when it failed.
    pub fn transcript(&self, lines: &[&str]) -> String {
        self.record(lines).transcript
    }

    /// Runs `lines` one after the other and answers both the [Bench::transcript] and the terminal recording.
    pub fn record(&self, lines: &[&str]) -> Recording {
        let runs: Vec<Run> = lines.iter().map(|line| self.run(line)).collect();
        let mut transcript = String::new();
        for run in &runs {
            transcript.push_str("$ ");
            transcript.push_str(&run.line);
            transcript.push('\n');
            transcript.push_str(&run.stdout);
            transcript.push_str(&run.stderr);
            if let Some(exit) = exit_line(run.code) {
                transcript.push_str(&exit);
            }
        }
        let cast = cast::write(&runs, self.pause);
        Recording { transcript, cast }
    }

    /// Moves the scene on by `by`, as if the bench sat that long with nothing typed.
    pub fn wait(&self, by: Duration) {
        self.runtime.block_on(self.mock.advance(by));
    }

    /// The mock, for what `pw` cannot reach.
    pub fn mock(&self) -> &MockDevice {
        &self.mock
    }

    /// The scene clock and the last reading or log line the mock sent, in µs.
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

/// The line a transcript adds after a failed command: `[exit N]`.
fn exit_line(code: ExitCode) -> Option<String> {
    (code != ExitCode::Success).then(|| format!("[exit {}]\n", code.code()))
}
