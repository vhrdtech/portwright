//! `portwright swd` - the SWD host on the plug SBU lines (FW-15) or the header J701 (FW-116): which of the two, the
//! cable orientation, the Hi-Z release used by bench power-cut tests, and a memtest-style integrity check of the link
//! (CLI-18). CMSIS-DAP itself is not a `portwright` subcommand: probe-rs talks to it directly over USB (see the
//! hardware checklist in `docs/nomicon/building.md`).

use crate::cli::Format;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{KeyValue, Output, Render, Spinner};
use crate::theme::Theme;
use clap::{Args, Subcommand, ValueEnum};
use portwright_core::swd_memtest::{
    MemtestTarget, PORTWRIGHT_PROBE, Pattern, PatternResult, ProbeSource, Region,
};
use portwright_core::{Dongle, Selector, api, names};
use std::io::{self, Write};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Orientation {
    /// Detected at each SWD connect from the SBU levels, normal where nothing is detected
    Auto,
    /// SBU1 = SWCLK, SBU2 = SWDIO
    Normal,
    /// SBU1 = SWDIO, SBU2 = SWCLK
    Swapped,
}

impl From<Orientation> for api::Orientation {
    fn from(o: Orientation) -> Self {
        match o {
            Orientation::Auto => api::Orientation::Auto,
            Orientation::Normal => api::Orientation::Normal,
            Orientation::Swapped => api::Orientation::Swapped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Port {
    /// The plug's SBU lines, SBU1 / SBU2
    Plug,
    /// Header J701: H1 = SWCLK, H2 = SWDIO, H3 = the target's reset (optional), at VIO
    Header,
}

impl From<Port> for api::SwdPort {
    fn from(p: Port) -> Self {
        match p {
            Port::Plug => api::SwdPort::Plug,
            Port::Header => api::SwdPort::Header,
        }
    }
}

fn fmt_orientation(o: api::Orientation) -> &'static str {
    match o {
        api::Orientation::Auto => "auto",
        api::Orientation::Normal => "normal",
        api::Orientation::Swapped => "swapped",
    }
}

#[derive(Debug, Subcommand)]
pub enum Swd {
    /// Show or set where SWD is: the plug's SBU lines or header J701, and the session there
    ///
    /// The dongle keeps the setting; `plug` is the default. The next connect of a debugger uses it; while a session
    /// runs a change is refused. On the header H1 is SWCLK and H2 is SWDIO, both at VIO. H3 is the target's reset, taken
    /// only when the debugger uses it. The plug's SBU lines stay free, for a console next to the debugger.
    ///
    /// Examples: `pw swd port`, `pw swd port header`, `pw swd port --format json`.
    Port {
        /// New port; omit to show the current one
        #[arg(value_enum)]
        port: Option<Port>,
    },

    /// Show or set the cable orientation used for SWD-over-SBU, and the one a connected session uses
    ///
    /// For SWD on the plug; the header's lines do not turn. Takes effect on the next CMSIS-DAP `DAP_Connect`; does not
    /// affect an already connected probe-rs session.
    /// With `auto` the firmware detects it at each connect from the SBU levels of a target like B129A; `in use`
    /// shows the result while a session is connected.
    ///
    /// Examples: `pw swd orientation`, `pw swd orientation auto`, `pw swd orientation --format json`.
    Orientation {
        /// New orientation; omit to show the current one
        #[arg(value_enum)]
        orientation: Option<Orientation>,
    },

    /// Release the SWD-host pins to Hi-Z, whatever the debugger does
    ///
    /// On the plug everything on the SBU lines ends, on the header only an SWD session (see `pw swd port`). For a test
    /// harness to call right before cutting the DUT's power, so nothing on the lines can back-power it.
    Release,

    /// Check the SWD link end to end: crafted patterns written to the target's RAM and read back
    ///
    /// Halts the target, saves the RAM region, runs memtest-style patterns (data bus, address bus, solid,
    /// checkerboard, address-in-address, moving inversions, byte lanes, seeded random) at each SWD speed, then
    /// restores the region and lets the target run on. Any mismatch is a link error: the address and the bits
    /// that flipped are printed. Exit code 1 on any mismatch.
    Memtest(MemtestArgs),
}

#[derive(Debug, Args)]
pub struct MemtestArgs {
    /// probe-rs target name of the chip behind the probe, e.g. STM32G0B1CETx
    #[arg(long, env = "PORTWRIGHT_SWD_CHIP")]
    chip: String,

    /// Debug probe as VID:PID[:SERIAL]; any CMSIS-DAP probe works, Portwright by default
    #[arg(long, env = "PORTWRIGHT_SWD_PROBE", default_value = PORTWRIGHT_PROBE)]
    probe: String,

    /// SWD speeds to test in kHz, comma separated; the probe may round them
    #[arg(long, value_delimiter = ',', default_value = "1000")]
    speed: Vec<u32>,

    /// Start of the RAM region (0x... or decimal); default: the chip's largest RAM region
    #[arg(long, value_parser = parse_size)]
    base: Option<u64>,

    /// Size of the region in bytes (0x..., decimal, or with K/M); default: up to the end of that RAM region
    #[arg(long, value_parser = parse_size)]
    size: Option<u64>,

    /// Patterns to run, comma separated; default: all
    #[arg(long, value_enum, value_delimiter = ',')]
    pattern: Vec<PatternArg>,

    /// Seed of the random pattern; default: from the clock (printed, so a failure can be replayed)
    #[arg(long)]
    seed: Option<u64>,

    /// Repeat the whole run this many times
    #[arg(long, default_value_t = 1)]
    passes: u32,

    /// Leave the target halted with test data in RAM instead of restoring the region and resuming
    #[arg(long)]
    no_restore: bool,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum PatternArg {
    DataBus,
    AddressBus,
    Solid,
    Checkerboard,
    AddressInAddress,
    MovingInversions,
    ByteLanes,
    Random,
}

impl From<PatternArg> for Pattern {
    fn from(p: PatternArg) -> Self {
        match p {
            PatternArg::DataBus => Pattern::DataBus,
            PatternArg::AddressBus => Pattern::AddressBus,
            PatternArg::Solid => Pattern::Solid,
            PatternArg::Checkerboard => Pattern::Checkerboard,
            PatternArg::AddressInAddress => Pattern::AddressInAddress,
            PatternArg::MovingInversions => Pattern::MovingInversions,
            PatternArg::ByteLanes => Pattern::ByteLanes,
            PatternArg::Random => Pattern::Random,
        }
    }
}

pub fn run(ctx: &Context, cmd: Swd) -> anyhow::Result<ExitCode> {
    match cmd {
        Swd::Orientation { orientation } => orientation_cmd(ctx, orientation),
        Swd::Port { port } => port_cmd(ctx, port),
        Swd::Release => release(ctx),
        Swd::Memtest(args) => memtest(ctx, args),
    }
}

/// Shows, or sets and reads back, `swd.port`.
fn port_cmd(ctx: &Context, wanted: Option<Port>) -> anyhow::Result<ExitCode> {
    let report = super::with_dongle(ctx, async |dongle| port_on(dongle, wanted).await)?;
    Output::stdout(ctx).emit(&report)?;
    Ok(match wanted {
        Some(w) if api::SwdPort::from(w) != report.port => ExitCode::Failure,
        _ => ExitCode::Success,
    })
}

async fn port_on(dongle: &Dongle, wanted: Option<Port>) -> portwright_core::Result<PortReport> {
    let swd = dongle.swd();
    if let Some(wanted) = wanted {
        swd.set_port(wanted.into()).await?;
    }
    Ok(PortReport {
        port: swd.port().await?,
        session: swd.session().await?,
    })
}

/// `swd port`: the setting, and the session that runs on it.
struct PortReport {
    port: api::SwdPort,
    session: api::SwdSession,
}

impl PortReport {
    /// SWCLK in Hz while a session runs.
    fn swclk_hz(&self) -> Option<f64> {
        match &self.session {
            api::SwdSession::Connected { clock, .. } => Some(clock.to_f64()),
            _ => None,
        }
    }
}

impl Render for PortReport {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let port = names::swd_port(self.port);
        writeln!(out, "{}: {}", th.key("port"), th.value(port))?;
        match self.swclk_hz() {
            Some(hz) => writeln!(
                out,
                "{}: {} {}",
                th.key("session"),
                th.value("connected"),
                th.dim(format!("(SWCLK {:.0} kHz)", hz / 1000.0))
            ),
            None => writeln!(out, "{}: {}", th.key("session"), th.dim("none")),
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "port": names::swd_port(self.port),
            "connected": self.swclk_hz().is_some(),
            "swclk_hz": self.swclk_hz().map(|hz| hz.round() as u64),
        })
    }
}

/// Shows, or sets and reads back, `plug.orientation`: the one orientation of everything on the plug SBU lines.
pub(crate) fn orientation_cmd(
    ctx: &Context,
    wanted: Option<Orientation>,
) -> anyhow::Result<ExitCode> {
    let report = super::with_dongle(ctx, async |dongle| {
        let setting = orientation_on(dongle, wanted).await?;
        let mut session = super::optional(dongle.swd().session().await)?;
        if dongle.swd().port().await? == api::SwdPort::Header {
            // the setting is the plug's, a session on the header does not use it
            session = Some(api::SwdSession::Idle);
        }
        Ok(OrientationReport { setting, session })
    })?;
    Output::stdout(ctx).emit(&report)?;
    Ok(match wanted {
        Some(w) if api::Orientation::from(w) != report.setting => ExitCode::Failure,
        _ => ExitCode::Success,
    })
}

async fn orientation_on(
    dongle: &Dongle,
    wanted: Option<Orientation>,
) -> portwright_core::Result<api::Orientation> {
    if let Some(wanted) = wanted {
        dongle.plug().set_orientation(wanted.into()).await?;
    }
    dongle.plug().orientation().await
}

/// `swd orientation`: the setting, and the orientation a connected session uses (`swd.session`). `session` is
/// `None` for a firmware that doesn't report it.
struct OrientationReport {
    setting: api::Orientation,
    session: Option<api::SwdSession>,
}

impl OrientationReport {
    /// The orientation in use and SWCLK in Hz, while a session is connected.
    fn in_use(&self) -> Option<(api::Orientation, f64)> {
        match &self.session {
            Some(api::SwdSession::Connected { clock, orientation }) => {
                Some((*orientation, clock.to_f64()))
            }
            _ => None,
        }
    }
}

impl Render for OrientationReport {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(
            out,
            "{}: {}",
            th.key("orientation"),
            th.value(fmt_orientation(self.setting))
        )?;
        match (self.in_use(), &self.session) {
            (Some((o, hz)), _) => writeln!(
                out,
                "{}: {} {}",
                th.key("in use"),
                th.value(fmt_orientation(o)),
                th.dim(format!("(SWD session, SWCLK {:.0} kHz)", hz / 1000.0))
            ),
            (None, Some(_)) => writeln!(
                out,
                "{}: {}",
                th.key("in use"),
                th.dim("none, no SWD session on the plug")
            ),
            (None, None) => writeln!(
                out,
                "{}: {}",
                th.key("in use"),
                th.dim("unknown, the firmware does not report the SWD session")
            ),
        }
    }

