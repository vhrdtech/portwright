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
use portwright_core::ww_gpio::{Level as WwLevel, Mode as WwMode, Pull as WwPull};
use portwright_core::{Dongle, Result};

/// Default delay between two samples of `gpio watch`.
const DEFAULT_WATCH_INTERVAL: &str = "100ms";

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
        match self {
            Pin::Sbu1 => "sbu1",
            Pin::Sbu2 => "sbu2",
            Pin::H0 => "h0",
            Pin::H1 => "h1",
            Pin::H2 => "h2",
            Pin::H3 => "h3",
        }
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

    /// Print the input levels of pins whenever one changes, until Ctrl-C
    ///
    /// Samples the pins at the interval. Combine with `--format jsonl` to append the stream to a log file.
    #[command(after_help = "Example: pw gpio watch sbu1 h0 -i 50ms")]
    Watch {
        #[command(flatten)]
        pins: Pins,

        /// Delay between two samples, e.g. `250ms`, `1s` or `1m30s`
        #[arg(
            short,
            long,
            value_name = "DURATION",
            env = "PORTWRIGHT_GPIO_INTERVAL",
            default_value = DEFAULT_WATCH_INTERVAL,
            value_parser = parse_interval,
        )]
        interval: Duration,
    },
}

fn level_name(level: WwLevel) -> &'static str {
    if level.is_high() { "high" } else { "low" }
}

fn mode_name(mode: WwMode) -> &'static str {
    match mode {
        WwMode::PushPullOutput => "output",
        WwMode::OpenDrainOutput => "open-drain",
        WwMode::Input => "input",
        WwMode::HighZ | WwMode::Analog => "off",
        WwMode::Custom(_) => "alternate",
    }
}

fn pull_name(pull: WwPull) -> &'static str {
    match pull {
        WwPull::None => "none",
        WwPull::Up => "up",
        WwPull::Down => "down",
        WwPull::Custom(_) => "custom",
    }
}

/// One pin as `gpio status` and `gpio mode` show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PinReport {
    pin: Pin,
    mode: WwMode,
    pull: WwPull,
    output: WwLevel,
    input: WwLevel,
    /// The function that has the pin while it is on an alternate function: `uart` or `i2c` for H1 / H2.
    used_by: Option<&'static str>,
}

async fn report(dongle: &Dongle, pin: Pin) -> Result<PinReport> {
    let (side, index) = pin.at();
    let gpio = dongle.gpio(side);
    let mode = gpio.mode(index).await?;
    let used_by = match (pin, mode) {
        (Pin::H1 | Pin::H2, WwMode::Custom(_)) => match dongle.header().io_function().await? {
            HeaderFunction::Uart => Some("uart"),
            HeaderFunction::I2c => Some("i2c"),
            _ => None,
        },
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
                th.value(mode_name(r.mode)),
                th.dim(format!("pull {}", pull_name(r.pull))),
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
        "mode": mode_name(r.mode),
        "pull": pull_name(r.pull),
        "output": level_name(r.output),
        "input": level_name(r.input),
    });
    if let Some(function) = r.used_by {
        pin["used_by"] = function.into();
    }
    pin
}

/// Input levels of `gpio read` and `gpio watch`.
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
    let gpio = dongle.gpio(side);
    match gpio.mode(index).await? {
        WwMode::PushPullOutput | WwMode::OpenDrainOutput => {
            gpio.set_output_level(index, level.ww()).await?;
        }
        _ => {
            gpio.set_mode(index, WwMode::PushPullOutput, Some(level.ww()))
                .await?
        }
    }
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
    let gpio = dongle.gpio(side);
    let mode = gpio.mode(index).await?;
    if !matches!(mode, WwMode::PushPullOutput | WwMode::OpenDrainOutput) {
        return Ok(Err(mode));
    }
    gpio.toggle(index).await?;
    report(dongle, pin).await.map(Ok)
}

async fn status(dongle: &Dongle) -> Result<Vec<PinReport>> {
    let mut reports = Vec::with_capacity(PINS.len());
    for pin in PINS {
        reports.push(report(dongle, pin).await?);
    }
    Ok(reports)
}

fn watch(ctx: &Context, pins: &[Pin], interval: Duration) -> anyhow::Result<ExitCode> {
    if matches!(ctx.format, Format::Json) {
        anyhow::bail!("`gpio watch` streams data: use `--format text` or `--format jsonl`");
    }
    let mut out = Output::stdout(ctx);
    let selector = super::selector(ctx)?;
    super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let started = std::time::Instant::now();
        let mut last = None;
        let mut ticks = tokio::time::interval(interval);
        loop {
            tokio::select! {
                _ = ticks.tick() => {
                    let levels = read_levels(&dongle, pins).await?;
                    if last.as_ref() != Some(&levels) {
                        out.record(&Levels { levels: levels.clone(), elapsed: Some(started.elapsed()) })?;
                        last = Some(levels);
                    }
                }
                _ = tokio::signal::ctrl_c() => break,
            }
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
                    mode_name(mode),
                    pin.name()
                ),
            }
        }
        Gpio::Mode { pin, mode, pull } => {
            vec![super::with_dongle(ctx, async |dongle| {
                set_mode(dongle, pin, mode, pull).await
            })?]
        }
        Gpio::Watch { pins, interval } => return watch(ctx, &pins.pins, interval),
    };
    Output::stdout(ctx).emit(&Reports(reports))?;
    Ok(ExitCode::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::render;
    use portwright_core::api;
    use portwright_core::mock::MockDevice;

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
