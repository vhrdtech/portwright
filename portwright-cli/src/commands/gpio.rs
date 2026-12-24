//! `portwright gpio` - read and drive general-purpose I/O pins (CLI-5): the plug's SBU1 and SBU2 contacts (`gpio[0]`,
//! API-15) and the header's H0..H3 (`gpio[1]`).
//!
//! The plug pins are the plug's own contacts: the cable orientation does not move them. They drive 3.3 V, so a DUT
//! that is off can be fed through them; an SWD session and the pins refuse each other. H1 / H2 are the header UART's
//! until a pin becomes an input or output; `gpio mode h1 off` and `gpio mode h2 off` give them back.

use std::io::{self, Write};
use std::time::Duration;

use crate::cli::Format;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;
use clap::{Args, Subcommand, ValueEnum};
use portwright_core::api::HeaderFunction;
use portwright_core::levels::Side;
use portwright_core::names;
use portwright_core::pin_watch::{Edges, PinAt, PinChange};
use portwright_core::ww_gpio::{Level as WwLevel, Mode as WwMode, Pull as WwPull};
use portwright_core::{DeviceErrorKind, Dongle, Result};

/// Parse a human-readable duration (e.g. `250ms`, `1s`, `1m30s`) and reject zero.
///
/// A unit is mandatory: `humantime` rejects a bare number such as `100`.
fn parse_interval(duration: &str) -> std::result::Result<Duration, String> {
    let interval = humantime::parse_duration(duration).map_err(|err| err.to_string())?;
    if interval.is_zero() {
        return Err("interval must be greater than zero".to_owned());
    }
    Ok(interval)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Pin {
    /// Plug SBU1 (A8)
    Sbu1,
    /// Plug SBU2 (B8)
    Sbu2,
    /// Header H0, also the analog input `adc read h0`
    H0,
    /// Header H1, the header UART's TX and I2C's SCL
    H1,
    /// Header H2, the header UART's RX and I2C's SDA
    H2,
    /// Header H3
    H3,
}

impl Pin {
    /// The bank and the pin's index in it.
    fn at(self) -> (Side, u32) {
        match self {
            Pin::Sbu1 => (Side::Plug, 0),
            Pin::Sbu2 => (Side::Plug, 1),
            Pin::H0 => (Side::Header, 0),
            Pin::H1 => (Side::Header, 1),
            Pin::H2 => (Side::Header, 2),
            Pin::H3 => (Side::Header, 3),
        }
    }

    fn name(self) -> &'static str {
        names::gpio_pin(self.at())
    }
}

/// Both banks, in order: what `gpio status` shows.
const PINS: [Pin; 6] = [Pin::Sbu1, Pin::Sbu2, Pin::H0, Pin::H1, Pin::H2, Pin::H3];

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Mode {
    /// Input, read with `gpio read`
    #[value(alias = "in")]
    Input,
    /// Push-pull output: drives high and low
    #[value(alias = "out")]
    Output,
    /// Open-drain output: drives low, lets go for high
    #[value(alias = "od")]
    OpenDrain,
    /// Let go of the pin: analog, high impedance, free for an SWD session or the header UART again
    #[value(alias = "analog")]
    Off,
}