    fn json(&self) -> serde_json::Value {
        let (in_use, swclk_hz) = match self.in_use() {
            Some((o, hz)) => (
                serde_json::json!(fmt_orientation(o)),
                serde_json::json!(hz.round() as u64),
            ),
            None => (serde_json::Value::Null, serde_json::Value::Null),
        };
        serde_json::json!({
            "orientation": fmt_orientation(self.setting),
            "in_use": in_use,
            "swclk_hz": swclk_hz,
            "session_reported": self.session.is_some(),
        })
    }
}

/// What has the lines of `swd.port` after a release.
struct Released {
    /// `sbu` or `header`.
    lines: &'static str,
    function: &'static str,
    /// No SWD there, and nothing at all on SBU.
    done: bool,
}

async fn release_on(dongle: &Dongle) -> portwright_core::Result<Released> {
    dongle.swd().release().await?;
    Ok(if dongle.swd().port().await? == api::SwdPort::Header {
        let function = dongle.header().io_function().await?;
        Released {
            lines: "header",
            function: names::header_function(function),
            done: function != api::HeaderFunction::Swd,
        }
    } else {
        let function = dongle.sbu().function().await?;
        Released {
            lines: "sbu",
            function: names::sbu_function(function),
            done: function == api::SbuFunction::Off,
        }
    })
}

