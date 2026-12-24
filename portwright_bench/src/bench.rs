//! Test harness: runs `pw` command lines in-process against mock bench scenes (CORE-17, CLI-57).
//!
//! A [Bench] holds one mock dongle with a [Scene] on its receptacle, or several ([Bench::with_dongles]). [Bench::run]
//! runs one command line through the CLI's own entry, [portwright_cli::run], on an isolated host: stdout and stderr
//! in buffers, no config files or environment, only these mocks as devices. State carries from line to line, as on
//! a real bench. [Bench::script] runs a shell script whose `pw` lines reach the same bench ([crate::script]).
//!
//! Every line starts [Bench::pause] of scene time after the previous one ended. The mock's clock moves only as `pw`
//! takes readings, log lines and PD records (CORE-20), so it stops at the last one `pw` took, whatever the load of
//! the PC: transcripts are the same on every run and PC.
//!
//! Each piece of output carries the scene time it came at ([Piece]), so [Bench::record] also writes a terminal
//! recording of the session ([crate::cast]), the same on every run as the transcript. A recording runs `pw` as on a
//! terminal ([TERMINAL]): in colour, and `pw power plot` draws its charts.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::cast;
use portwright_cli::exit::ExitCode;
use portwright_cli::host::{Clock, Host, Sink, Source, Tap, TapTerminal};
use portwright_core::first_flash::Boards;
use portwright_core::mock::blank::SimBoards;
pub use portwright_core::mock::release::MockReleases;
pub use portwright_core::mock::scene::Scene;
use portwright_core::mock::{
    BENCH_USB_PATH, MockDevice, MockDeviceExt as _, MockState, OtherLine, OtherProtocol,
};
pub use portwright_core::variant::FirmwareVariant;

/// Scene time between the end of one command line and the start of the next: about how long a person takes to
/// read the output and type the next command.
pub const PAUSE_DEFAULT: Duration = Duration::from_secs(2);

/// The terminal a recording runs `pw` on: 80 columns by 24 lines, a full-screen view kept 12 s.
pub const TERMINAL: TapTerminal = TapTerminal {
    columns: 80,
    rows: 24,
    view_for: Duration::from_secs(12),
};

/// The latest firmware release a bench's host finds (CLI-60): one minor after the version a scene's dongle runs.
pub const LATEST_RELEASE: [u32; 3] = [0, 25, 0];

/// The computer's time at the start of a bench's scene, since the Unix epoch: 1 Jan 2027, 12:00 UTC.
pub const SCENE_START: Duration = Duration::from_secs(1_798_804_800);

/// One mock dongle with a scene, or several, and the host `pw` runs on.
pub struct Bench {
    /// In USB path order, as `pw device list` numbers them.
    mocks: Vec<Arc<MockDevice>>,
    runtime: tokio::runtime::Runtime,
    host: Host,
    tape: Arc<Tape>,
    pause: Duration,
    /// The folder `pw` writes and reads relative file arguments in.
    dir: tempfile::TempDir,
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
    /// The last screen of a full-screen view (`power plot`) on a recording's terminal, as plain text.
    pub screen: Option<String>,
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
    /// The same session as an asciicast v2 file ([crate::cast]).
    pub cast: String,
}

/// Where both of `pw`'s streams write while a line runs: each write with its scene time.
struct Tape {
    /// The bench's mocks, as in [Bench].
    mocks: Vec<Arc<MockDevice>>,
    /// The running line's start on each mock's scene clock, in µs.
    starts_us: Mutex<Vec<u64>>,
    pieces: Mutex<Vec<(u64, Stream, Vec<u8>)>>,
    /// The terminal both streams stand for while a recording runs.
    terminal: Mutex<Option<TapTerminal>>,
    /// The last screen of a full-screen view since the last take.
    screen: Mutex<Option<String>>,
}

impl std::fmt::Debug for Tape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Tape").finish_non_exhaustive()
    }
}

impl Tape {
    /// Starts a line at `starts_us` on the mocks' scene clocks.
    fn start(&self, starts_us: &[u64]) {
        assert_eq!(starts_us.len(), self.mocks.len(), "a start for each mock");
        starts_us.clone_into(
            &mut self
                .starts_us
                .lock()
                .expect("a writer never panics holding the tape"),
        );
    }

