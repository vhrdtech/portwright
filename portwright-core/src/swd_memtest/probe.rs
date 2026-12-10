//! The memtest over a real probe (feature `probe-rs`): open a probe at a given SWD speed, attach, halt the core,
//! save the region, run patterns, put the region back and let the core run on.

use super::{MemtestTarget, Pattern, PatternResult, ProbeSource, Region, WordMemory, run_pattern};
use probe_rs::probe::{DebugProbeSelector, list::Lister};
use probe_rs::{Core, MemoryInterface, Permissions, Session};
use std::time::Duration;

impl WordMemory for Core<'_> {
    type Error = probe_rs::Error;

    fn read_words(&mut self, addr: u64, buf: &mut [u32]) -> Result<(), probe_rs::Error> {
        self.read_32(addr, buf)
    }

    fn write_words(&mut self, addr: u64, data: &[u32]) -> Result<(), probe_rs::Error> {
        self.write_32(addr, data)
    }

    fn write_bytes(&mut self, addr: u64, data: &[u8]) -> Result<(), probe_rs::Error> {
        self.write_8(addr, data)
    }
}

/// Debug probes on USB, through probe-rs.
#[derive(Debug, Default)]
pub struct ProbeRs;

impl ProbeSource for ProbeRs {
    fn attach(
        &self,
        probe: &str,
        chip: &str,
        speed_khz: u32,
    ) -> anyhow::Result<Box<dyn MemtestTarget>> {
        Ok(Box::new(Target::attach(probe, chip, speed_khz)?))
    }
}

/// An attached target, at the SWD speed the probe accepted.
pub struct Target {
    session: Session,
    speed_khz: u32,
}

impl Target {
    /// Opens `probe` (`VID:PID[:SERIAL]`), sets the SWD speed and attaches to `chip` (a probe-rs target name).
    ///
    /// # Errors
    ///
    /// When the probe is not found, refuses the speed, or the target does not answer.
    pub fn attach(probe: &str, chip: &str, speed_khz: u32) -> anyhow::Result<Self> {
        let selector: DebugProbeSelector = probe.parse()?;
        let mut probe = Lister::new().open(selector)?;
        let speed_khz = probe.set_speed(speed_khz)?;
        let session = probe.attach(chip, Permissions::default())?;
        Ok(Target { session, speed_khz })
    }
}

impl MemtestTarget for Target {
    fn speed_khz(&self) -> u32 {
        self.speed_khz
    }

    fn largest_ram(&self) -> Option<Region> {
        self.session
            .target()
            .memory_map
            .iter()
            .filter_map(|r| r.as_ram_region())
            .max_by_key(|r| r.range.end - r.range.start)
            .map(|r| Region {
                base: r.range.start,
                words: ((r.range.end - r.range.start) / 4) as usize,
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
        let mut core = self.session.core(0)?;
        core.halt(Duration::from_millis(500))?;
        let mut saved = vec![0u32; if restore { region.words } else { 0 }];
        if restore {
            core.read_32(region.base, &mut saved)?;
        }
        let mut results = Vec::with_capacity(patterns.len());
        let outcome = patterns.iter().try_for_each(|&p| {
            let r = run_pattern(&mut core, region, p, seed)?;
            on_result(&r);
            results.push(r);
            Ok::<_, probe_rs::Error>(())
        });
        if restore {
            core.write_32(region.base, &saved)?;
            core.run()?;
        }
        outcome?;
        Ok(results)
    }
}
