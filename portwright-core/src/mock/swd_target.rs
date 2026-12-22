//! The SWD target of a bench scene (CORE-22): the board of [Scene::BootingBoard] behind the mock dongle's CMSIS-DAP
//! probe, so `pw swd memtest` runs on a bench as it does through probe-rs on a real one.
//!
//! The probe connects under the firmware's rules ([MockState::swd_connect]). The board is an STM32G0B1 with 144 KiB of
//! RAM. It answers only while it has power, and its RAM keeps what the memtest writes. Its SWD lines carry a clock up to [CLEAN_KHZ_MAX] without errors; above it,
//! about one word in [ERROR_EVERY_WORDS] reads back with one bit flipped, as a link with slow edges does. The RAM
//! itself is never wrong. The time a pattern takes is counted from the words it moves at the speed, so the output is
//! the same on every run.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{bail, ensure};
use portwright_api::{Cause, Hertz, Orientation, SbuFunction, SwdSession};
use portwright_board::pins::Holder;
use portwright_board::sbu::path::Status;
use portwright_board::sbu::turn;
use tokio::sync::mpsc;
use wire_weaver::CommonError;

use super::scene::Scene;
use super::{Job, MockState};
use crate::swd_memtest::{
    MemtestTarget, PORTWRIGHT_PROBE, Pattern, PatternResult, ProbeSource, Region, WordMemory,
    run_pattern,
};

/// The probe-rs name of the board's chip family; `--chip` takes any of its packages (`STM32G0B1CETx`, ...).
pub const CHIP_FAMILY: &str = "STM32G0B1";

/// Start of the board's RAM.
const RAM_BASE: u64 = 0x2000_0000;

/// Words of the board's RAM: 144 KiB.
const RAM_WORDS: usize = 144 * 1024 / 4;

/// The fastest SWD clock the board's lines carry without errors, in kHz.
pub const CLEAN_KHZ_MAX: u32 = 2_000;

/// Above [CLEAN_KHZ_MAX], about one word read in this many comes back with a bit flipped.
pub const ERROR_EVERY_WORDS: u64 = 20_000;

/// Time per word moved on the link: the probe's share of a transfer, plus [WORD_CYCLES] SWD clock cycles. Gives the
/// 54 kB/s at 3 MHz that the datasheet states for a memory read.
const WORD_OVERHEAD_NS: u64 = 60_000;
const WORD_CYCLES: u64 = 40;

/// Seed of the link errors: the same errors on every run.
const ERROR_SEED: u64 = 0x5EED_0005_D0FF_0001;

/// The debug probe of a mock dongle: attaches to the SWD target of its scene.
#[derive(Debug)]
pub struct MockProbes {
    jobs: mpsc::UnboundedSender<Job>,
}

impl MockProbes {
    pub(super) fn new(jobs: mpsc::UnboundedSender<Job>) -> Arc<Self> {
        Arc::new(MockProbes { jobs })
    }

    /// Runs `f` on the mock's state and waits for it, from a thread outside any async runtime.
    fn with<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut MockState) -> R + Send + 'static,
    ) -> anyhow::Result<R> {
        let (done, result) = std::sync::mpsc::channel();
        let job: Job = Box::new(move |server| {
            let r = f(&mut server.state);
            server.state.scene_refresh();
            server.mark_all_changed();
            _ = done.send(r);
        });
        ensure!(self.jobs.send(job).is_ok(), "the mock dongle has stopped");
        Ok(result.recv()?)
    }
}

/// Whether `probe` (`VID:PID[:SERIAL]`) selects the mock dongle's probe.
fn is_portwright(probe: &str) -> bool {
    let probe = probe.to_ascii_lowercase();
    probe == PORTWRIGHT_PROBE || probe.starts_with(&format!("{PORTWRIGHT_PROBE}:"))
}

impl ProbeSource for MockProbes {
    fn attach(
        &self,
        probe: &str,
        chip: &str,
        speed_khz: u32,
    ) -> anyhow::Result<Box<dyn MemtestTarget>> {
        ensure!(is_portwright(probe), "no debug probe matches `{probe}`");
        let asked_hz = speed_khz.saturating_mul(1_000);
        let answer = self.with(move |s| {
            match s.swd_connect(asked_hz) {
                Err(CommonError::InUse { .. }) => {
                    return Err(
                        "the probe cannot connect: another function holds SBU (`pw sbu release`)",
                    );
                }
                Err(_) => return Err("the probe cannot connect"),
                Ok(()) => {}
            }
            let scene = s.scene.as_ref().map(|sc| sc.scene);
            if scene != Some(Scene::BootingBoard) {
                return Err(
                    "no target answers on SWD: the device under test has no SWD on its SBU pins",
                );
            }
            if !matches!(s.plug_vbus, portwright_api::VbusState::On) {
                return Err("the target does not answer: it has no power (`pw power on`)");
            }
            Ok(s.swd_clock_hz().unwrap_or(asked_hz) / 1_000)
        })?;
        let clock_khz = match answer {
            Ok(khz) => khz,
            Err(reason) => {
                // without a session of this probe there is nothing to end
                self.with(|s| {
                    if s.sbu_function == SbuFunction::Swd {
                        s.swd_disconnect();
                    }
                })?;
                bail!(reason);
            }
        };
        if !chip.to_ascii_uppercase().starts_with(CHIP_FAMILY) {
            self.with(MockState::swd_disconnect)?;
            bail!("the target is an {CHIP_FAMILY}, not `{chip}`");
        }
        Ok(Box::new(Target {
            probes: MockProbes {
                jobs: self.jobs.clone(),
            },
            speed_khz,
            clock_khz,
            ram: (0..RAM_WORDS).map(app_word).collect(),
        }))
    }
}