    /// The scene time of a write now, in µs: the line's start on the first mock's clock, plus the scene time
    /// since the start of the last reading or log line any mock sent during the line.
    fn now_us(&self) -> u64 {
        let starts_us = self
            .starts_us
            .lock()
            .expect("a writer never panics holding the tape");
        let since_us = self
            .mocks
            .iter()
            .zip(starts_us.iter())
            // a mock that sent nothing since the start has its last reading before it
            .map(|(mock, start_us)| mock.scene_sent_us().saturating_sub(*start_us))
            .max()
            .expect("a bench has at least one dongle");
        starts_us[0] + since_us
    }

    fn write(&self, stream: Stream, data: &[u8]) {
        let at_us = self.now_us();
        let mut pieces = self
            .pieces
            .lock()
            .expect("a writer never panics holding the tape");
        match pieces.last_mut() {
            // writeln! writes a line in several calls: one piece while nothing new came from the mocks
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

/// The computer's clock of a bench goes with the scene, so the times that `pw` prints are the same on every run.
impl Clock for Tape {
    fn now(&self) -> SystemTime {
        UNIX_EPOCH + SCENE_START + Duration::from_micros(self.now_us())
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

    fn terminal(&self) -> Option<TapTerminal> {
        *self
            .tape
            .terminal
            .lock()
            .expect("a writer never panics holding the tape")
    }

    fn last_screen(&self, text: &str) {
        *self
            .tape
            .screen
            .lock()
            .expect("a writer never panics holding the tape") = Some(text.to_owned());
    }
}

impl Bench {
    /// A bench with `scene`, on a mock of its own.
    ///
    /// # Panics
    ///
    /// When the thread cannot get a tokio runtime or the system has no temporary folder.
    pub fn new(scene: Scene) -> Self {
        Self::with_dongles(&[Slot {
            scene,
            label: "",
            usb_path: BENCH_USB_PATH,
        }])
    }

    /// A bench with one dongle per slot, each on a mock of its own. The first dongle has the serial number of a
    /// bench with one dongle; each further one has a serial number of its own.
    ///
    /// # Panics
    ///
    /// When `slots` is empty, two slots share a USB path, the thread cannot get a tokio runtime, or the system has no
    /// temporary folder.
    pub fn with_dongles(slots: &[Slot]) -> Self {
        Self::build(slots, MockDevice::start_with)
    }

    /// A bench with `scene` on a dongle whose firmware is on another wire line of `portwright_api` (CLI-66), until
    /// `pw fw update` writes one of this line.
    ///
    /// # Panics
    ///
    /// When the thread cannot get a tokio runtime or the system has no temporary folder.
    pub fn other_line(scene: Scene, line: OtherLine) -> Self {
        let slot = Slot {
            scene,
            label: "",
            usb_path: BENCH_USB_PATH,
        };
        Self::build(&[slot], |path, state| {
            MockDevice::start_other_line(path, state, line)
        })
    }

    /// A bench with a dongle whose firmware speaks another version of WireWeaver's own protocol: `pw` lists it, and
    /// every connect is refused.
    ///
    /// # Panics
    ///
    /// When the thread cannot get a tokio runtime or the system has no temporary folder.
    pub fn other_protocol(protocol: OtherProtocol) -> Self {
        let slot = Slot {
            scene: Scene::Phone,
            label: "",
            usb_path: BENCH_USB_PATH,
        };
        Self::build(&[slot], |path, state| {
            MockDevice::start_other_protocol(path, state, protocol)
        })
    }

    /// A bench with `count` boards as they come from assembly, in the STM32 ROM bootloader (CLI-82), and the boards
    /// themselves: their option bytes, power cuts. [Scene::BootingBoard] is on the plug of each once it runs a
    /// firmware.
    ///
    /// # Panics
    ///
    /// When `count` is 0, the thread cannot get a tokio runtime or the system has no temporary folder.
    pub fn blank_boards(count: usize) -> (Self, SimBoards) {
        let boards = SimBoards::blank((0..count).map(|_| {
            let mut state = Scene::BootingBoard.state();
            // a blank board has no label and no name of its own yet
            state.label.clear();
            (mock_path("blank"), state)
        }));
        let bench = Self::assemble(boards.mocks(), vec![]);
        let rom_boards = Boards::Sim(boards.clone());
        let host = bench.host.clone().with_rom_boards(rom_boards);
        (Bench { host, ..bench }, boards)
    }

    fn build(slots: &[Slot], start: impl Fn(&str, MockState) -> MockDevice) -> Self {
        let runtime = runtime();
        let mut slots: Vec<(usize, &Slot)> = slots.iter().enumerate().collect();
        slots.sort_by_key(|(_, slot)| slot.usb_path);
        let mut mocks = Vec::with_capacity(slots.len());
        let mut entries = Vec::with_capacity(slots.len());
        for (index, (nth, slot)) in slots.iter().enumerate() {
            assert!(
                entries
                    .iter()
                    .all(|e: &portwright_core::DeviceEntry| e.path != slot.usb_path),
                "two dongles at USB path {}",
                slot.usb_path
            );
            let mock = Arc::new(start(&mock_path(slot.scene), slot.state(*nth)));
            let mut entry = runtime.block_on(mock.bench_entry_at(slot.usb_path));
            entry.index = index;
            mocks.push(mock);
            entries.push(entry);
        }
        Self::assemble(mocks, entries)
    }

    /// The bench around `mocks`, of which `entries` are on USB from the start.
    fn assemble(mocks: Vec<Arc<MockDevice>>, entries: Vec<portwright_core::DeviceEntry>) -> Self {
        assert!(!mocks.is_empty(), "a bench has at least one dongle");
        let runtime = runtime();
        let tape = Arc::new(Tape {
            mocks: mocks.clone(),
            starts_us: Mutex::default(),
            pieces: Mutex::default(),
            terminal: Mutex::default(),
            screen: Mutex::default(),
        });
        let sink = |stream| {
            Sink::Tap(Arc::new(TapeStream {
                tape: tape.clone(),
                stream,
            }))
        };
        let mut host = Host::isolated(entries)
            .with_releases(Arc::new(MockReleases::new(LATEST_RELEASE)))
            .with_clock(tape.clone());
        if let Some(first) = mocks.first() {
            // the first dongle's probe, attached to the scene's board (CORE-22)
            host = host.with_probes(first.probes());
        }
        host.stdout = sink(Stream::Stdout);
        host.stderr = sink(Stream::Stderr);
        let dir = tempfile::tempdir().expect("the system has a temporary folder");
        host.dir = Some(dir.path().to_path_buf());
        Bench {
            dir,
            mocks,
            runtime,
            host,
            tape,
            pause: PAUSE_DEFAULT,
        }
    }

    /// The same bench with firmware releases from `releases`: offline, a corrupt image.
    #[must_use]
    pub fn with_releases(mut self, releases: MockReleases) -> Self {
        self.host.releases = Some(Arc::new(releases));
        self
    }

    /// The same bench with the firmware `variant` on every dongle.
    #[must_use]
    pub fn with_variant(self, variant: FirmwareVariant) -> Self {
        for mock in &self.mocks {
            self.runtime
                .block_on(mock.with(move |s| s.firmware_variant = variant));
        }
        self
    }

    /// The same bench on a terminal where a person types `lines`, one for each question `pw` asks.
    #[must_use]
    pub fn with_typed(mut self, lines: &str) -> Self {
        self.host.stdin = Source::Typed(Arc::new(Mutex::new(lines.as_bytes().to_vec())));
        self.set_terminal(Some(TERMINAL));
        self
    }

    /// The same bench with a `pw` that says it is `version`, as after an update of `pw` alone.
    #[must_use]
    pub fn with_pw_version(mut self, version: &str) -> Self {
        self.host.pw_version = version.to_owned();
        self
    }

    /// The same bench with `pause` between command lines.
    #[must_use]
    pub fn with_pause(mut self, pause: Duration) -> Self {
        self.pause = pause;
        self
    }

    /// The folder `pw` writes and reads relative file arguments in (`--out run.jsonl`), removed with the bench.
    pub fn dir(&self) -> &std::path::Path {
        self.dir.path()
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
    /// When the line does not split or does not start with `pw` (or `echo ... | pw`), when `pw` prints something that
    /// is not UTF-8.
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
        let run = self.run_line(line.to_owned(), args);
        self.host.stdin.set(&[]);
        run
    }

    /// Runs `pw` with `args`, the first of them `pw`, then waits [Bench::pause] of scene time.
    ///
    /// # Panics
    ///
    /// As [Bench::run], and when an argument holds a NUL byte.
    pub fn run_args(&self, args: Vec<String>) -> Run {
        let line = shlex::try_join(args.iter().map(String::as_str))
            .expect("pw's arguments hold no NUL byte");
        self.run_line(line, args)
    }

    /// Runs `args`, shown as `line`.
    fn run_line(&self, line: String, args: Vec<String>) -> Run {
        assert_eq!(
            args.first().map(String::as_str),
            Some("pw"),
            "`{line}` starts with pw"
        );
        let starts_us = self.clocks();
        self.tape.start(&starts_us);
        let code = portwright_cli::run(args, &self.host);
        let pieces = self.tape.take();
        let screen = self
            .tape
            .screen
            .lock()
            .expect("a writer never panics holding the tape")
            .take();
        let text_of = |stream| {
            pieces
                .iter()
                .filter(|piece| piece.stream == stream)
                .map(|piece| piece.text.as_str())
                .collect()
        };
        let run = Run {
            line,
            start: Duration::from_micros(starts_us[0]),
            stdout: text_of(Stream::Stdout),
            stderr: text_of(Stream::Stderr),
            pieces,
            code,
            screen,
        };
        self.rest();
        run
    }

    /// Runs `lines` one after the other and answers them as a person's terminal shows them: each line after `$ `,
    /// its stdout, its stderr, and `[exit N]` when it failed.
    pub fn transcript(&self, lines: &[&str]) -> String {
        let runs: Vec<Run> = lines.iter().map(|line| self.run(line)).collect();
        transcript(&runs)
    }

    /// Runs `lines` one after the other on [TERMINAL] and answers both the [Bench::transcript] and the terminal
    /// recording. The transcript is the recording's text without its colours; a full-screen view shows its last
    /// screen.
    ///
    /// # Panics
    ///
    /// As [Bench::run].
    pub fn record(&self, lines: &[&str]) -> Recording {
        self.set_terminal(Some(TERMINAL));
        let runs: Vec<Run> = lines.iter().map(|line| self.run(line)).collect();
        self.set_terminal(None);
        let transcript = transcript(&runs);
        let mut columns = usize::from(TERMINAL.columns);
        let mut rows = 1;
        for line in transcript.lines() {
            columns = columns.max(line.chars().count());
            rows += 1;
        }
        let rows = if runs.iter().any(|run| run.screen.is_some()) {
            usize::from(TERMINAL.rows)
        } else {
            rows.min(cast::ROWS_MAX)
        };
        let cast = cast::write(&runs, self.pause, columns, rows);
        Recording { transcript, cast }
    }

    /// Makes both streams stand for `terminal`, or for none.
    fn set_terminal(&self, terminal: Option<TapTerminal>) {
        *self
            .tape
            .terminal
            .lock()
            .expect("a writer never panics holding the tape") = terminal;
    }

    /// Moves the scene of every dongle on by `by`, as if the bench sat that long with nothing typed.
    pub fn wait(&self, by: Duration) {
        for mock in &self.mocks {
            self.runtime.block_on(mock.advance(by));
        }
    }

    /// Sets the computer's VBUS at no load on every dongle's receptacle, as a PD charger on the host side would
    /// after it raised VBUS.
    pub fn set_host_vbus(&self, volts: f64) {
        for mock in &self.mocks {
            self.runtime.block_on(mock.set_host_vbus(volts));
        }
    }

    /// Runs `f` on the state of the first dongle's mock and waits for it: for what a test sets up that `pw` cannot
    /// reach, such as a crash record.
    pub fn with_state<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut portwright_core::mock::MockState) -> R + Send + 'static,
    ) -> R {
        self.runtime.block_on(self.mocks[0].with(f))
    }

    /// The mock of the first dongle in `pw device list`, for what `pw` cannot reach.
    pub fn mock(&self) -> &MockDevice {
        &self.mocks[0]
    }

    /// Takes the job lock of the first dongle as another job on this PC would (CORE-8, `pw device lock`), in the
    /// lock folder of this bench's host: `pw` lines on this bench find the dongle held until the lock is dropped.
    ///
    /// # Panics
    ///
    /// When the lock cannot be taken, e.g. this bench already holds it.
    pub fn hold(&self, label: &str) -> portwright_core::lock::DongleLock {
        let options = portwright_core::lock::LockOptions::new(Duration::ZERO, label).in_dir(
            self.host
                .lock_dir
                .clone()
                .expect("an isolated host has a lock folder"),
        );
        self.runtime.block_on(async {
            let entry = self.mocks[0].bench_entry().await;
            portwright_core::lock::DongleLock::acquire_job(&entry, &options)
                .await
                .expect("the lock of a bench's dongle is free")
        })
    }

    /// The scene clock of each dongle, in µs.
    fn clocks(&self) -> Vec<u64> {
        self.mocks
            .iter()
            .map(|mock| {
                self.runtime
                    .block_on(mock.scene_clock())
                    .expect("a bench's mock always has a scene")
            })
            .collect()
    }

    /// Moves each scene clock on by the pause.
    fn rest(&self) {
        for mock in &self.mocks {
            self.runtime.block_on(mock.advance(self.pause));
        }
    }
}

fn runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a thread can build a tokio runtime")
}

/// A path for a new mock: the in-process registry is per process, every mock needs its own.
fn mock_path(what: impl std::fmt::Display) -> String {
    static NEXT: AtomicU32 = AtomicU32::new(0);
    format!("bench/{what}/{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// One dongle of a bench with several ([Bench::with_dongles]).
#[derive(Clone, Copy, Debug)]
pub struct Slot {
    /// What is on its receptacle.
    pub scene: Scene,
    /// The label it started with, as `pw device list` shows it; empty for none.
    pub label: &'static str,
    /// Its USB path, such as `3-2`.
    pub usb_path: &'static str,
}

impl Slot {
    /// The mock state of the slot given `nth` in [Bench::with_dongles]: the scene's, with a chip UID of its own
    /// from the second slot on, and the slot's label.
    fn state(&self, nth: usize) -> portwright_core::mock::MockState {
        let mut state = self.scene.state();
        // the wafer coordinates of the UID differ from chip to chip
        let step = u8::try_from(nth).expect("fewer than 256 dongles on a bench");
        state.uid[1] = state.uid[1].wrapping_add(step.wrapping_mul(7));
        state.uid[3] = state.uid[3].wrapping_sub(step.wrapping_mul(3));
        state.serial = state.uid.iter().map(|b| format!("{b:02X}")).collect();
        self.label.clone_into(&mut state.label);
        state
    }
}

/// `runs` as a person's terminal shows them, without colours: each line after `$ `, its stdout and stderr (or the
/// last screen of a full-screen view), and `[exit N]` when it failed.
fn transcript(runs: &[Run]) -> String {
    let mut transcript = String::new();
    for run in runs {
        transcript.push_str("$ ");
        transcript.push_str(&run.line);
        transcript.push('\n');
        match &run.screen {
            Some(screen) => transcript.push_str(screen),
            None => {
                transcript.push_str(&cast::plain(&run.stdout));
                transcript.push_str(&cast::plain(&run.stderr));
            }
        }
        if let Some(exit) = exit_line(run.code) {
            transcript.push_str(&exit);
        }
    }
    transcript
}

/// The line a transcript adds after a failed command: `[exit N]`.
fn exit_line(code: ExitCode) -> Option<String> {
    (code != ExitCode::Success).then(|| format!("[exit {}]\n", code.code()))
}
