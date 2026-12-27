//! `portwright power` - plug VBUS (U601), USB data stays with `portwright usb`, the power meter, and (CLI-11) a combined
//! view of plug + header + meter. See `docs/basic/switching_power.md` for the VBUS modes and the guard the firmware keeps.

use std::io::{self, Write};
use std::time::Duration;

use clap::{Args, Subcommand};

use crate::cli::Format;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render, Spinner};
use crate::theme::Theme;
use portwright_core::api::{
    Ampere, DataPath, GuardTrip, MeterReading, MeterTotals, Second, VbusMode, VbusPulse, VbusState,
    Volt,
};
use portwright_core::client::observe::{
    BatchedOwned, ObserveEvent, Observer, PowerMeterObserve, PowerMeterUpdate,
    on_change as on_change_mode, periodic,
};
use portwright_core::levels::Measurement;
use portwright_core::power_on::{Judged, OFF_AFTER_MAX, OFF_AFTER_MIN};

use super::power_plot::{Source, WINDOW_MAX, WINDOW_MIN};

/// Default delay between two samples of `power watch`.
const DEFAULT_WATCH_INTERVAL: &str = "200ms";
/// Default delay between two readings of `power plot`.
const DEFAULT_PLOT_INTERVAL: &str = "100ms";
/// Default time window of `power plot`.
const DEFAULT_PLOT_WINDOW: &str = "30s";
/// Default off time of `power cycle`.
const DEFAULT_CYCLE_OFF: &str = "500ms";
/// Default off time of `power pulse`.
const DEFAULT_PULSE_OFF: &str = "1ms";
/// The longest `--after` of `power cycle` and `power pulse` (`portwright_board::power::AFTER_US_MAX`).
const AFTER_MAX: Duration = Duration::from_secs(60);
/// The longest `--trip-delay` (`portwright_board::trip_delay::MAX_TRIP_DELAY_MS`).
const TRIP_DELAY_MAX: Duration = Duration::from_secs(1);
/// The off times `power pulse` takes (`portwright_board::power::PULSE_OFF_US_MIN` and `_MAX`).
const PULSE_OFF_MIN: Duration = Duration::from_micros(10);
const PULSE_OFF_MAX: Duration = Duration::from_secs(1);

/// Parse a human-readable duration (e.g. `250ms`, `1s`) and reject zero.
fn parse_interval(duration: &str) -> Result<Duration, String> {
    let interval = humantime::parse_duration(duration).map_err(|err| err.to_string())?;
    if interval.is_zero() {
        return Err("interval must be greater than zero".to_string());
    }
    Ok(interval)
}

/// A `--after` delay: 0 to 60 s.
fn parse_after(duration: &str) -> Result<Duration, String> {
    let after = humantime::parse_duration(duration).map_err(|err| err.to_string())?;
    if after > AFTER_MAX {
        return Err("--after must be from 0s to 60s".to_owned());
    }
    Ok(after)
}

/// A `power pulse` off time: 10 us to 1 s.
fn parse_pulse_off(duration: &str) -> Result<Duration, String> {
    let off = humantime::parse_duration(duration).map_err(|err| err.to_string())?;
    if !(PULSE_OFF_MIN..=PULSE_OFF_MAX).contains(&off) {
        return Err("the off time must be from 10us to 1s".to_owned());
    }
    Ok(off)
}

/// A duration as whole microseconds, the unit the timed cycles are counted in; the parsers above keep it in range.
fn micros(d: Duration) -> Second {
    portwright_core::vbus::microseconds(d.as_secs_f64())
}

/// A `power plot` window: a duration from 100 ms to 1 h.
fn parse_window(duration: &str) -> Result<Duration, String> {
    let window = parse_interval(duration)?;
    if !(WINDOW_MIN..=WINDOW_MAX).contains(&window) {
        return Err("the window must be from 100ms to 1h".to_owned());
    }
    Ok(window)
}

/// A volt or an ampere value, as a plain number with an optional unit suffix (`20`, `20V`, `2A`).
pub(crate) fn parse_quantity(s: &str, unit: char) -> Result<f64, String> {
    let trimmed = s.trim();
    let trimmed = trimmed
        .strip_suffix(unit)
        .or_else(|| trimmed.strip_suffix(unit.to_ascii_lowercase()))
        .unwrap_or(trimmed)
        .trim();
    let value: f64 = trimmed.parse().map_err(|_| format!("{s}: not a number"))?;
    if !value.is_finite() || value < 0.0 {
        return Err(format!("{s}: must be a non-negative number"));
    }
    Ok(value)
}

pub(crate) fn parse_volt(s: &str) -> Result<f64, String> {
    parse_quantity(s, 'V')
}

pub(crate) fn parse_ampere(s: &str) -> Result<f64, String> {
    parse_quantity(s, 'A')
}

/// `power on`: the guard limits of the mode to switch to.
#[derive(Debug, Clone, Args)]
pub struct VbusOnArgs {
    /// Raise the voltage limit above the 5.5 V default (e.g. for a PD charger): `20` or `20V`
    #[arg(long, value_name = "VOLT", value_parser = parse_volt)]
    pub allow_voltage: Option<f64>,

    /// Switch to Auto mode and cut above this current: `2` or `2A`
    #[arg(long, value_name = "AMPERE", value_parser = parse_ampere)]
    pub trip: Option<f64>,

    /// With `--trip`, leave the current unjudged this long after the switch-on, for the device's input capacitors: up
    /// to 1s
    ///
    /// Every switch-on counts, also the one after `pw power cycle`. Over-voltage, reverse current and the cut at 5 A
    /// act at once. The firmware checks about every 15 ms, so a shorter delay lasts until the next check.
    #[arg(long, value_name = "DURATION", value_parser = parse_trip_delay, requires = "trip")]
    pub trip_delay: Option<Duration>,

    /// Turn plug VBUS off by itself after this time, 1s to 24h: `90s`, `10m`, `8h`
    ///
    /// The dongle counts, so the power also goes off when the script or the computer is gone by then. Without it plug
    /// VBUS stays on, and a time set earlier ends.
    #[arg(long = "for", value_name = "DURATION", value_parser = parse_off_after)]
    pub off_after: Option<Duration>,
}

/// A time until the plug goes off by itself: 1 s to 24 h.
pub(crate) fn parse_off_after(duration: &str) -> Result<Duration, String> {
    let after = humantime::parse_duration(duration).map_err(|err| err.to_string())?;
    if !(OFF_AFTER_MIN..=OFF_AFTER_MAX).contains(&after) {
        return Err("the time must be from 1s to 24h".to_owned());
    }
    Ok(after)
}