impl Mode {
    fn ww(self) -> WwMode {
        match self {
            Mode::Input => WwMode::Input,
            Mode::Output => WwMode::PushPullOutput,
            Mode::OpenDrain => WwMode::OpenDrainOutput,
            Mode::Off => WwMode::Analog,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Pull {
    None,
    Up,
    Down,
}

impl Pull {
    fn ww(self) -> WwPull {
        match self {
            Pull::None => WwPull::None,
            Pull::Up => WwPull::Up,
            Pull::Down => WwPull::Down,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Level {
    #[value(aliases = ["1", "hi", "on"], help = "Logic high [aliases: 1, hi, on]")]
    High,
    #[value(aliases = ["0", "lo", "off"], help = "Logic low [aliases: 0, lo, off]")]
    Low,
}

impl Level {
    fn ww(self) -> WwLevel {
        match self {
            Level::High => WwLevel::High,
            Level::Low => WwLevel::Low,
        }
    }
}

/// One or more pins, shared by the commands that operate on a pin set.
#[derive(Debug, Clone, Args)]
pub struct Pins {
    /// Pin(s): sbu1, sbu2 on the plug; h0..h3 on the header
    #[arg(required = true, value_enum, value_name = "PIN")]
    pub pins: Vec<Pin>,
}

#[derive(Debug, Subcommand)]
pub enum Gpio {
    /// Every pin: mode, pull, the level it drives and the level it reads
    #[command(after_help = "Example: pw gpio status")]
    Status,

    /// Read the input level of one or more pins
    #[command(alias = "get", after_help = "Example: pw gpio read sbu1 sbu2")]
    Read {
        #[command(flatten)]
        pins: Pins,
    },

    /// Drive a pin high or low
    ///
    /// A pin that is not an output yet becomes a push-pull output at that level; an open-drain output stays open
    /// drain. The pins drive 3.3 V: power the DUT first, or it is fed through them. H1 / H2 stop the header UART
    /// until both are off again.
    #[command(
        alias = "set",
        after_help = "Examples:\n  pw gpio write sbu1 low\n  pw gpio write h3 high"
    )]
    Write {
        #[arg(value_enum, value_name = "PIN")]
        pin: Pin,
        #[arg(value_enum, value_name = "LEVEL")]
        level: Level,
    },

    /// Flip an output's level
    Toggle {
        #[arg(value_enum, value_name = "PIN")]
        pin: Pin,
    },

    /// Set a pin's mode: input, output, open-drain, or off to let go of it
    #[command(
        alias = "configure",
        after_help = "Examples:\n  pw gpio mode sbu1 input --pull up\n  pw gpio mode h1 off"
    )]
    Mode {
        #[arg(value_enum, value_name = "PIN")]
        pin: Pin,
        #[arg(value_enum, value_name = "MODE")]
        mode: Mode,
        /// Internal pull resistor: up or down on an input, up on an open-drain output
        #[arg(long, value_enum)]
        pull: Option<Pull>,
    },

    /// Print each edge on the pins with the dongle's time, until Ctrl-C, `--count` or `--duration`
    ///
    /// The dongle catches the edges itself and stamps them in µs since it started, so a short pulse is not missed. A
    /// pin needs a mode first (`pw gpio mode h0 input`); an output reports its own edges. Edges that come faster than
    /// the dongle takes them are lost, and a warning says how many at least. The watch ends with an error when a pin
    /// is set to off or another function takes it.
    ///
    /// With `--interval` it reads the levels at that interval instead and prints them whenever one changed. That works
    /// for a pin of another function too, such as the UART's, and on firmware without edge events.
    #[command(
        after_help = "Examples:\n  pw gpio watch h0\n  pw gpio watch h0 h3 --edge falling --count 10\n  \
                      pw gpio watch sbu1 --duration 5s --format jsonl\n  pw gpio watch h1 h2 --interval 50ms"
    )]
    Watch(Watch),
}

#[derive(Debug, Clone, Args)]
pub struct Watch {
    #[command(flatten)]
    pins: Pins,

    /// The edges to print
    #[arg(long, value_enum, default_value = "both", conflicts_with = "interval")]
    edge: Edge,

    /// Stop after this many lines
    #[arg(short = 'n', long, value_parser = clap::value_parser!(u64).range(1..))]
    count: Option<u64>,

    /// Stop after this long, e.g. `500ms`, `10s` or `1m30s`
    #[arg(
        long,
        visible_alias = "for",
        value_name = "DURATION",
        value_parser = super::uart::parse_duration,
    )]
    duration: Option<Duration>,

    /// Read the levels at this interval instead of catching edges, e.g. `100ms`
    #[arg(
        short,
        long,
        value_name = "DURATION",
        env = "PORTWRIGHT_GPIO_INTERVAL",
        value_parser = parse_interval,
    )]
    interval: Option<Duration>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Edge {
    /// Low to high
    Rising,
    /// High to low
    Falling,
    Both,
}

impl Edge {
    fn edges(self) -> Edges {
        match self {
            Edge::Rising => Edges::Rising,
            Edge::Falling => Edges::Falling,
            Edge::Both => Edges::Both,
        }
    }
}

fn level_name(level: WwLevel) -> &'static str {
    if level.is_high() { "high" } else { "low" }
}

/// One pin as `gpio status` and `gpio mode` show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PinReport {
    pin: Pin,
    mode: WwMode,
    pull: WwPull,
    output: WwLevel,
    input: WwLevel,
    /// The function other than GPIO that has the pin: `uart`, `i2c` or `swd` for H1 / H2.
    used_by: Option<&'static str>,
}