/// Ends the session, then reads back who has the lines.
fn release(ctx: &Context) -> anyhow::Result<ExitCode> {
    let released = super::with_dongle(ctx, async |dongle| release_on(dongle).await)?;
    Output::stdout(ctx).emit(&KeyValue(released.lines, released.function))?;
    Ok(if released.done {
        ExitCode::Success
    } else {
        ExitCode::Failure
    })
}

/// The dongle whose probe `probe` names, or `None` for another debug probe.
fn dongle_of(ctx: &Context, probe: &str) -> anyhow::Result<Option<Option<Selector>>> {
    let id = probe.get(..PORTWRIGHT_PROBE.len()).unwrap_or(probe);
    if !id.eq_ignore_ascii_case(PORTWRIGHT_PROBE) {
        return Ok(None);
    }
    Ok(Some(
        match probe[id.len()..]
            .strip_prefix(':')
            .filter(|s| !s.is_empty())
        {
            Some(serial) => Some(Selector::Serial(serial.to_owned())),
            None => super::selector(ctx)?,
        },
    ))
}

/// Attaches to the target at `khz`; the answer has the SWCLK in use. CMSIS-DAP says neither why a connect failed nor
/// that a clock was capped, so a Portwright is asked for both; one that does not answer changes nothing.
fn attach(
    ctx: &Context,
    probes: &dyn ProbeSource,
    args: &MemtestArgs,
    khz: u32,
) -> anyhow::Result<(Box<dyn MemtestTarget>, u32)> {
    let dongle = dongle_of(ctx, &args.probe)?;
    match probes.attach(&args.probe, &args.chip, khz) {
        Ok(target) => {
            let session = dongle.and_then(|d| {
                super::with_selected(ctx, d.as_ref(), async |d| d.swd().session().await).ok()
            });
            let khz = match session {
                Some(api::SwdSession::Connected { clock, .. }) => {
                    (clock.to_f64() / 1e3).round() as u32
                }
                _ => target.speed_khz(),
            };
            Ok((target, khz))
        }
        Err(failed) => {
            let supply = dongle.map(|d| {
                super::with_selected(ctx, d.as_ref(), async |d| d.swd().check_supply().await)
            });
            Err(match supply {
                Some(Err(e))
                    if e.downcast_ref::<portwright_core::Error>()
                        .is_some_and(|e| e.device_kind().is_some()) =>
                {
                    e
                }
                _ => failed,
            })
        }
    }
}