/// The argument of `power off-in`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OffIn {
    After(Duration),
    Never,
}

fn parse_off_in(text: &str) -> Result<OffIn, String> {
    if text == "never" {
        return Ok(OffIn::Never);
    }
    parse_off_after(text)
        .map(OffIn::After)
        .map_err(|e| format!("{e}, or `never`"))
}

/// Says that a switch-on without `--for` ended a time set earlier, of which `ended` was left.
pub(crate) fn note_ended(ctx: &Context, ended: Option<Duration>) {
    if let Some(left) = ended {
        ctx.note(format!(
            "ended the time set earlier ({} left): the plug stays on",
            fmt_left(left)
        ));
    }
}

/// The time left in whole seconds, rounded up: 0 s would read as off.
fn left_s(left: Duration) -> u64 {
    left.as_millis().div_ceil(1_000) as u64
}

fn fmt_left(left: Duration) -> String {
    humantime::format_duration(Duration::from_secs(left_s(left))).to_string()
}

/// A `--trip-delay`: 0 to 1 s.
pub(crate) fn parse_trip_delay(duration: &str) -> Result<Duration, String> {
    let delay = humantime::parse_duration(duration).map_err(|err| err.to_string())?;
    if delay > TRIP_DELAY_MAX {
        return Err("the trip delay must be from 0s to 1s".to_owned());
    }
    Ok(delay)
}

/// The mode `args` asks for: `ForceOn` at the voltage limit, or `Auto` once `--trip` gives a current limit too.
pub(crate) fn mode_from_args(args: &VbusOnArgs) -> VbusMode {
    let max_voltage = args
        .allow_voltage
        .unwrap_or(portwright_core::vbus::DEFAULT_MAX_VOLTAGE_V);
    match args.trip {
        Some(max_current) => portwright_core::vbus::auto_delayed(
            max_voltage,
            max_current,
            args.trip_delay.unwrap_or_default(),
        ),
        None => portwright_core::vbus::force_on(max_voltage),
    }
}

pub(crate) fn fmt_trip(reason: GuardTrip) -> &'static str {
    match reason {
        GuardTrip::OverVoltage => "over-voltage",
        GuardTrip::OverCurrent => "over-current",
        GuardTrip::OverPower => "over-power",
        GuardTrip::VbusAboveRating => "VBUS above 22 V, too much for the board",
        GuardTrip::HardwareOverCurrent => "over-current, cut in hardware",
        GuardTrip::VbusChanged => "the computer's VBUS changed its voltage",
        GuardTrip::ReversePower => "the device has VBUS above the computer's",
        GuardTrip::Unknown(_) => "unknown (newer firmware)",
    }
}

fn trip_json(reason: GuardTrip) -> &'static str {
    match reason {
        GuardTrip::OverVoltage => "over_voltage",
        GuardTrip::OverCurrent => "over_current",
        GuardTrip::OverPower => "over_power",
        GuardTrip::VbusAboveRating => "above_rating",
        GuardTrip::HardwareOverCurrent => "hardware_over_current",
        GuardTrip::VbusChanged => "vbus_changed",
        GuardTrip::ReversePower => "reverse_power",
        GuardTrip::Unknown(_) => "unknown",
    }
}

pub(crate) fn fmt_vbus_state(state: VbusState) -> String {
    match state {
        VbusState::Off => "off".to_string(),
        VbusState::On => "on".to_string(),
        VbusState::Fault => "fault (latched; write the mode again to re-arm)".to_string(),
        VbusState::Tripped(reason) => format!("tripped ({})", fmt_trip(reason)),
        VbusState::TimeUp => "off (its time ran out)".to_string(),
        VbusState::Unknown(_) => "unknown (newer firmware)".to_string(),
    }
}

/// [fmt_vbus_state] in the colour of the state: on is good, a fault or a trip bad.
pub(crate) fn vbus_state_text(theme: &Theme, state: VbusState) -> String {
    let text = fmt_vbus_state(state);
    match state {
        VbusState::On => theme.ok(text).to_string(),
        VbusState::Off | VbusState::TimeUp => text,
        VbusState::Fault | VbusState::Tripped(_) => theme.bad(text).to_string(),
        VbusState::Unknown(_) => theme.warn(text).to_string(),
    }
}

pub(crate) fn state_json(state: VbusState) -> serde_json::Value {
    match state {
        VbusState::Off => serde_json::json!("off"),
        VbusState::On => serde_json::json!("on"),
        VbusState::Fault => serde_json::json!("fault"),
        VbusState::TimeUp => serde_json::json!("time_up"),
        VbusState::Tripped(reason) => serde_json::json!({ "tripped": trip_json(reason) }),
        VbusState::Unknown(_) => serde_json::json!("unknown"),
    }
}

pub(crate) fn fmt_vbus_mode(mode: &VbusMode) -> String {
    match mode {
        VbusMode::ForceOff => "off".to_string(),
        VbusMode::ForceOn { max_voltage } => format!("on, max {:.2} V", max_voltage.to_f64()),
        VbusMode::Auto {
            max_voltage,
            max_current,
            max_power,
            trip_delay,
        } => {
            let limits = format!(
                "auto, max {:.2} V / {:.3} A / {:.2} W",
                max_voltage.to_f64(),
                max_current.to_f64(),
                max_power.to_f64()
            );
            match trip_delay.value {
                0 => limits,
                ms => format!("{limits}, trip delay {ms} ms"),
            }
        }
        VbusMode::Unknown(_) => "unknown (newer firmware)".to_string(),
    }
}

pub(crate) fn mode_json(mode: &VbusMode) -> serde_json::Value {
    match mode {
        VbusMode::ForceOff => serde_json::json!({ "mode": "force_off" }),
        VbusMode::ForceOn { max_voltage } => serde_json::json!({
            "mode": "force_on",
            "max_voltage_v": max_voltage.to_f64(),
        }),
        VbusMode::Auto {
            max_voltage,
            max_current,
            max_power,
            trip_delay,
        } => serde_json::json!({
            "mode": "auto",
            "max_voltage_v": max_voltage.to_f64(),
            "max_current_a": max_current.to_f64(),
            "max_power_w": max_power.to_f64(),
            "trip_delay_ms": trip_delay.value,
        }),
        VbusMode::Unknown(_) => serde_json::json!({ "mode": "unknown" }),
    }
}

fn fmt_data(data: DataPath) -> &'static str {
    match data {
        DataPath::Connected => "connected",
        DataPath::Cut => "cut",
    }
}

