//! Test harness: runs `pw` command lines in-process against mock bench scenes (CORE-17, CLI-57).
//!
//! A [Bench] holds one mock dongle with a [Scene] on its receptacle, or several ([Bench::with_dongles]). [Bench::run]
//! runs one command line through the CLI's own entry, [portwright_cli::run], on an isolated host: stdout and stderr
//! in buffers, no config files or environment, only these mocks as devices. State carries from line to line, as on
//! a real bench. [Bench::script] runs a shell script whose `pw` lines reach the same bench ([script]).
//!
//! Every line starts at a fixed scene time, [Bench::pause] after the last reading or log line the host got (or
//! after the previous line's start when it got none). The mock's clock runs on while a host still observes after
//! its last reading, for as long as the host takes to stop; starting from the last output instead of from where the
//! clock stopped keeps that host timing out of the next line. Transcripts are the same on every run and PC.

#[cfg(unix)]
pub mod script;

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use portwright_cli::exit::ExitCode;
use portwright_cli::host::Host;
pub use portwright_core::mock::release::MockReleases;
pub use portwright_core::mock::scene::Scene;
use portwright_core::mock::{BENCH_USB_PATH, MockDevice};

/// Scene time between the end of one command line and the start of the next: about how long a person takes to
/// read the output and type the next command.
pub const PAUSE_DEFAULT: Duration = Duration::from_secs(2);

/// The latest firmware release a bench's host finds (CLI-60): one minor after the version a scene's dongle runs.
pub const LATEST_RELEASE: [u32; 3] = [0, 25, 0];

/// One mock dongle with a scene, or several, and the host `pw` runs on.
pub struct Bench {
    /// In USB path order, as `pw device list` numbers them.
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
    /// When `slots` is empty, two slots share a USB path, or the thread cannot get a tokio runtime.
    pub fn with_dongles(slots: &[Slot]) -> Self {
        assert!(!slots.is_empty(), "a bench has at least one dongle");
        // the in-process registry is per process: every mock needs its own path
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("a thread can build a tokio runtime");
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
            let path = format!(
                "bench/{}/{}",
                slot.scene,
                NEXT.fetch_add(1, Ordering::Relaxed)
            );
            let mock = MockDevice::start_with(&path, slot.state(*nth));
            let mut entry = runtime.block_on(mock.bench_entry_at(slot.usb_path));
            entry.index = index;
            mocks.push(mock);
            entries.push(entry);
        }
        Bench {
            mocks,
            runtime,
            host: Host::isolated(entries)
                .with_releases(Arc::new(MockReleases::new(LATEST_RELEASE))),
            pause: PAUSE_DEFAULT,
        }
    }

    /// The same bench with firmware releases from `releases`: offline, a corrupt image.
    #[must_use]
    pub fn with_releases(mut self, releases: MockReleases) -> Self {
        self.host.releases = Some(Arc::new(releases));
        self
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
    /// When the line does not split or does not start with `pw` (or `echo ... | pw`), when `pw` prints something that
    /// is not UTF-8, or when the mock's clock ran on past the last output longer than the pause.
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
        let run = self.run_args(args);
        self.host.stdin.set(&[]);
        run
    }

    /// Runs `pw` with `args`, the first of them `pw`, then waits [Bench::pause] of scene time.
    ///
    /// # Panics
    ///
    /// As [Bench::run].
    pub fn run_args(&self, args: Vec<String>) -> Run {
        assert_eq!(
            args.first().map(String::as_str),
            Some("pw"),
            "`{args:?}` starts with pw"
        );
        let starts_us = self
            .clocks()
            .into_iter()
            .map(|(now_us, _)| now_us)
            .collect::<Vec<_>>();
        let code = portwright_cli::run(args, &self.host);
        let run = Run {
            stdout: String::from_utf8(self.host.stdout.take()).expect("pw prints UTF-8 on stdout"),
            stderr: String::from_utf8(self.host.stderr.take()).expect("pw prints UTF-8 on stderr"),
            code,
        };
        self.rest_after(&starts_us);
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

    /// The scene clock of each dongle and its last output, in µs.
    fn clocks(&self) -> Vec<(u64, u64)> {
        self.mocks
            .iter()
            .map(|mock| {
                self.runtime
                    .block_on(mock.scene_clock())
                    .expect("a bench's mock always has a scene")
            })
            .collect()
    }

    /// Sets each scene clock to the pause after its last output since its start in `starts_us`.
    fn rest_after(&self, starts_us: &[u64]) {
        let pause_us = u64::try_from(self.pause.as_micros()).expect("a pause under 584,000 years");
        for ((mock, (now_us, shown_us)), start_us) in
            self.mocks.iter().zip(self.clocks()).zip(starts_us)
        {
            let from_us = (*start_us).max(shown_us);
            assert!(
                now_us <= from_us + pause_us,
                "the mock's clock ran {} ms past the last output, longer than the {:?} pause: raise it with with_pause",
                (now_us - from_us) / 1_000,
                self.pause
            );
            self.runtime
                .block_on(mock.advance(Duration::from_micros(from_us + pause_us - now_us)));
        }
    }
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