fn memtest(ctx: &Context, args: MemtestArgs) -> anyhow::Result<ExitCode> {
    let patterns: Vec<Pattern> = if args.pattern.is_empty() {
        Pattern::ALL.to_vec()
    } else {
        args.pattern.iter().map(|&p| p.into()).collect()
    };
    let seed = args.seed.unwrap_or_else(|| {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(1)
    });
    let probes = ctx
        .host
        .probes
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("this host has no debug probes"))?;
    let mut all = Vec::new();

    for pass in 1..=args.passes {
        for &speed in &args.speed {
            let (mut target, speed_khz) = attach(ctx, probes, &args, speed)?;
            let region = region(target.as_ref(), &args)?;
            let spinner = Spinner::new(ctx, patterns[0].name());
            let mut out = Output::stdout(ctx).with_spinner(&spinner);
            if out.format() == Format::Text {
                out.record(&PassHeader {
                    pass,
                    passes: args.passes,
                    khz: speed_khz,
                    region,
                    seed,
                })?;
            }
            let mut next = patterns.iter().skip(1);
            let mut failed_write = None;
            let results = target.run(region, &patterns, seed, !args.no_restore, &mut |r| {
                // `--format json` prints every run once at the end, in the summary
                if out.format() != Format::Json
                    && let Err(e) = out.record(&Run {
                        pass,
                        khz: speed_khz,
                        seed,
                        r,
                    })
                {
                    failed_write.get_or_insert(e);
                }
                if let Some(p) = next.next() {
                    spinner.set_message(p.name());
                }
            })?;
            if let Some(e) = failed_write {
                return Err(e);
            }
            all.extend(results.into_iter().map(|r| (pass, speed_khz, r)));
        }
    }

    let failed = all.iter().filter(|(_, _, r)| !r.passed()).count();
    Output::stdout(ctx).emit(&Summary { seed, all: &all })?;
    Ok(if failed == 0 {
        ExitCode::Success
    } else {
        ExitCode::Failure
    })
}