fn reading_text(theme: &Theme, r: &MeterReading) -> String {
    format!(
        "{} V   {} mA   {} mW",
        theme.value(format!("{:.3}", r.vbus_in.to_f64())),
        theme.value(format!("{:.1}", r.current.to_f64() * 1000.0)),
        theme.value(format!(
            "{:.1}",
            portwright_core::reading_power_w(r) * 1000.0
        ))
    )
}

/// `power meter`: one reading.
struct Reading(MeterReading);

impl Render for Reading {
    fn text(&self, out: &mut dyn Write, theme: &Theme) -> io::Result<()> {
        writeln!(out, "{}", reading_text(theme, &self.0))
    }

    fn json(&self) -> serde_json::Value {
        reading_json(&self.0)
    }
}

fn reading_json(r: &MeterReading) -> serde_json::Value {
    serde_json::json!({
        "vbus_in_v": r.vbus_in.to_f64(),
        "current_ma": r.current.to_f64() * 1000.0,
        "power_mw": portwright_core::reading_power_w(r) * 1000.0,
    })
}

#[derive(Debug, Subcommand)]
pub enum Power {
    /// Plug VBUS, header VBUS_SW and the meter in one table
    Status,
    /// Turn plug VBUS on (`ForceOn`, or `Auto` with `--trip`)
    ///
    /// Answers once the firmware has judged the load, about 100 ms after the switch-on or the trip delay: a trip shows
    /// its reason and peak, and the exit code is 1.
    #[command(
        after_help = "Examples:\n  pw power on\n  pw power on --trip 0.3 --trip-delay 50ms\n  pw power on --allow-voltage 20 --trip 2\n  pw power on --for 10m"
    )]
    On(VbusOnArgs),
    /// Turn plug VBUS off
    Off,
    /// Turn the plug off by itself after a time, or set that time anew; nothing is switched now
    ///
    /// The dongle counts. At the end it stops the PD source, if it runs, and turns plug VBUS off. Unlike `pw power on --for`,
    /// this leaves the mode and its limits as they are, does not end a running cycle, and also works with the PD source.
    /// `pw power off` ends the time too.
    #[command(after_help = "Examples:\n  pw power off-in 10m\n  pw power off-in never")]
    OffIn {
        /// From now on, 1s to 24h, or `never` to end the time and leave the plug as it is
        #[arg(value_name = "DURATION|never", value_parser = parse_off_in)]
        after: OffIn,
    },
    /// Off for a while, then back to the mode it was in
    ///
    /// Answers once the firmware has judged the load, as `pw power on` does.
    Cycle {
        /// How long to stay off
        #[arg(long, value_name = "DURATION", default_value = DEFAULT_CYCLE_OFF, value_parser = parse_interval)]
        off: Duration,
        /// Take the plug SBU lines to Hi-Z first, so nothing on them back-powers the DUT
        #[arg(long)]
        release_sbu: bool,
        /// Switch off this long after the call, 0s to 60s, timed by the dongle (firmware with wire w2.2)
        #[arg(long, value_name = "DURATION", value_parser = parse_after)]
        after: Option<Duration>,
    },
    /// A short VBUS dropout, 10us to 1s, both edges from the dongle's timer
    ///
    /// Prints how long the switch's enable was low and how late the off edge came, as the dongle's timer counted
    /// them. The DUT sees a longer dropout: the switch turns VBUS back on over about 2 ms.
    #[command(
        after_help = "Examples:\n  pw power pulse --off 100us\n  pw power pulse --off 5ms --after 2s --format json"
    )]
    Pulse {
        /// How long the switch's enable stays low
        #[arg(long, value_name = "DURATION", default_value = DEFAULT_PULSE_OFF, value_parser = parse_pulse_off)]
        off: Duration,
        /// Switch off this long after the call, 0s to 60s
        #[arg(long, value_name = "DURATION", value_parser = parse_after)]
        after: Option<Duration>,
    },
    /// One meter reading: VBUS_IN, current to the DUT, power
    Meter,
    /// Stream meter readings until interrupted (Ctrl-C) or `--count` readings
    ///
    /// Each line is stamped with the device's time since the first reading.
    #[command(
        after_help = "Examples:\n  pw power watch\n  pw power watch --interval 1s --count 5\n  pw power watch --on-change --format jsonl"
    )]
    Watch {
        /// Delay between two samples, the on-change debounce with `--on-change`, or how old a batch of samples
        /// may get with `--samples`
        #[arg(
            short,
            long,
            value_name = "DURATION",
            env = "PORTWRIGHT_POWER_INTERVAL",
            default_value = DEFAULT_WATCH_INTERVAL,
            value_parser = parse_interval,
        )]
        interval: Duration,
        /// Send only when the reading moves beyond the meter's deadband, instead of every interval
        #[arg(long, conflicts_with = "samples")]
        on_change: bool,
        /// Every ADC sequence (~1.4 kHz, not averaged over the meter window), each with its device time
        #[arg(long)]
        samples: bool,
        /// Stop after this many readings (CLI-58)
        #[arg(short = 'n', long, value_name = "N", value_parser = clap::value_parser!(u64).range(1..))]
        count: Option<u64>,
    },
    /// Live charts of current and power in the terminal, each axis in the unit that suits it (µA, mA, A)
    ///
    /// VBUS shows as a number on the top line; v adds its chart. Keys: s and S step the reading rate from 1s down to
    /// the meter window, then every sample (firmware with meter-samples), scaling the time window with it; space
    /// pauses, + and - zoom the time window, q quits.
    #[command(
        after_help = "Examples:\n  pw power plot\n  pw power plot --window 5m --interval 1s\n  pw power plot --samples --window 2s"
    )]
    Plot {
        /// Delay between two readings, the on-change debounce with `--on-change`, or how old a batch of samples
        /// may get with `--samples`
        #[arg(
            short,
            long,
            value_name = "DURATION",
            env = "PORTWRIGHT_POWER_INTERVAL",
            default_value = DEFAULT_PLOT_INTERVAL,
            value_parser = parse_interval,
        )]
        interval: Duration,
        /// How much time the charts show, 100ms to 1h (+ and - zoom it, s and S scale it with the rate)
        #[arg(short, long, value_name = "DURATION", default_value = DEFAULT_PLOT_WINDOW, value_parser = parse_window)]
        window: Duration,
        /// Plot only when the reading moves beyond the meter's deadband
        #[arg(long, conflicts_with = "samples")]
        on_change: bool,
        /// Every ADC sequence (~1.4 kHz, not averaged over the meter window), at its device time
        #[arg(long)]
        samples: bool,
    },
    /// Meter exactly the span of a command, or of a fixed time: time, energy, charge, peak and mean
    ///
    /// Zeroes the meter's totals, runs the command (its output goes to stderr, so stdout carries only the result),
    /// and reads them again. The command's exit code is the exit code of `pw`; with `--repeat` the first non-zero one.
    Measure {
        /// Measure this long instead of a command (a multiple of 100ms of the meter's clock, at least this)
        #[arg(
            long = "for",
            value_name = "DURATION",
            value_parser = parse_interval,
            conflicts_with = "command",
            required_unless_present = "command"
        )]
        span: Option<Duration>,
        /// Run and measure N times, with a mean of the runs
        #[arg(long, value_name = "N", default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..=1000))]
        repeat: u32,
        /// The command to run, after `--`
        #[arg(last = true, value_name = "COMMAND")]
        command: Vec<String>,
    },
    // --8<-- [start:totals_args]
    /// Charge and energy totals since boot or the last reset
    Totals {
        /// Zero the totals first
        #[arg(long)]
        reset: bool,
    },
    // --8<-- [end:totals_args]
    /// Calibrate the meter against a reference meter: measure points, check the constants, store them
    ///
    /// Put a reference meter at the receptacle, at the plug and in the load's path, add a `point` per load and
    /// voltage, look at `show`, then `write`.
    #[command(subcommand)]
    Calibrate(super::power_calibrate::Calibrate),
}