async fn report(dongle: &Dongle, pin: Pin) -> Result<PinReport> {
    let (side, index) = pin.at();
    let gpio = dongle.gpio(side);
    let mode = gpio.mode(index).await?;
    let used_by = match (pin, mode) {
        (Pin::H1 | Pin::H2, mode) if mode != WwMode::Analog => {
            match dongle.header().io_function().await? {
                HeaderFunction::Gpio => None,
                function => Some(names::header_function(function)),
            }
        }
        _ => None,
    };
    Ok(PinReport {
        pin,
        mode,
        pull: gpio.pull(index).await?,
        output: gpio.output_level(index).await?,
        input: gpio.input_level(index).await?,
        used_by,
    })
}

struct Reports(Vec<PinReport>);

impl Render for Reports {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        for r in &self.0 {
            let driving = matches!(r.mode, WwMode::PushPullOutput | WwMode::OpenDrainOutput);
            let drives = match r.used_by {
                Some(function) => format!("used by {function}"),
                None if driving => format!("drives {}", level_name(r.output)),
                None => String::new(),
            };
            writeln!(
                out,
                "{:<5} {:<10} {:<10} {:<12} {}",
                th.key(r.pin.name()),
                th.value(names::gpio_mode(r.mode)),
                th.dim(format!("pull {}", names::gpio_pull(r.pull))),
                th.value(drives),
                th.value(format!("reads {}", level_name(r.input))),
            )?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::Value::Array(self.0.iter().map(pin_json).collect())
    }

    fn jsonl(&self) -> Vec<serde_json::Value> {
        self.0.iter().map(pin_json).collect()
    }
}

fn pin_json(r: &PinReport) -> serde_json::Value {
    let mut pin = serde_json::json!({
        "pin": r.pin.name(),
        "mode": names::gpio_mode(r.mode),
        "pull": names::gpio_pull(r.pull),
        "output": level_name(r.output),
        "input": level_name(r.input),
    });
    if let Some(function) = r.used_by {
        pin["used_by"] = function.into();
    }
    pin
}

/// Input levels of `gpio read` and `gpio watch --interval`.
struct Levels {
    levels: Vec<(Pin, WwLevel)>,
    elapsed: Option<Duration>,
}

impl Render for Levels {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        if let Some(t) = self.elapsed {
            write!(out, "{} ", th.dim(format!("{:>8.3}s", t.as_secs_f64())))?;
        }
        let line: Vec<String> = self
            .levels
            .iter()
            .map(|(pin, level)| format!("{} {}", th.key(pin.name()), th.value(level_name(*level))))
            .collect();
        writeln!(out, "{}", line.join("  "))
    }

    fn json(&self) -> serde_json::Value {
        let mut map = serde_json::Map::new();
        if let Some(t) = self.elapsed {
            map.insert("t_s".to_owned(), serde_json::json!(t.as_secs_f64()));
        }
        for (pin, level) in &self.levels {
            map.insert(pin.name().to_owned(), serde_json::json!(level_name(*level)));
        }
        serde_json::Value::Object(map)
    }
}

async fn read_levels(dongle: &Dongle, pins: &[Pin]) -> Result<Vec<(Pin, WwLevel)>> {
    let mut levels = Vec::with_capacity(pins.len());
    for &pin in pins {
        let (side, index) = pin.at();
        levels.push((pin, dongle.gpio(side).input_level(index).await?));
    }
    Ok(levels)
}

/// `gpio write`: the level on an output, or a push-pull output at that level.
async fn write_pin(dongle: &Dongle, pin: Pin, level: Level) -> Result<PinReport> {
    let (side, index) = pin.at();
    dongle.gpio(side).drive(index, level.ww()).await?;
    report(dongle, pin).await
}

/// `gpio mode`: the mode, then the pull if one was given.
async fn set_mode(dongle: &Dongle, pin: Pin, mode: Mode, pull: Option<Pull>) -> Result<PinReport> {
    let (side, index) = pin.at();
    let gpio = dongle.gpio(side);
    gpio.set_mode(index, mode.ww(), None).await?;
    if let Some(pull) = pull {
        gpio.set_pull(index, pull.ww()).await?;
    }
    report(dongle, pin).await
}