/// What the board's app keeps in a RAM word before the memtest: anything, as long as it is the same on every run.
fn app_word(index: usize) -> u32 {
    (index as u32).wrapping_mul(0x9E37_79B9).rotate_left(7)
}

impl MockState {
    /// A debugger's `DAP_Connect` at `asked_hz`, under the firmware's rules: the lines need VIO and nothing else on
    /// them; the plug CC is driven unless another function has it; the clock is capped to what the lines carry.
    ///
    /// # Errors
    ///
    /// `NoPower` with `Cause::Vio`, `Refused` without the I/O expander, `InUse` with the holder of the lines.
    pub fn swd_connect(&mut self, asked_hz: u32) -> Result<(), CommonError<'static, Cause>> {
        self.check_sbu_supplies()?;
        self.take_sbu(SbuFunction::Swd)?;
        if let Err(e) = self.check_sbu_path() {
            self.swd_disconnect();
            return Err(e);
        }
        if self.claims_now().claim(Holder::SwdCc).is_ok() {
            let _held = self.claims.claim(Holder::SwdCc);
        }
        self.swd_session = SwdSession::Connected {
            clock: Hertz::base(turn::swclk_hz(asked_hz, self.vio_mv)),
            orientation: match self.orientation {
                Orientation::Swapped => Orientation::Swapped,
                // the scenes' cables are in the normal way, and the target's SWCLK pull-down says so
                Orientation::Auto | Orientation::Normal => Orientation::Normal,
            },
        };
        Ok(())
    }

    /// `DAP_Disconnect`: the lines go Hi-Z and the plug CC is free.
    pub fn swd_disconnect(&mut self) {
        self.sbu_function = SbuFunction::Off;
        self.swd_session = SwdSession::Idle;
        self.claims.release(Holder::SwdCc);
        self.follow_sbu();
    }

    /// The session drives the plug CC as the source of a debug accessory.
    pub fn swd_drives_cc(&self) -> bool {
        self.claims.holds_any(Holder::SwdCc)
    }

    fn swd_clock_hz(&self) -> Option<u32> {
        match &self.swd_session {
            SwdSession::Connected { clock, .. } => Some(clock.to_f64() as u32),
            _ => None,
        }
    }

    /// A session whose lines are connected.
    fn swd_ready(&mut self) -> bool {
        self.sbu_function == SbuFunction::Swd && self.follow_sbu() == Status::Ready
    }
}

/// The scene's board, attached.
struct Target {
    probes: MockProbes,
    /// As the probe answers it: CMSIS-DAP does not tell the debugger that the clock was capped.
    speed_khz: u32,
    /// The SWCLK in use.
    clock_khz: u32,
    ram: Vec<u32>,
}

impl Drop for Target {
    fn drop(&mut self) {
        // a mock that already stopped has no session left to end
        _ = self.probes.with(MockState::swd_disconnect);
    }
}

impl MemtestTarget for Target {
    fn speed_khz(&self) -> u32 {
        self.speed_khz
    }

    fn largest_ram(&self) -> Option<Region> {
        Some(Region {
            base: RAM_BASE,
            words: RAM_WORDS,
        })
    }

    fn run(
        &mut self,
        region: Region,
        patterns: &[Pattern],
        seed: u64,
        restore: bool,
        on_result: &mut dyn FnMut(&PatternResult),
    ) -> anyhow::Result<Vec<PatternResult>> {
        ensure!(
            self.probes.with(MockState::swd_ready)?,
            "the target does not answer: the probe lost the SBU lines"
        );
        let saved = self.ram.clone();
        let mut link = Link {
            ram: &mut self.ram,
            word_ns: WORD_OVERHEAD_NS + WORD_CYCLES * 1_000_000 / u64::from(self.clock_khz.max(1)),
            noisy: self.clock_khz > CLEAN_KHZ_MAX,
            words_moved: 0,
            errors: ErrorStream(ERROR_SEED),
        };
        let mut results = Vec::with_capacity(patterns.len());
        let outcome = patterns.iter().try_for_each(|&p| {
            let r = run_pattern(&mut link, region, p, seed)?;
            on_result(&r);
            results.push(r);
            Ok::<_, Fault>(())
        });
        if restore {
            self.ram = saved;
        }
        outcome?;
        Ok(results)
    }
}