/// `▶ pass 1/2  4000 kHz  0x20000000..0x20024000 (144 KiB)  seed 42`, text only.
struct PassHeader {
    pass: u32,
    passes: u32,
    khz: u32,
    region: Region,
    seed: u64,
}

impl Render for PassHeader {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let r = &self.region;
        writeln!(
            out,
            "{} pass {}/{}  {} kHz  {}..{} ({} KiB)  seed {}",
            th.heading("▶"),
            th.value(self.pass),
            th.value(self.passes),
            th.value(self.khz),
            th.value(format!("{:#x}", r.base)),
            th.value(format!("{:#x}", r.base + 4 * r.words as u64)),
            th.value(r.words * 4 / 1024),
            th.value(self.seed),
        )
    }

    fn json(&self) -> serde_json::Value {
        serde_json::Value::Null
    }
}

/// One pattern run: a line (and its first mismatches) in text, one record in jsonl.
struct Run<'a> {
    pass: u32,
    khz: u32,
    seed: u64,
    r: &'a PatternResult,
}

impl Render for Run<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let r = self.r;
        let status = if r.passed() {
            th.ok("ok  ")
        } else {
            th.bad("FAIL")
        };
        let words = r.words_read + r.words_written;
        let rate = 4.0 * words as f64 / r.elapsed.as_secs_f64().max(1e-9) / 1024.0;
        writeln!(
            out,
            "  {status} {:<19} {:>8} words  {:>6.1} s  {:>5.1} KiB/s{}",
            th.key(r.pattern.name()),
            th.value(words),
            th.value(r.elapsed.as_secs_f64()),
            th.value(rate),
            if r.passed() {
                String::new()
            } else {
                let noun = if r.mismatches == 1 {
                    "mismatch"
                } else {
                    "mismatches"
                };
                format!("  {} {noun}", th.bad(r.mismatches))
            }
        )?;
        for m in &r.first_mismatches {
            writeln!(
                out,
                "       {}: expected {}, read {}, bits {}",
                th.key(format!("{:#010x}", m.addr)),
                th.value(format!("{:#010x}", m.expected)),
                th.bad(format!("{:#010x}", m.actual)),
                th.bad(format!("{:#010x}", m.xor()))
            )?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        json(self.pass, self.khz, self.seed, self.r)
    }
}

/// The verdict over every run: a line in text, every run in json, nothing more in jsonl (its runs were the
/// records).
struct Summary<'a> {
    seed: u64,
    all: &'a [(u32, u32, PatternResult)],
}

impl Render for Summary<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let failed = self.all.iter().filter(|(_, _, r)| !r.passed()).count();
        let bytes: u64 = self
            .all
            .iter()
            .map(|(_, _, r)| 4 * (r.words_read + r.words_written))
            .sum();
        let verdict = if failed == 0 {
            th.ok("all patterns passed".to_string())
        } else {
            th.bad(format!("{failed} pattern run(s) failed"))
        };
        writeln!(
            out,
            "{verdict}: {} runs, {} KiB over the link, seed {}",
            th.value(self.all.len()),
            th.value(bytes / 1024),
            th.value(self.seed)
        )
    }

    fn json(&self) -> serde_json::Value {
        let runs: Vec<_> = self
            .all
            .iter()
            .map(|(pass, khz, r)| json(*pass, *khz, self.seed, r))
            .collect();
        let passed = self.all.iter().all(|(_, _, r)| r.passed());
        serde_json::json!({ "seed": self.seed, "passed": passed, "runs": runs })
    }

    fn jsonl(&self) -> Vec<serde_json::Value> {
        Vec::new()
    }
}