pub fn run(ctx: &Context, command: Power) -> anyhow::Result<ExitCode> {
    match command {
        Power::Status => status(ctx),
        Power::On(args) => on(ctx, args),
        Power::Off => off(ctx),
        Power::OffIn { after } => off_in(ctx, after),
        Power::Cycle {
            off,
            release_sbu,
            after,
        } => cycle(ctx, off, release_sbu, after),
        Power::Pulse { off, after } => pulse(ctx, off, after),
        Power::Meter => meter(ctx),
        Power::Watch {
            interval,
            on_change,
            samples,
            count,
        } => watch(ctx, Source::new(interval, on_change, samples), count),
        Power::Plot {
            interval,
            window,
            on_change,
            samples,
        } => super::power_plot::run(ctx, Source::new(interval, on_change, samples), window),
        Power::Measure {
            span,
            repeat,
            command,
        } => measure(ctx, span, repeat, &command),
        Power::Totals { reset } => totals(ctx, reset),
        Power::Calibrate(command) => super::power_calibrate::run(ctx, command),
    }
}

struct Status {
    plug_vbus: VbusState,
    /// `None` from a firmware before wire w4.5.
    plug_volts: Option<Volt>,
    plug_mode: VbusMode,
    /// The time left of `plug.vbus_off_after`.
    off_after: Option<Duration>,
    data: DataPath,
    header_vbus: VbusState,
    header_mode: VbusMode,
    relay: bool,
    meter: Option<MeterReading>,
}

fn status(ctx: &Context) -> anyhow::Result<ExitCode> {
    let s = super::with_dongle(ctx, async |dongle| {
        let plug = dongle.plug();
        let header = dongle.header();
        Ok(Status {
            plug_vbus: plug.vbus().await?,
            plug_volts: super::optional(dongle.meter().vbus_plug().await)?,
            plug_mode: plug.vbus_mode().await?,
            off_after: super::optional(plug.vbus_off_after().await)?.flatten(),
            data: plug.data().await?,
            header_vbus: header.vbus_sw().await?,
            header_mode: header.vbus_sw_mode().await?,
            relay: header.relay().await?,
            meter: super::optional(dongle.meter().reading().await)?,
        })
    })?;
    Output::stdout(ctx).emit(&s)?;
    Ok(ExitCode::Success)
}

impl Render for Status {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let s = self;
        let row = |out: &mut dyn Write, group: &str, key: &str, value: &dyn std::fmt::Display| {
            writeln!(out, "{:<8}{:<7}{value}", th.heading(group), th.key(key))
        };
        row(out, "plug", "vbus", &vbus_state_text(th, s.plug_vbus))?;
        row(out, "", "mode", &th.value(fmt_vbus_mode(&s.plug_mode)))?;
        if let Some(left) = s.off_after {
            row(out, "", "off in", &th.value(fmt_left(left)))?;
        }
        if let Some(v) = &s.plug_volts {
            row(out, "", "volts", &th.value(format!("{:.3} V", v.to_f64())))?;
        }
        let data = match s.data {
            DataPath::Connected => th.ok(fmt_data(s.data)).to_string(),
            DataPath::Cut => fmt_data(s.data).to_string(),
        };
        row(out, "", "data", &data)?;
        row(out, "header", "vbus", &vbus_state_text(th, s.header_vbus))?;
        row(out, "", "mode", &th.value(fmt_vbus_mode(&s.header_mode)))?;
        row(
            out,
            "",
            "relay",
            &th.value(if s.relay { "closed" } else { "open" }),
        )?;
        match &s.meter {
            Some(r) => writeln!(out, "{:<8}{}", th.heading("meter"), reading_text(th, r)),
            None => writeln!(
                out,
                "{:<8}{}",
                th.heading("meter"),
                th.dim("(not implemented by the device's firmware)")
            ),
        }
    }

    fn json(&self) -> serde_json::Value {
        let s = self;
        serde_json::json!({
            "plug": {
                "vbus": state_json(s.plug_vbus),
                "vbus_v": s.plug_volts.as_ref().map(Volt::to_f64),
                "mode": mode_json(&s.plug_mode),
                "off_after_s": s.off_after.map(left_s),
                "data": fmt_data(s.data),
            },
            "header": {
                "vbus": state_json(s.header_vbus),
                "mode": mode_json(&s.header_mode),
                "relay": s.relay,
            },
            "meter": s.meter.as_ref().map(reading_json),
        })
    }
}

/// The state a switch ended in after `on` / `off` / `cycle`: `plug vbus: on`.
pub(crate) struct VbusReport<'a> {
    pub label: &'a str,
    pub state: VbusState,
    /// The peak that tripped it, where the meter read it.
    pub peak: Option<Ampere>,
    /// When it goes off by itself, as asked with `--for`.
    pub off_after: Option<Duration>,
}