/// `gpio toggle`: flips an output; `Err(mode)` leaves a pin that isn't one alone, its output register included.
async fn toggle(dongle: &Dongle, pin: Pin) -> Result<std::result::Result<PinReport, WwMode>> {
    let (side, index) = pin.at();
    match dongle.gpio(side).flip(index).await? {
        Ok(()) => report(dongle, pin).await.map(Ok),
        Err(mode) => Ok(Err(mode)),
    }
}

async fn status(dongle: &Dongle) -> Result<Vec<PinReport>> {
    let mut reports = Vec::with_capacity(PINS.len());
    for pin in PINS {
        reports.push(report(dongle, pin).await?);
    }
    Ok(reports)
}

/// One line of `gpio watch`.
struct EdgeLine {
    pin: PinAt,
    is_rising: bool,
    /// Device time since the dongle started.
    t_s: Option<f64>,
}

impl EdgeLine {
    fn edge_name(&self) -> &'static str {
        if self.is_rising { "rising" } else { "falling" }
    }

    /// The time, rounded to the µs the dongle counts in.
    fn t_us(&self) -> Option<f64> {
        self.t_s.map(|t| (t * 1e6).round() / 1e6)
    }
}

impl Render for EdgeLine {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let time = match self.t_us() {
            Some(t) => format!("{t:>13.6}s"),
            None => format!("{:>14}", "?"),
        };
        writeln!(
            out,
            "{}  {:<4}  {}",
            th.dim(time),
            th.key(names::gpio_pin(self.pin)),
            th.value(self.edge_name())
        )
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "t_s": self.t_us(),
            "pin": names::gpio_pin(self.pin),
            "edge": self.edge_name(),
        })
    }
}

/// What to do about a pin that gives no edges.
fn explain(e: portwright_core::Error) -> anyhow::Error {
    let hint = if e.is_unimplemented() {
        "no edge events in this firmware: update it, or read the levels with `--interval 100ms`"
    } else {
        match e.device_kind() {
            Some(DeviceErrorKind::WrongState) => {
                "a pin gives edges once it has a mode, e.g. `pw gpio mode h0 input`"
            }
            Some(DeviceErrorKind::InUse) => {
                "another function has the pin: `--interval 100ms` reads its level meanwhile"
            }
            _ => return e.into(),
        }
    };
    anyhow::Error::from(e).context(hint)
}

/// Prints edges until `count` of them.
async fn watch_edges(
    ctx: &Context,
    dongle: &Dongle,
    args: &Watch,
    out: &mut Output<Box<dyn Write + Send>>,
) -> anyhow::Result<()> {
    let pins: Vec<PinAt> = args.pins.pins.iter().map(|pin| pin.at()).collect();
    let watch = dongle.watch_pins(&pins, args.edge.edges()).await;
    let mut watch = watch.map_err(explain)?;
    let mut left = args.count.unwrap_or(u64::MAX);
    while left > 0 {
        let Ok(event) = watch.recv_event().await else {
            anyhow::bail!("the link to the dongle went down");
        };
        let pin = names::gpio_pin(event.pin);
        match event.change {
            PinChange::Edge { is_rising, t_s } => {
                out.record(&EdgeLine {
                    pin: event.pin,
                    is_rising,
                    t_s,
                })?;
                left -= 1;
            }
            PinChange::Lost(count) => {
                ctx.warn_loss(format!("at least {count} edge(s) on {pin} lost"));
            }
            PinChange::Ended => anyhow::bail!(
                "{pin} gives no more edges: it was set to off, or another function took it"
            ),
        }
    }
    Ok(())
}

/// Prints the levels whenever one changed, until `count` lines.
async fn watch_levels(
    dongle: &Dongle,
    args: &Watch,
    interval: Duration,
    out: &mut Output<Box<dyn Write + Send>>,
) -> anyhow::Result<()> {
    let started = std::time::Instant::now();
    let mut last = None;
    let mut ticks = tokio::time::interval(interval);
    let mut left = args.count.unwrap_or(u64::MAX);
    while left > 0 {
        ticks.tick().await;
        let levels = read_levels(dongle, &args.pins.pins).await?;
        if last.as_ref() != Some(&levels) {
            out.record(&Levels {
                levels: levels.clone(),
                elapsed: Some(started.elapsed()),
            })?;
            last = Some(levels);
            left -= 1;
        }
    }
    Ok(())
}