fn region(target: &dyn MemtestTarget, args: &MemtestArgs) -> anyhow::Result<Region> {
    let ram = target.largest_ram();
    let base = match (args.base, ram) {
        (Some(b), _) => b,
        (None, Some(r)) => r.base,
        (None, None) => {
            anyhow::bail!("the chip has no RAM region in its memory map: give --base and --size")
        }
    };
    anyhow::ensure!(base.is_multiple_of(4), "--base must be word-aligned");
    let size = match (args.size, ram) {
        (Some(s), _) => s,
        (None, Some(r)) if (r.base..r.base + 4 * r.words as u64).contains(&base) => {
            r.base + 4 * r.words as u64 - base
        }
        _ => anyhow::bail!("--base is outside the chip's largest RAM region: give --size"),
    };
    anyhow::ensure!(
        size >= 8 && size.is_multiple_of(4),
        "--size must be a multiple of 4, at least 8"
    );
    Ok(Region {
        base,
        words: (size / 4) as usize,
    })
}

fn json(pass: u32, khz: u32, seed: u64, r: &PatternResult) -> serde_json::Value {
    serde_json::json!({
        "pass": pass,
        "speed_khz": khz,
        "pattern": r.pattern.name(),
        "seed": seed,
        "passed": r.passed(),
        "words_read": r.words_read,
        "words_written": r.words_written,
        "seconds": r.elapsed.as_secs_f64(),
        "mismatches": r.mismatches,
        "first_mismatches": r.first_mismatches.iter().map(|m| serde_json::json!({
            "addr": m.addr, "expected": m.expected, "read": m.actual,
        })).collect::<Vec<_>>(),
    })
}