impl Render for VbusReport<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        write!(
            out,
            "{} {}: {}",
            th.heading(self.label),
            th.key("vbus"),
            vbus_state_text(th, self.state)
        )?;
        if let Some(peak) = &self.peak {
            let peak_ma = format!("{:.1}", peak.to_f64() * 1000.0);
            write!(out, "   {} {} mA", th.key("peak"), th.value(peak_ma))?;
        }
        if let Some(left) = self.off_after {
            write!(out, "   {} {}", th.key("off in"), th.value(fmt_left(left)))?;
        }
        writeln!(out)
    }

    fn json(&self) -> serde_json::Value {
        let mut report = serde_json::json!({ "label": self.label, "vbus": state_json(self.state) });
        if let Some(peak) = &self.peak {
            report["peak_ma"] = serde_json::json!(peak.to_f64() * 1000.0);
        }
        if let Some(left) = self.off_after {
            report["off_after_s"] = left_s(left).into();
        }
        report
    }
}

/// Prints the resulting state and turns it into an exit code: success only when VBUS actually ended up `On`
/// (`off` instead asks for `Off`), so a trip or a fault that leaves it otherwise is a scriptable failure.
pub(crate) fn report_vbus_state(
    ctx: &Context,
    label: &str,
    state: VbusState,
    want_on: bool,
) -> anyhow::Result<ExitCode> {
    let ok = if want_on {
        matches!(state, VbusState::On)
    } else {
        matches!(state, VbusState::Off)
    };
    report(
        ctx,
        &VbusReport {
            label,
            state,
            peak: None,
            off_after: None,
        },
        ok,
    )
}

/// [report_vbus_state] of plug VBUS switched on and judged: a trip comes with its peak.
fn report_judged(
    ctx: &Context,
    judged: Judged,
    off_after: Option<Duration>,
) -> anyhow::Result<ExitCode> {
    let ok = matches!(judged.state, VbusState::On);
    report(
        ctx,
        &VbusReport {
            label: "plug",
            state: judged.state,
            peak: judged.peak,
            // a trip leaves nothing to switch off
            off_after: off_after.filter(|_| ok),
        },
        ok,
    )
}

fn report(ctx: &Context, report: &VbusReport<'_>, ok: bool) -> anyhow::Result<ExitCode> {
    Output::stdout(ctx).emit(report)?;
    Ok(if ok {
        ExitCode::Success
    } else {
        ExitCode::Failure
    })
}

fn on(ctx: &Context, args: VbusOnArgs) -> anyhow::Result<ExitCode> {
    let mode = mode_from_args(&args);
    let set = super::with_dongle(ctx, async |dongle| {
        let plug = dongle.plug();
        plug.with_off_after(args.off_after, plug.switch_on(mode))
            .await
    })?;
    note_ended(ctx, set.ended);
    report_judged(ctx, set.answer, args.off_after)
}

/// `power off-in`: the time as the dongle has it now.
struct OffInReport(Option<Duration>);

impl Render for OffInReport {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let left = self.0.map_or_else(|| "never".to_owned(), fmt_left);
        writeln!(
            out,
            "{} {}: {}",
            th.heading("plug"),
            th.key("off in"),
            th.value(left)
        )
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "label": "plug", "off_after_s": self.0.map(left_s) })
    }
}

fn off_in(ctx: &Context, after: OffIn) -> anyhow::Result<ExitCode> {
    let after = match after {
        OffIn::After(after) => Some(after),
        OffIn::Never => None,
    };
    let left = super::with_dongle(ctx, async |dongle| {
        let plug = dongle.plug();
        plug.set_vbus_off_after(after).await?;
        plug.vbus_off_after().await
    })?;
    Output::stdout(ctx).emit(&OffInReport(left))?;
    Ok(ExitCode::Success)
}

fn off(ctx: &Context) -> anyhow::Result<ExitCode> {
    let state = super::with_dongle(ctx, async |dongle| {
        dongle.plug().set_vbus_mode(VbusMode::ForceOff).await?;
        dongle.plug().vbus().await
    })?;
    report_vbus_state(ctx, "plug", state, false)
}

fn cycle(
    ctx: &Context,
    off: Duration,
    release_sbu: bool,
    after: Option<Duration>,
) -> anyhow::Result<ExitCode> {
    let off_s = portwright_core::vbus::milliseconds(off.as_secs_f64());
    let judged = with_countdown(ctx, off, after, async |dongle| {
        dongle
            .plug()
            .cycle_judged(off_s, release_sbu, after.map(micros))
            .await
    })?;
    report_judged(ctx, judged, None)
}

fn pulse(ctx: &Context, off: Duration, after: Option<Duration>) -> anyhow::Result<ExitCode> {
    let pulse = with_countdown(ctx, off, after, async |dongle| {
        dongle
            .plug()
            .vbus_pulse(micros(off), after.map(micros))
            .await
    })?;
    Output::stdout(ctx).emit(&PulseReport(&pulse))?;
    Ok(if matches!(pulse.state, VbusState::On) {
        ExitCode::Success
    } else {
        ExitCode::Failure
    })
}

/// Runs a timed cycle; one that takes a second or more counts down on stderr (CLI-53), a short one would only
/// flicker.
fn with_countdown<T>(
    ctx: &Context,
    off: Duration,
    after: Option<Duration>,
    call: impl AsyncFnOnce(&portwright_core::Dongle) -> portwright_core::Result<T>,
) -> anyhow::Result<T> {
    let after = after.unwrap_or_default();
    let spinner = (after + off >= Duration::from_secs(1)).then(|| Spinner::new(ctx, ""));
    super::with_dongle(ctx, async |dongle| {
        let cycle = call(dongle);
        let Some(spinner) = &spinner else {
            return cycle.await;
        };
        let started = std::time::Instant::now();
        let countdown = async {
            loop {
                let elapsed = started.elapsed();
                spinner.set_message(if elapsed < after {
                    format!("plug VBUS off in {:.1} s", (after - elapsed).as_secs_f64())
                } else {
                    format!(
                        "plug VBUS off, back on in {:.1} s",
                        (after + off).saturating_sub(elapsed).as_secs_f64()
                    )
                });
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        };
        tokio::select! {
            result = cycle => result,
            never = countdown => never,
        }
    })
}

/// `power pulse`: the state after it and the edges as the dongle's timer saw them.
struct PulseReport<'a>(&'a VbusPulse);

impl Render for PulseReport<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let p = self.0;
        writeln!(
            out,
            "{} {}: {}   {} {} us   {} {} us",
            th.heading("plug"),
            th.key("vbus"),
            vbus_state_text(th, p.state),
            th.key("off"),
            th.value(whole_us(&p.off)),
            th.key("late"),
            th.value(whole_us(&p.late)),
        )
    }

    fn json(&self) -> serde_json::Value {
        let p = self.0;
        serde_json::json!({
            "label": "plug",
            "vbus": state_json(p.state),
            "off_us": whole_us(&p.off),
            "late_us": whole_us(&p.late),
        })
    }
}