fn watch(ctx: &Context, args: &Watch) -> anyhow::Result<ExitCode> {
    if matches!(ctx.format, Format::Json) {
        anyhow::bail!("`gpio watch` streams data: use `--format text` or `--format jsonl`");
    }
    let mut out = Output::stdout(ctx);
    let selector = super::selector(ctx)?;
    super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let lines = async {
            match args.interval {
                Some(interval) => watch_levels(&dongle, args, interval, &mut out).await,
                None => watch_edges(ctx, &dongle, args, &mut out).await,
            }
        };
        tokio::select! {
            done = lines => done?,
            () = super::uart::stop_on(args.duration) => {}
        }
        dongle.close().await?;
        Ok(ExitCode::Success)
    })
}

pub fn run(ctx: &Context, cmd: Gpio) -> anyhow::Result<ExitCode> {
    let reports = match cmd {
        Gpio::Status => super::with_dongle(ctx, async |dongle| status(dongle).await)?,
        Gpio::Read { pins } => {
            let levels =
                super::with_dongle(ctx, async |dongle| read_levels(dongle, &pins.pins).await)?;
            Output::stdout(ctx).emit(&Levels {
                levels,
                elapsed: None,
            })?;
            return Ok(ExitCode::Success);
        }
        Gpio::Write { pin, level } => {
            vec![super::with_dongle(ctx, async |dongle| {
                write_pin(dongle, pin, level).await
            })?]
        }
        Gpio::Toggle { pin } => {
            match super::with_dongle(ctx, async |dongle| toggle(dongle, pin).await)? {
                Ok(report) => vec![report],
                Err(mode) => anyhow::bail!(
                    "{} is {}, not an output: `pw gpio write {} high|low` makes it one",
                    pin.name(),
                    names::gpio_mode(mode),
                    pin.name()
                ),
            }
        }
        Gpio::Mode { pin, mode, pull } => {
            vec![super::with_dongle(ctx, async |dongle| {
                set_mode(dongle, pin, mode, pull).await
            })?]
        }
        Gpio::Watch(args) => return watch(ctx, &args),
    };
    Output::stdout(ctx).emit(&Reports(reports))?;
    Ok(ExitCode::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::render;
    use portwright_core::api;
    use portwright_core::mock::{MockDevice, MockDeviceExt as _};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn plug_pins_drive_read_and_let_go() {
        let mock = MockDevice::start("cli/gpio_plug");
        let dongle = mock.open().await.unwrap();
        dongle.vio().set_volts(3.3).await.unwrap();
        insta::assert_snapshot!(render(
            Format::Text,
            &Reports(status(&dongle).await.unwrap())
        ));

        let low = write_pin(&dongle, Pin::Sbu1, Level::Low).await.unwrap();
        assert_eq!(
            (low.mode, low.output),
            (WwMode::PushPullOutput, WwLevel::Low)
        );
        let high = write_pin(&dongle, Pin::Sbu1, Level::High).await.unwrap();
        assert_eq!(
            (high.mode, high.input),
            (WwMode::PushPullOutput, WwLevel::High)
        );
        let flipped = toggle(&dongle, Pin::Sbu1).await.unwrap().unwrap();
        assert_eq!(flipped.output, WwLevel::Low);
        // a pin that is not an output is left alone
        assert_eq!(toggle(&dongle, Pin::H3).await.unwrap(), Err(WwMode::Analog));
        let input = set_mode(&dongle, Pin::Sbu2, Mode::Input, None)
            .await
            .unwrap();
        assert_eq!(
            (input.mode, input.pull, input.input),
            (WwMode::Input, WwPull::None, WwLevel::Low)
        );
        // beside a push-pull output the other line takes no pull
        let err = set_mode(&dongle, Pin::Sbu2, Mode::Input, Some(Pull::Up))
            .await
            .unwrap_err();
        assert!(err.to_string().contains("SBU level shifters"), "{err}");
        let od = set_mode(&dongle, Pin::H0, Mode::OpenDrain, Some(Pull::Up))
            .await
            .unwrap();
        assert_eq!((od.mode, od.pull), (WwMode::OpenDrainOutput, WwPull::Up));
        // writing an open-drain output keeps it open drain
        let od_low = write_pin(&dongle, Pin::H0, Level::Low).await.unwrap();
        assert_eq!(od_low.mode, WwMode::OpenDrainOutput);

        let all = Reports(status(&dongle).await.unwrap());
        insta::assert_snapshot!(render(Format::Text, &all));
        insta::assert_snapshot!(render(Format::Json, &all));
        let levels = Levels {
            levels: read_levels(&dongle, &[Pin::Sbu1, Pin::Sbu2]).await.unwrap(),
            elapsed: None,
        };
        insta::assert_snapshot!(render(Format::Text, &levels));

        for pin in [Pin::Sbu1, Pin::Sbu2, Pin::H0] {
            let off = set_mode(&dongle, pin, Mode::Off, None).await.unwrap();
            assert_eq!(off.mode, WwMode::Analog);
        }
        dongle.close().await.unwrap();
    }

    #[test]
    fn edges_as_text_and_json() {
        let edge = EdgeLine {
            pin: Pin::H0.at(),
            is_rising: true,
            t_s: Some(12.345_678),
        };
        assert_eq!(
            render(Format::Text, &edge).trim_end(),
            "    12.345678s  h0    rising"
        );
        let json = serde_json::json!({ "t_s": 12.345_678, "pin": "h0", "edge": "rising" });
        assert_eq!(edge.json(), json);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn sbu_pins_and_an_swd_session_refuse_each_other() {
        let mock = MockDevice::start("cli/gpio_swd");
        let dongle = mock.open().await.unwrap();
        dongle.vio().set_volts(3.3).await.unwrap();
        mock.with(|s| {
            s.swd_session = api::SwdSession::Connected {
                clock: api::Hertz::base(1_000_000u32),
                orientation: api::Orientation::Normal,
            }
        })
        .await;
        let err = write_pin(&dongle, Pin::Sbu1, Level::Low).await.unwrap_err();
        assert!(
            err.to_string().contains("In use by an SWD session"),
            "{err}"
        );
        // the header pins are not SBU
        write_pin(&dongle, Pin::H3, Level::High).await.unwrap();
        dongle.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn h1_h2_come_from_the_uart_and_go_back() {
        let mock = MockDevice::start("cli/gpio_header");
        let dongle = mock.open().await.unwrap();
        let h1 = report(&dongle, Pin::H1).await.unwrap();
        assert_eq!(h1.used_by, Some("uart"));
        let high = write_pin(&dongle, Pin::H1, Level::High).await.unwrap();
        assert_eq!(
            (high.mode, high.input, high.used_by),
            (WwMode::PushPullOutput, WwLevel::High, None)
        );
        // the UART stopped: H2 is free, `i2c[1]` can't have the pins
        assert_eq!(
            dongle.header().io_function().await.unwrap(),
            HeaderFunction::Gpio
        );
        assert_eq!(report(&dongle, Pin::H2).await.unwrap().mode, WwMode::Analog);
        insta::assert_snapshot!(render(
            Format::Text,
            &Reports(status(&dongle).await.unwrap())
        ));
        set_mode(&dongle, Pin::H2, Mode::Input, Some(Pull::Down))
            .await
            .unwrap();
        set_mode(&dongle, Pin::H1, Mode::Off, None).await.unwrap();
        assert_eq!(
            dongle.header().io_function().await.unwrap(),
            HeaderFunction::Gpio
        );
        // both off: the UART has them again
        set_mode(&dongle, Pin::H2, Mode::Off, None).await.unwrap();
        assert_eq!(
            dongle.header().io_function().await.unwrap(),
            HeaderFunction::Uart
        );
        assert_eq!(
            report(&dongle, Pin::H2).await.unwrap().used_by,
            Some("uart")
        );
        // letting go of a pin the UART has is refused
        let err = set_mode(&dongle, Pin::H1, Mode::Off, None)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("header UART"), "{err}");
        dongle.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn release_io_ends_the_banks_hold() {
        let mock = MockDevice::start("cli/gpio_release_io");
        let dongle = mock.open().await.unwrap();
        write_pin(&dongle, Pin::H2, Level::Low).await.unwrap();
        dongle.header().release_io().await.unwrap();
        assert_eq!(
            dongle.header().io_function().await.unwrap(),
            HeaderFunction::Uart
        );
        assert_eq!(
            report(&dongle, Pin::H2).await.unwrap().used_by,
            Some("uart")
        );
        dongle.close().await.unwrap();
    }
}