/// An access outside the board's RAM: the target answers it with a fault.
#[derive(Debug, thiserror::Error)]
#[error("the target answered an access to {addr:#010x} with a fault")]
struct Fault {
    addr: u64,
}

/// The SWD link to the board's RAM.
struct Link<'r> {
    ram: &'r mut [u32],
    /// Time per word moved, in ns.
    word_ns: u64,
    /// The clock is above [CLEAN_KHZ_MAX]: reads flip a bit now and then.
    noisy: bool,
    words_moved: u64,
    errors: ErrorStream,
}

impl Link<'_> {
    /// The RAM index of `words` words from `addr`, or the fault the target answers.
    fn index(&self, addr: u64, words: usize) -> Result<usize, Fault> {
        let end = addr + 4 * words as u64;
        if addr < RAM_BASE || end > RAM_BASE + 4 * self.ram.len() as u64 || !addr.is_multiple_of(4)
        {
            return Err(Fault { addr });
        }
        Ok(((addr - RAM_BASE) / 4) as usize)
    }
}

impl WordMemory for Link<'_> {
    type Error = Fault;

    fn read_words(&mut self, addr: u64, buf: &mut [u32]) -> Result<(), Fault> {
        let at = self.index(addr, buf.len())?;
        self.words_moved += buf.len() as u64;
        for (k, word) in buf.iter_mut().enumerate() {
            *word = self.ram[at + k];
            if self.noisy
                && let Some(bit) = self.errors.next_flip()
            {
                *word ^= 1 << bit;
            }
        }
        Ok(())
    }

    fn write_words(&mut self, addr: u64, data: &[u32]) -> Result<(), Fault> {
        let at = self.index(addr, data.len())?;
        self.words_moved += data.len() as u64;
        self.ram[at..at + data.len()].copy_from_slice(data);
        Ok(())
    }

    fn write_bytes(&mut self, addr: u64, data: &[u8]) -> Result<(), Fault> {
        let first = addr & !3;
        let words = (addr + data.len() as u64).div_ceil(4) - first / 4;
        let at = self.index(first, words as usize)?;
        // a byte access takes as long on the wire as a word access
        self.words_moved += data.len() as u64;
        for (k, &byte) in data.iter().enumerate() {
            let a = addr + k as u64;
            let word = &mut self.ram[at + ((a - first) / 4) as usize];
            let mut bytes = word.to_le_bytes();
            bytes[(a % 4) as usize] = byte;
            *word = u32::from_le_bytes(bytes);
        }
        Ok(())
    }

    fn link_time(&self) -> Option<Duration> {
        Some(Duration::from_nanos(self.words_moved * self.word_ns))
    }
}

/// xorshift64*: which words read back wrong, and which bit flips.
struct ErrorStream(u64);

impl ErrorStream {
    /// The bit that flips in the next word read, `None` for most words.
    fn next_flip(&mut self) -> Option<u32> {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        r.is_multiple_of(ERROR_EVERY_WORDS)
            .then_some(((r >> 40) % 32) as u32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_come_about_once_in_the_stated_words() {
        let mut errors = ErrorStream(ERROR_SEED);
        let flips = (0..2_000_000)
            .filter(|_| errors.next_flip().is_some())
            .count();
        // 100 expected
        assert!((70..130).contains(&flips), "{flips}");
    }

    #[test]
    fn byte_writes_land_in_their_lane() {
        let mut ram = vec![0u32; 4];
        let mut link = Link {
            ram: &mut ram,
            word_ns: 1,
            noisy: false,
            words_moved: 0,
            errors: ErrorStream(1),
        };
        link.write_bytes(RAM_BASE + 1, &[0xAA, 0xBB, 0xCC, 0xDD])
            .unwrap();
        assert_eq!(ram, [0xCC_BB_AA_00, 0xDD, 0, 0]);
    }

    #[test]
    fn an_access_outside_the_ram_faults() {
        let mut ram = vec![0u32; 4];
        let mut link = Link {
            ram: &mut ram,
            word_ns: 1,
            noisy: false,
            words_moved: 0,
            errors: ErrorStream(1),
        };
        let mut buf = [0u32; 2];
        assert!(link.read_words(RAM_BASE + 12, &mut buf).is_err());
        assert!(link.read_words(RAM_BASE - 4, &mut buf).is_err());
        assert!(link.read_words(RAM_BASE + 8, &mut buf).is_ok());
    }
}