/// A time the firmware counts in microseconds, as whole microseconds.
fn whole_us(s: &Second) -> u64 {
    (s.to_f64() * 1e6).round().max(0.0) as u64
}

fn meter(ctx: &Context) -> anyhow::Result<ExitCode> {
    let reading = super::with_dongle(ctx, async |dongle| dongle.meter().reading().await)?;
    Output::stdout(ctx).emit(&Reading(reading))?;
    Ok(ExitCode::Success)
}

/// `power totals`.
struct Totals(MeterTotals);

impl Render for Totals {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let t = &self.0;
        writeln!(
            out,
            "{} mAh   {} mWh   {} {} mA   {} {}",
            th.value(format!("{:.2}", t.charge.to_f64() / 3.6)),
            th.value(format!("{:.2}", t.energy.to_f64() / 3.6)),
            th.key("peak"),
            th.value(format!("{:.1}", t.peak_current.to_f64() * 1000.0)),
            th.key("since"),
            th.value(humantime::format_duration(Duration::from_secs_f64(
                t.since.to_f64().max(0.0)
            )))
        )
    }

    fn json(&self) -> serde_json::Value {
        let t = &self.0;
        serde_json::json!({
            "charge_mah": t.charge.to_f64() / 3.6,
            "energy_mwh": t.energy.to_f64() / 3.6,
            "peak_current_ma": t.peak_current.to_f64() * 1000.0,
            "since_s": t.since.to_f64(),
        })
    }
}

// --8<-- [start:totals]
fn totals(ctx: &Context, reset: bool) -> anyhow::Result<ExitCode> {
    let totals = super::with_dongle(ctx, async |dongle| {
        let meter = dongle.meter();
        if reset {
            meter.reset_totals().await?;
        }
        meter.totals().await
    })?;
    Output::stdout(ctx).emit(&Totals(totals))?;
    Ok(ExitCode::Success)
}
// --8<-- [end:totals]

/// The tick of the observer a measurement keeps open, and so the grain of `--for`.
const MEASURE_TICK: Duration = Duration::from_millis(100);

/// One measured run of `power measure`.
struct Run {
    measurement: Measurement,
    /// The command's exit code; 0 for `--for`.
    exit: u8,
}

/// `power measure`: every run and their mean.
struct Measured(Vec<Run>);

impl Measured {
    fn mean(&self) -> Measurement {
        let n = self.0.len() as f64;
        let sum =
            |f: fn(&Measurement) -> f64| self.0.iter().map(|r| f(&r.measurement)).sum::<f64>() / n;
        Measurement {
            time_s: sum(|m| m.time_s),
            charge_c: sum(|m| m.charge_c),
            energy_j: sum(|m| m.energy_j),
            peak_a: self
                .0
                .iter()
                .map(|r| r.measurement.peak_a)
                .fold(0.0, f64::max),
        }
    }
}

fn measurement_json(m: &Measurement) -> serde_json::Value {
    serde_json::json!({
        "time_s": m.time_s,
        "energy_j": m.energy_j,
        "charge_c": m.charge_c,
        "peak_current_a": m.peak_a,
        "mean_current_a": m.mean_current_a(),
        "mean_power_w": m.mean_power_w(),
    })
}

/// `value` with an SI prefix and three significant digits: `7.00 J`, `14.1 mA`, `820 uJ`.
fn si(value: f64, unit: &str) -> String {
    let a = value.abs();
    let (scale, prefix) = if a >= 1.0 || a == 0.0 {
        (1.0, "")
    } else if a >= 1e-3 {
        (1e3, "m")
    } else {
        (1e6, "u")
    };
    let x = value * scale;
    let decimals = match x.abs() {
        v if v >= 100.0 => 0,
        v if v >= 10.0 => 1,
        _ => 2,
    };
    format!("{x:.decimals$} {prefix}{unit}")
}

fn measurement_text(
    out: &mut dyn Write,
    th: &Theme,
    label: &str,
    m: &Measurement,
) -> io::Result<()> {
    writeln!(
        out,
        "{label} {}   {} {}   {} {}   {} {}   {} {} {}",
        th.value(format!("{:.2} s", m.time_s)),
        th.key("energy"),
        th.value(si(m.energy_j, "J")),
        th.key("charge"),
        th.value(si(m.charge_c, "C")),
        th.key("peak"),
        th.value(si(m.peak_a, "A")),
        th.key("mean"),
        th.value(si(m.mean_current_a(), "A")),
        th.value(si(m.mean_power_w(), "W")),
    )
}

impl Render for Measured {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        for (i, run) in self.0.iter().enumerate() {
            let label = if self.0.len() > 1 {
                th.heading(format!("run {}", i + 1)).to_string()
            } else {
                th.heading("time").to_string()
            };
            measurement_text(out, th, &label, &run.measurement)?;
        }
        if self.0.len() > 1 {
            measurement_text(out, th, &th.heading("mean").to_string(), &self.mean())?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        let runs = self
            .0
            .iter()
            .map(|r| {
                let mut v = measurement_json(&r.measurement);
                v["exit"] = serde_json::json!(r.exit);
                v
            })
            .collect::<Vec<_>>();
        serde_json::json!({ "runs": runs, "mean": measurement_json(&self.mean()) })
    }
}

/// The exit code of a finished command; a signal is 128 + its number, as a shell reports it.
fn command_exit(status: std::process::ExitStatus) -> u8 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return u8::try_from(128 + signal).unwrap_or(255);
        }
    }
    status
        .code()
        .and_then(|c| u8::try_from(c).ok())
        .unwrap_or(1)
}

/// Starts `command`, its stdout on our stderr so that stdout stays the result's.
fn spawn_command(command: &[String]) -> anyhow::Result<tokio::process::Child> {
    let (program, args) = command
        .split_first()
        .ok_or_else(|| anyhow::anyhow!("no command"))?;
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args);
    #[cfg(unix)]
    {
        use std::os::fd::AsFd;
        cmd.stdout(std::process::Stdio::from(
            io::stderr().as_fd().try_clone_to_owned()?,
        ));
    }
    cmd.spawn()
        .map_err(|e| anyhow::anyhow!("cannot run {program}: {e}"))
}