/// `0x...`, decimal, or decimal with a K or M (binary) suffix.
fn parse_size(s: &str) -> Result<u64, String> {
    let s = s.trim();
    let (num, mul) = match s.chars().last() {
        Some('k' | 'K') => (&s[..s.len() - 1], 1024),
        Some('m' | 'M') => (&s[..s.len() - 1], 1024 * 1024),
        _ => (s, 1),
    };
    let v = match num.strip_prefix("0x").or_else(|| num.strip_prefix("0X")) {
        Some(hex) => u64::from_str_radix(&hex.replace('_', ""), 16),
        None => num.replace('_', "").parse(),
    }
    .map_err(|e| format!("{s}: {e}"))?;
    v.checked_mul(mul).ok_or_else(|| format!("{s}: too large"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::render;
    use portwright_core::mock::{MockDevice, MockDeviceExt as _};
    use portwright_core::swd_memtest::Mismatch;
    use std::time::Duration;

    fn result(pattern: Pattern, mismatches: Vec<Mismatch>) -> PatternResult {
        PatternResult {
            pattern,
            words_written: 36_864,
            words_read: 36_864,
            mismatches: mismatches.len() as u64,
            first_mismatches: mismatches,
            elapsed: Duration::from_millis(1_500),
        }
    }

    #[test]
    fn memtest_runs_and_summary_in_every_format() {
        let bad = Mismatch {
            addr: 0x2000_0010,
            expected: 0x5555_5555,
            actual: 0x5555_5554,
        };
        let all = vec![
            (1, 4000, result(Pattern::Solid, Vec::new())),
            (1, 4000, result(Pattern::Checkerboard, vec![bad])),
        ];
        let header = PassHeader {
            pass: 1,
            passes: 2,
            khz: 4000,
            region: Region {
                base: 0x2000_0000,
                words: 36_864,
            },
            seed: 42,
        };
        let run = |i: usize| Run {
            pass: all[i].0,
            khz: all[i].1,
            seed: 42,
            r: &all[i].2,
        };
        let summary = Summary {
            seed: 42,
            all: &all,
        };
        let text = [
            render(Format::Text, &header),
            render(Format::Text, &run(0)),
            render(Format::Text, &run(1)),
            render(Format::Text, &summary),
        ]
        .concat();
        insta::assert_snapshot!(text);
        insta::assert_snapshot!(render(Format::Jsonl, &run(1)));
        insta::assert_snapshot!(render(Format::Json, &summary));
        assert_eq!(render(Format::Jsonl, &summary), "");
    }

    #[test]
    fn sizes() {
        assert_eq!(parse_size("0x2000_0000"), Ok(0x2000_0000));
        assert_eq!(parse_size("144K"), Ok(144 * 1024));
        assert_eq!(parse_size("1M"), Ok(1 << 20));
        assert_eq!(parse_size("4096"), Ok(4096));
        assert!(parse_size("0xZZ").is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn orientation_round_trip_and_release() {
        let mock = MockDevice::start("cli/swd_orientation");
        let dongle = mock.open().await.unwrap();
        assert_eq!(
            orientation_on(&dongle, None).await.unwrap(),
            api::Orientation::Auto
        );
        assert_eq!(
            orientation_on(&dongle, Some(Orientation::Swapped))
                .await
                .unwrap(),
            api::Orientation::Swapped
        );
        // release puts SBU to Hi-Z, also while another function holds it
        mock.with(|s| s.sbu_function = api::SbuFunction::Swd).await;
        let released = release_on(&dongle).await.unwrap();
        assert_eq!((released.lines, released.function), ("sbu", "off"));
        assert!(released.done);
        dongle.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_port_is_set_and_shown_with_its_session() {
        let mock = MockDevice::start("cli/swd_port");
        let dongle = mock.open().await.unwrap();
        let plug = port_on(&dongle, None).await.unwrap();
        insta::assert_snapshot!(render(Format::Text, &plug));
        dongle.vio().set_volts(3.3).await.unwrap();
        port_on(&dongle, Some(Port::Header)).await.unwrap();
        mock.with(|s| s.swd_connect(1_000_000).map_err(|e| e.to_string()))
            .await
            .unwrap();
        let header = port_on(&dongle, None).await.unwrap();
        insta::assert_snapshot!(render(Format::Text, &header));
        insta::assert_snapshot!(render(Format::Json, &header));

        let refused = port_on(&dongle, Some(Port::Plug)).await;
        assert!(refused.is_err_and(|e| e.to_string().contains("SWD")));
        let released = release_on(&dongle).await.unwrap();
        assert_eq!((released.lines, released.function), ("header", "uart"));
        assert!(released.done);
        port_on(&dongle, Some(Port::Plug)).await.unwrap();
        dongle.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn orientation_shows_the_session_in_use() {
        let mock = MockDevice::start("cli/swd_orientation_session");
        let dongle = mock.open().await.unwrap();
        let idle = OrientationReport {
            setting: orientation_on(&dongle, None).await.unwrap(),
            session: Some(dongle.swd().session().await.unwrap()),
        };
        insta::assert_snapshot!(render(Format::Text, &idle));
        insta::assert_snapshot!(render(Format::Json, &idle));
        mock.with(|s| {
            s.swd_session = api::SwdSession::Connected {
                clock: api::Hertz::base(1_000_000u32),
                orientation: api::Orientation::Swapped,
            }
        })
        .await;
        let connected = OrientationReport {
            setting: orientation_on(&dongle, None).await.unwrap(),
            session: Some(dongle.swd().session().await.unwrap()),
        };
        insta::assert_snapshot!(render(Format::Text, &connected));
        insta::assert_snapshot!(render(Format::Json, &connected));
        let old_firmware = OrientationReport {
            setting: api::Orientation::Auto,
            session: None,
        };
        insta::assert_snapshot!(render(Format::Text, &old_firmware));
        dongle.close().await.unwrap();
    }

    #[test]
    fn orientation_names() {
        assert_eq!(fmt_orientation(Orientation::Swapped.into()), "swapped");
        assert_eq!(fmt_orientation(Orientation::Auto.into()), "auto");
    }
}