fn measure(
    ctx: &Context,
    span: Option<Duration>,
    repeat: u32,
    command: &[String],
) -> anyhow::Result<ExitCode> {
    let selector = super::selector(ctx)?;
    let runs = super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let meter = dongle.meter();
        let mut runs = Vec::new();
        for _ in 0..repeat {
            let mut measuring = meter.begin_measurement(MEASURE_TICK).await?;
            let exit = match span {
                Some(span) => {
                    measuring.wait_device_time(&meter, span).await?;
                    0
                }
                None => command_exit(spawn_command(command)?.wait().await?),
            };
            let measurement = measuring.finish(&meter).await?;
            runs.push(Run { measurement, exit });
        }
        dongle.close().await?;
        Ok::<_, anyhow::Error>(runs)
    })?;
    let exit = runs.iter().map(|r| r.exit).find(|&e| e != 0);
    Output::stdout(ctx).emit(&Measured(runs))?;
    Ok(match exit {
        None => ExitCode::Success,
        Some(code) => ExitCode::Command(code),
    })
}

fn watch(ctx: &Context, source: Source, count: Option<u64>) -> anyhow::Result<ExitCode> {
    if matches!(ctx.format, Format::Json) {
        anyhow::bail!("`power watch` streams data: use `--format text` or `--format jsonl`");
    }
    let mut out = Output::stdout(ctx);
    let selector = super::selector(ctx)?;
    super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let mut observer = observe_meter(&dongle, source).await?;
        print_readings(ctx, &mut observer, count, &mut out).await?;
        dongle.close().await?;
        Ok::<(), anyhow::Error>(())
    })?;
    Ok(ExitCode::Success)
}

/// Prints the readings of `observer` until `count` are out or Ctrl-C. A stream that ends before is an error.
async fn print_readings<W: Write>(
    ctx: &Context,
    observer: &mut Observer<PowerMeterUpdate>,
    count: Option<u64>,
    out: &mut Output<W>,
) -> anyhow::Result<()> {
    let mut clock = WatchClock::default();
    let mut left = count.unwrap_or(u64::MAX);
    while left > 0 {
        tokio::select! {
            event = observer.recv_event() => match event {
                Ok(ObserveEvent::Update(u)) => {
                    if u.missed > 0 {
                        ctx.warn_loss(format!("{} sample(s) missed", u.missed));
                    }
                    match u.value.reading {
                        Some(BatchedOwned::Samples(series)) => {
                            match BatchedOwned::Samples(series)
                                .into_samples(u.t, u.sample_times.as_deref())
                            {
                                Ok(rows) => {
                                    for (r, t) in rows.into_iter().take(usize::try_from(left).unwrap_or(usize::MAX)) {
                                        out.record(&SampleLine { t_s: t.as_ref().map(Second::to_f64), reading: r })?;
                                        left -= 1;
                                    }
                                }
                                Err(e) => ctx.warn_loss(format!("malformed samples: {e}")),
                            }
                        }
                        Some(BatchedOwned::One(r)) => {
                            out.record(&WatchLine { elapsed: clock.elapsed(u.t.as_ref()), reading: r })?;
                            left -= 1;
                        }
                        None => {}
                    }
                }
                Ok(ObserveEvent::Disconnected) => ctx.note("link down, waiting..."),
                Ok(ObserveEvent::Resumed) => ctx.note("link back"),
                Ok(ObserveEvent::Dropped { events }) => {
                    ctx.warn_loss(format!("{events} update(s) dropped, the queue was full"));
                }
                Ok(ObserveEvent::Ended) => anyhow::bail!("the device ended the observation"),
                Err(e) => return Err(e.into()),
            },
            _ = tokio::signal::ctrl_c() => break,
        }
    }
    Ok(())
}

/// Observe `meter.reading` as `source` asks: `power watch` and `power plot`.
pub(crate) async fn observe_meter(
    dongle: &portwright_core::Dongle,
    source: Source,
) -> portwright_core::Result<Observer<PowerMeterUpdate>> {
    let mode = match source {
        Source::Samples(max_age) => return dongle.meter().observe_samples(max_age).await,
        Source::Every(interval) => periodic(interval),
        Source::OnChange(debounce) => on_change_mode(debounce),
    };
    dongle
        .meter()
        .observe(PowerMeterObserve::default().reading(mode))
        .await
}

/// One sample of `--samples`: its device time (seconds since the dongle started) and the reading.
struct SampleLine {
    t_s: Option<f64>,
    reading: MeterReading,
}

impl Render for SampleLine {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        match self.t_s {
            Some(t) => writeln!(
                out,
                "{}  {}",
                th.dim(format!("{t:>12.6}s")),
                reading_text(th, &self.reading)
            ),
            None => writeln!(
                out,
                "{}  {}",
                th.dim(format!("{:>13}", "?")),
                reading_text(th, &self.reading)
            ),
        }
    }

    fn json(&self) -> serde_json::Value {
        let mut line = reading_json(&self.reading);
        line["device_t_s"] = serde_json::json!(self.t_s);
        line
    }
}

/// One reading of `power watch`, with the time since the command started.
/// Time of a `power watch` line since the first: the device's time, so the stamps are the meter's own; the host's
/// clock for a firmware that sends none.
#[derive(Default)]
struct WatchClock {
    first_device_s: Option<f64>,
    started: Option<std::time::Instant>,
}

impl WatchClock {
    fn elapsed(&mut self, device: Option<&Second>) -> Duration {
        match device.map(Second::to_f64) {
            Some(t) => {
                let first = *self.first_device_s.get_or_insert(t);
                Duration::from_secs_f64((t - first).max(0.0))
            }
            None => self
                .started
                .get_or_insert_with(std::time::Instant::now)
                .elapsed(),
        }
    }
}

struct WatchLine {
    elapsed: Duration,
    reading: MeterReading,
}

impl Render for WatchLine {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(
            out,
            "{}  {}",
            th.dim(format!("+{:>8.3}s", self.elapsed.as_secs_f64())),
            reading_text(th, &self.reading)
        )
    }

    fn json(&self) -> serde_json::Value {
        let mut line = reading_json(&self.reading);
        line["t_s"] = serde_json::json!(self.elapsed.as_secs_f64());
        line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_core::mock::{MockDevice, MockDeviceExt as _};

    fn mv(v: i32) -> Volt {
        Volt::milli(v)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn status_text_and_json() {
        let mock = MockDevice::start("cli/power_status");
        let dongle = mock.open().await.unwrap();
        let mut s = Status {
            plug_vbus: dongle.plug().vbus().await.unwrap(),
            plug_volts: Some(dongle.meter().vbus_plug().await.unwrap()),
            plug_mode: dongle.plug().vbus_mode().await.unwrap(),
            off_after: None,
            data: dongle.plug().data().await.unwrap(),
            header_vbus: dongle.header().vbus_sw().await.unwrap(),
            header_mode: dongle.header().vbus_sw_mode().await.unwrap(),
            relay: dongle.header().relay().await.unwrap(),
            meter: Some(dongle.meter().reading().await.unwrap()),
        };
        insta::assert_snapshot!(crate::output::render(Format::Text, &s));
        insta::assert_snapshot!(crate::output::render(Format::Json, &s));
        s.off_after = Some(Duration::from_millis(599_001));
        let text = crate::output::render(Format::Text, &s);
        assert!(text.contains("off in") && text.contains("10m"), "{text}");
        let json = crate::output::render(Format::Json, &s);
        assert!(json.contains("\"off_after_s\":600"), "{json}");
        let r = Reading(s.meter.clone().unwrap());
        insta::assert_snapshot!(crate::output::render(Format::Text, &r));
        insta::assert_snapshot!(crate::output::render(Format::Json, &r));
        let totals = Totals(dongle.meter().totals().await.unwrap());
        insta::assert_snapshot!(crate::output::render(Format::Text, &totals));
        insta::assert_snapshot!(crate::output::render(Format::Json, &totals));
        dongle.close().await.unwrap();
    }

    #[test]
    fn vbus_report_and_stream_lines() {
        let tripped = VbusReport {
            label: "plug",
            state: VbusState::Tripped(GuardTrip::OverCurrent),
            peak: Some(Ampere::micro(620_400)),
            off_after: None,
        };
        insta::assert_snapshot!(crate::output::render(Format::Text, &tripped));
        insta::assert_snapshot!(crate::output::render(Format::Json, &tripped));
        let reading = MeterReading {
            vbus_in: mv(5_012),
            current: portwright_core::api::Ampere::milli(250),
        };
        let line = WatchLine {
            elapsed: Duration::from_millis(1_250),
            reading: reading.clone(),
        };
        insta::assert_snapshot!(crate::output::render(Format::Text, &line));
        insta::assert_snapshot!(crate::output::render(Format::Jsonl, &line));
        let sample = SampleLine {
            t_s: Some(12.5),
            reading,
        };
        insta::assert_snapshot!(crate::output::render(Format::Text, &sample));
        insta::assert_snapshot!(crate::output::render(Format::Jsonl, &sample));
    }

    #[test]
    fn colour_only_with_a_theme_that_has_it() {
        let s = VbusReport {
            label: "plug",
            state: VbusState::On,
            peak: None,
            off_after: None,
        };
        let mut out = crate::output::Output::new(Format::Text, Theme::new(true), Vec::new());
        out.emit(&s).unwrap();
        let coloured = String::from_utf8(out.into_inner()).unwrap();
        assert!(coloured.contains('\x1b'), "{coloured:?}");
        assert_eq!(crate::output::render(Format::Text, &s), "plug vbus: on\n");
    }

    #[test]
    fn mode_from_args_defaults_to_5_5v() {
        let args = VbusOnArgs {
            allow_voltage: None,
            trip: None,
            trip_delay: None,
            off_after: None,
        };
        match mode_from_args(&args) {
            VbusMode::ForceOn { max_voltage } => assert_eq!(max_voltage.to_f64(), 5.5),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_time_until_off_has_a_range() {
        let minutes = Duration::from_secs(600);
        assert_eq!(parse_off_after("10m"), Ok(minutes));
        assert_eq!(parse_off_after("24h"), Ok(OFF_AFTER_MAX));
        for wrong in ["0s", "999ms", "24h 1s", "ten", "never"] {
            assert!(parse_off_after(wrong).is_err(), "{wrong}");
        }
        assert_eq!(parse_off_in("never"), Ok(OffIn::Never));
        assert_eq!(parse_off_in("10m"), Ok(OffIn::After(minutes)));
        assert_eq!(fmt_left(Duration::from_millis(599_001)), "10m");
    }

    #[test]
    fn mode_from_args_with_trip_is_auto() {
        let args = VbusOnArgs {
            allow_voltage: Some(20.0),
            trip: Some(2.0),
            trip_delay: Some(Duration::from_millis(50)),
            off_after: None,
        };
        match mode_from_args(&args) {
            VbusMode::Auto {
                max_voltage,
                max_current,
                trip_delay,
                ..
            } => {
                assert_eq!(max_voltage.to_f64(), 20.0);
                assert_eq!(max_current.to_f64(), 2.0);
                assert_eq!(trip_delay.value, 50);
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn quantity_parses_plain_and_suffixed() {
        assert_eq!(parse_volt("5.5"), Ok(5.5));
        assert_eq!(parse_volt("20V"), Ok(20.0));
        assert_eq!(parse_ampere("2A"), Ok(2.0));
        assert!(parse_volt("-1").is_err());
        assert!(parse_volt("nope").is_err());
        assert_eq!(parse_trip_delay("1s"), Ok(Duration::from_secs(1)));
        assert!(parse_trip_delay("1001ms").is_err());
    }

    fn quiet_context() -> Context {
        Context {
            device: None,
            format: Format::Text,
            color: crate::cli::ColorMode::Never,
            verbosity: 0,
            quiet: true,
            config: Vec::new(),
            host: crate::host::Host::isolated(vec![]),
            lock_wait: std::time::Duration::ZERO,
            command_line: String::new(),
        }
    }

    /// `power watch` whose stream ends before its count: a failure, not a short result with exit 0.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_watch_that_ends_early_fails() {
        let mock = MockDevice::start("cli/power_watch_ends");
        let dongle = mock.open().await.unwrap();
        let source = Source::Every(Duration::from_millis(20));
        let mut observer = observe_meter(&dongle, source).await.unwrap();
        dongle.close().await.unwrap();
        let mut out = Output::new(Format::Jsonl, Theme::plain(), Vec::new());
        let ctx = quiet_context();
        let watched = print_readings(&ctx, &mut observer, None, &mut out);
        let ended = tokio::time::timeout(Duration::from_secs(5), watched)
            .await
            .expect("the closed link ends the stream");
        assert!(ended.is_err(), "{ended:?}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn on_reports_a_trip_as_failure() {
        let mock = MockDevice::start("cli/power_trip");
        // a switch that tripped after it was on (the mock refuses to switch on over the limit, CORE-6)
        mock.with(|s| s.plug_vbus = VbusState::Tripped(GuardTrip::OverVoltage))
            .await;
        let dongle = mock.open().await.unwrap();
        let state = dongle.plug().vbus().await.unwrap();
        assert_eq!(state, VbusState::Tripped(GuardTrip::OverVoltage));
        let ctx = quiet_context();
        let code = report_vbus_state(&ctx, "plug", state, true).unwrap();
        assert!(matches!(code, ExitCode::Failure));
        dongle.close().await.unwrap();
    }
}
