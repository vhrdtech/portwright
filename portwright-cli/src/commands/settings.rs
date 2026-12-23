//! `portwright settings` - `device.settings` kept in flash (API-19, CLI-47): plug VBUS at boot, the button action,
//! the meter's window and deadband, the plug UART's default line settings, and VIO at boot. A write answers `Ok` only
//! once the value is actually stored (`CommonError::Fault` otherwise, see [fault_note]); `settings reset` puts every
//! setting and the label back to its default, factory data stays. The design doc's `reset --factory` isn't in the
//! API (FEATURES.md CLI-47) and so isn't here either.

use std::io::{self, Write};

use clap::{Args, Subcommand, ValueEnum};

use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;
use portwright_core::api::{Ampere, ButtonAction, MeterDeadband, Second, VbusMode, Volt};
use portwright_core::vbus;
use ww_si::{Baud, Prefix};
use ww_uart::{DataBits, Mode as UartMode, Parity, StopBits, UartConfig};

use super::power;

/// A setting of `device.settings`, named as the API property it stores.
#[derive(Debug, Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
pub enum SettingKey {
    /// `plug.vbus_mode` at boot: `off`, `on [--max-voltage V]`, `auto --trip A [--trip-delay DURATION]
    /// [--max-voltage V]`
    PlugVbusAtBoot,
    /// What a press of the button does, from now on and after a start: `off`, `toggle-vbus`, `cycle-vbus` (0.5 s off)
    /// or `toggle-data`
    ButtonAction,
    /// Boot value of `meter.window`: a duration, 0.8 ms..=14.3 ms (one ADC buffer), e.g. `10ms`
    MeterWindow,
    /// Boot value of `meter.deadband`: `VOLT,AMPERE` (e.g. `20mV,10mA`), or `--voltage`/`--current`
    MeterDeadband,
    /// Default config of `uart[0]`: `"BAUD BITSPARITYSTOP"` (quoted), e.g. `"115200 8N1"`, and/or
    /// `--back-feed-guard on|off`
    UartPlug,
    /// Current to the device at which the hardware cuts plug VBUS in any mode: 3.6 A..=6 A, e.g. `5A`
    PlugVbusCutCurrent,
    /// VIO at every start, the level of the SBU lines and H1..H3: `off`, or 1.2 V..=3.3 V, e.g. `1.8V`
    VioAtBoot,
    /// How far the device may have plug VBUS above the computer's before it is cut: 0.8 V..=5 V, e.g. `1V`
    PlugVbusReverseMargin,
}

/// `--back-feed-guard`: whether the plug UART keeps SBU undriven while the device has no power.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Guard {
    /// Drive SBU only while the device has power (the default)
    On,
    /// Drive SBU at once, also toward an unpowered device
    Off,
}

#[derive(Debug, Args)]
pub struct Set {
    /// Setting to change
    #[arg(value_enum, value_name = "KEY")]
    key: SettingKey,

    /// New value; see the key's help for its shape. Quote it if it has a space (`uart_plug`)
    #[arg(value_name = "VALUE")]
    value: Option<String>,

    /// `plug_vbus_at_boot on|auto`: the voltage limit of the switch at boot (default 5.5 V)
    #[arg(long, value_name = "VOLT", value_parser = power::parse_volt)]
    max_voltage: Option<f64>,

    /// `plug_vbus_at_boot auto`: cut above this current
    #[arg(long, value_name = "AMPERE", value_parser = power::parse_ampere)]
    trip: Option<f64>,

    /// `plug_vbus_at_boot auto`: leave the current unjudged this long after each switch-on, up to 1s
    #[arg(long, value_name = "DURATION", value_parser = power::parse_trip_delay, requires = "trip")]
    trip_delay: Option<std::time::Duration>,

    /// `meter_deadband`: the voltage part, instead of VALUE (needs `--current` too)
    #[arg(long, value_name = "VOLT", value_parser = parse_small_volt)]
    voltage: Option<f64>,

    /// `meter_deadband`: the current part, instead of VALUE (needs `--voltage` too)
    #[arg(long, value_name = "AMPERE", value_parser = parse_small_ampere)]
    current: Option<f64>,

    /// `uart_plug`: the back-feed guard, `on` (nothing on SBU is driven while the device has no power) or `off`
    #[arg(long, value_enum, value_name = "ON|OFF")]
    back_feed_guard: Option<Guard>,
}

#[derive(Debug, Subcommand)]
pub enum Settings {
    /// Show every setting
    Show,
    /// Change one setting; prints the value actually stored
    Set(Set),
    /// Every setting and the label back to defaults; factory data stays
    Reset,
}

pub fn run(ctx: &Context, command: Settings) -> anyhow::Result<ExitCode> {
    match command {
        Settings::Show => show(ctx),
        Settings::Set(args) => set(ctx, args),
        Settings::Reset => reset(ctx),
    }
}

/// Prints the write's device error's [`portwright_core::Error::fault_note`] before letting it propagate, so a flash
/// failure, a newer firmware's record or a too-big record read as a sentence, not just "Hardware fault 0x1".
fn checked<T>(ctx: &Context, result: portwright_core::Result<T>) -> portwright_core::Result<T> {
    if let Err(e) = &result
        && let Some(note) = e.fault_note()
    {
        ctx.explain(note);
    }
    result
}

// ---------------------------------------------------------------------------------------------------------------
// show

struct Values {
    plug_vbus_at_boot: VbusMode,
    button_action: ButtonAction,
    meter_window: Second,
    meter_deadband: MeterDeadband,
    uart_plug: UartConfig,
    plug_vbus_cut_current: Ampere,
    vio_at_boot: Volt,
    plug_vbus_reverse_margin: Volt,
}

fn show(ctx: &Context) -> anyhow::Result<ExitCode> {
    let v = super::with_dongle(ctx, async |dongle| {
        let s = dongle.device().settings();
        Ok(Values {
            plug_vbus_at_boot: s.plug_vbus_at_boot().await?,
            button_action: s.button_action().await?,
            meter_window: s.meter_window().await?,
            meter_deadband: s.meter_deadband().await?,
            uart_plug: s.uart_plug().await?,
            plug_vbus_cut_current: s.plug_vbus_cut_current().await?,
            vio_at_boot: s.vio_at_boot().await?,
            plug_vbus_reverse_margin: s.plug_vbus_reverse_margin().await?,
        })
    })?;
    Output::stdout(ctx).emit(&v)?;
    Ok(ExitCode::Success)
}

impl Render for Values {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let rows = [
            (
                "plug_vbus_at_boot",
                power::fmt_vbus_mode(&self.plug_vbus_at_boot),
            ),
            (
                "button_action",
                fmt_button_action(self.button_action).to_string(),
            ),
            ("meter_window", fmt_window(self.meter_window)),
            ("meter_deadband", fmt_deadband(&self.meter_deadband)),
            ("uart_plug", fmt_uart_plug(&self.uart_plug)),
            (
                "plug_vbus_cut_current",
                fmt_cut_current(self.plug_vbus_cut_current),
            ),
            ("vio_at_boot", fmt_vio(self.vio_at_boot)),
            (
                "plug_vbus_reverse_margin",
                fmt_reverse_margin(self.plug_vbus_reverse_margin),
            ),
        ];
        for (key, value) in rows {
            writeln!(out, "{:<26}{}", th.key(key), th.value(value))?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "plug_vbus_at_boot": power::mode_json(&self.plug_vbus_at_boot),
            "button_action": button_action_json(self.button_action),
            "meter_window": window_json(self.meter_window),
            "meter_deadband": deadband_json(&self.meter_deadband),
            "uart_plug": uart_plug_json(&self.uart_plug),
            "plug_vbus_cut_current": self.plug_vbus_cut_current.to_f64(),
            "vio_at_boot": self.vio_at_boot.to_f64(),
            "plug_vbus_reverse_margin": self.plug_vbus_reverse_margin.to_f64(),
        })
    }
}

/// The one setting `settings set` stored, as read back.
struct One<'a> {
    key: &'a str,
    text: String,
    json: serde_json::Value,
}

impl Render for One<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(out, "{}  {}", th.key(self.key), th.value(&self.text))
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ self.key: self.json })
    }
}

fn print_one(ctx: &Context, key: &str, text: &str, json: serde_json::Value) -> anyhow::Result<()> {
    Output::stdout(ctx).emit(&One {
        key,
        text: text.to_string(),
        json,
    })
}

// ---------------------------------------------------------------------------------------------------------------
// set

fn set(ctx: &Context, args: Set) -> anyhow::Result<ExitCode> {
    match args.key {
        SettingKey::PlugVbusAtBoot => set_plug_vbus_at_boot(ctx, &args),
        SettingKey::ButtonAction => set_button_action(ctx, &args),
        SettingKey::MeterWindow => set_meter_window(ctx, &args),
        SettingKey::MeterDeadband => set_meter_deadband(ctx, &args),
        SettingKey::UartPlug => set_uart_plug(ctx, &args),
        SettingKey::PlugVbusCutCurrent => set_plug_vbus_cut_current(ctx, &args),
        SettingKey::VioAtBoot => set_vio_at_boot(ctx, &args),
        SettingKey::PlugVbusReverseMargin => set_plug_vbus_reverse_margin(ctx, &args),
    }
}

fn set_plug_vbus_at_boot(ctx: &Context, args: &Set) -> anyhow::Result<ExitCode> {
    let value = args
        .value
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("plug_vbus_at_boot needs a value: off, on or auto"))?;
    let mode = match value {
        "off" => {
            if args.max_voltage.is_some() || args.trip.is_some() {
                anyhow::bail!("plug_vbus_at_boot off takes no --max-voltage or --trip");
            }
            VbusMode::ForceOff
        }
        "on" => {
            if args.trip.is_some() {
                anyhow::bail!(
                    "plug_vbus_at_boot on takes no --trip (use `auto --trip` for a current limit)"
                );
            }
            vbus::force_on(args.max_voltage.unwrap_or(vbus::DEFAULT_MAX_VOLTAGE_V))
        }
        "auto" => {
            let trip = args
                .trip
                .ok_or_else(|| anyhow::anyhow!("plug_vbus_at_boot auto needs --trip AMPERE"))?;
            vbus::auto_delayed(
                args.max_voltage.unwrap_or(vbus::DEFAULT_MAX_VOLTAGE_V),
                trip,
                args.trip_delay.unwrap_or_default(),
            )
        }
        other => anyhow::bail!("{other}: expected off, on or auto"),
    };
    let got = super::with_dongle(ctx, async |dongle| {
        let s = dongle.device().settings();
        checked(ctx, s.set_plug_vbus_at_boot(mode).await)?;
        s.plug_vbus_at_boot().await
    })?;
    print_one(
        ctx,
        "plug_vbus_at_boot",
        &power::fmt_vbus_mode(&got),
        power::mode_json(&got),
    )?;
    Ok(ExitCode::Success)
}

fn parse_button_action(s: &str) -> Result<ButtonAction, String> {
    match s {
        "off" => Ok(ButtonAction::Off),
        "toggle-vbus" => Ok(ButtonAction::ToggleVbus),
        "cycle-vbus" => Ok(ButtonAction::CycleVbus),
        "toggle-data" => Ok(ButtonAction::ToggleData),
        other => Err(format!(
            "{other}: expected off, toggle-vbus, cycle-vbus or toggle-data"
        )),
    }
}

pub(super) fn fmt_button_action(a: ButtonAction) -> &'static str {
    match a {
        ButtonAction::Off => "off",
        ButtonAction::ToggleVbus => "toggle-vbus",
        ButtonAction::CycleVbus => "cycle-vbus",
        ButtonAction::ToggleData => "toggle-data",
        ButtonAction::Unknown(_) => "unknown (newer firmware)",
    }
}

pub(super) fn button_action_json(a: ButtonAction) -> &'static str {
    match a {
        ButtonAction::Off => "off",
        ButtonAction::ToggleVbus => "toggle_vbus",
        ButtonAction::CycleVbus => "cycle_vbus",
        ButtonAction::ToggleData => "toggle_data",
        ButtonAction::Unknown(_) => "unknown",
    }
}

fn set_button_action(ctx: &Context, args: &Set) -> anyhow::Result<ExitCode> {
    let value = args.value.as_deref().ok_or_else(|| {
        anyhow::anyhow!("button_action needs a value: off, toggle-vbus, cycle-vbus or toggle-data")
    })?;
    let action = parse_button_action(value).map_err(anyhow::Error::msg)?;
    let got = super::with_dongle(ctx, async |dongle| {
        let s = dongle.device().settings();
        checked(ctx, s.set_button_action(action).await)?;
        s.button_action().await
    })?;
    print_one(
        ctx,
        "button_action",
        fmt_button_action(got),
        serde_json::json!(button_action_json(got)),
    )?;
    Ok(ExitCode::Success)
}

fn fmt_window(window: Second) -> String {
    humantime::format_duration(std::time::Duration::from_secs_f64(window.to_f64().max(0.0)))
        .to_string()
}

fn window_json(window: Second) -> serde_json::Value {
    serde_json::json!(window.to_f64())
}

fn set_meter_window(ctx: &Context, args: &Set) -> anyhow::Result<ExitCode> {
    let value = args.value.as_deref().ok_or_else(|| {
        anyhow::anyhow!("meter_window needs a duration, e.g. 10ms (0.8 ms..=14.3 ms)")
    })?;
    let duration = humantime::parse_duration(value).map_err(|e| anyhow::anyhow!("{value}: {e}"))?;
    if duration.is_zero() {
        anyhow::bail!("{value}: must be greater than zero");
    }
    let window = vbus::microseconds(duration.as_secs_f64());
    let got = super::with_dongle(ctx, async |dongle| {
        let s = dongle.device().settings();
        checked(ctx, s.set_meter_window(window).await)?;
        s.meter_window().await
    })?;
    print_one(ctx, "meter_window", &fmt_window(got), window_json(got))?;
    Ok(ExitCode::Success)
}

/// A volt or an ampere value with an optional milli prefix (`20mV`, `0.02V`, a bare number as the base unit).
fn parse_small_quantity(s: &str, unit: char) -> Result<f64, String> {
    let t = s.trim();
    let lower = t.to_ascii_lowercase();
    let milli_suffix = format!("m{}", unit.to_ascii_lowercase());
    let (digits, scale) = if let Some(n) = lower.strip_suffix(&milli_suffix) {
        (n, 1e-3)
    } else if let Some(n) = lower.strip_suffix(unit.to_ascii_lowercase()) {
        (n, 1.0)
    } else {
        (lower.as_str(), 1.0)
    };
    let value: f64 = digits
        .trim()
        .parse()
        .map_err(|_| format!("{s}: not a number"))?;
    if !value.is_finite() || value < 0.0 {
        return Err(format!("{s}: must be a non-negative number"));
    }
    Ok(value * scale)
}

pub(crate) fn parse_small_volt(s: &str) -> Result<f64, String> {
    parse_small_quantity(s, 'V')
}

pub(crate) fn parse_small_ampere(s: &str) -> Result<f64, String> {
    parse_small_quantity(s, 'A')
}

fn fmt_deadband(d: &MeterDeadband) -> String {
    format!(
        "{:.0} mV, {:.0} mA",
        d.voltage.to_f64() * 1000.0,
        d.current.to_f64() * 1000.0
    )
}

fn deadband_json(d: &MeterDeadband) -> serde_json::Value {
    serde_json::json!({
        "voltage_mv": d.voltage.to_f64() * 1000.0,
        "current_ma": d.current.to_f64() * 1000.0,
    })
}

fn set_meter_deadband(ctx: &Context, args: &Set) -> anyhow::Result<ExitCode> {
    let (voltage, current) = match (&args.value, args.voltage, args.current) {
        (Some(value), None, None) => {
            let (v, a) = value
                .split_once(',')
                .ok_or_else(|| anyhow::anyhow!("{value}: expected VOLT,AMPERE, e.g. 20mV,10mA"))?;
            (
                parse_small_volt(v).map_err(anyhow::Error::msg)?,
                parse_small_ampere(a).map_err(anyhow::Error::msg)?,
            )
        }
        (None, Some(v), Some(a)) => (v, a),
        (None, Some(_), None) | (None, None, Some(_)) => {
            anyhow::bail!("meter_deadband needs both --voltage and --current")
        }
        (None, None, None) => {
            anyhow::bail!("meter_deadband needs VALUE (VOLT,AMPERE) or --voltage and --current")
        }
        (Some(_), _, _) => {
            anyhow::bail!("meter_deadband: give VALUE or --voltage/--current, not both")
        }
    };
    let deadband = MeterDeadband {
        voltage: vbus::millivolts(voltage),
        current: vbus::milliamps(current),
    };
    let got = super::with_dongle(ctx, async |dongle| {
        let s = dongle.device().settings();
        checked(ctx, s.set_meter_deadband(deadband).await)?;
        s.meter_deadband().await
    })?;
    print_one(
        ctx,
        "meter_deadband",
        &fmt_deadband(&got),
        deadband_json(&got),
    )?;
    Ok(ExitCode::Success)
}

fn data_bits_digit(d: DataBits) -> char {
    match d {
        DataBits::Five => '5',
        DataBits::Six => '6',
        DataBits::Seven => '7',
        DataBits::Eight => '8',
        DataBits::Nine => '9',
        DataBits::Unknown(_) => '?',
    }
}

fn parity_letter(p: Parity) -> char {
    match p {
        Parity::None => 'N',
        Parity::Odd => 'O',
        Parity::Even => 'E',
        Parity::Unknown(_) => '?',
    }
}

fn stop_bits_digit(s: StopBits) -> char {
    match s {
        StopBits::Stop1 => '1',
        StopBits::Stop2 => '2',
    }
}

fn fmt_mode(m: UartMode) -> &'static str {
    match m {
        UartMode::Asynchronous => "async",
        UartMode::HardwareFlowControl => "rts/cts",
        UartMode::SoftwareFlowControl => "xon/xoff",
        UartMode::HighZ => "hi-z",
        UartMode::Test => "test",
        UartMode::Unknown(_) => "unknown",
    }
}

pub(super) fn fmt_framing(cfg: &UartConfig) -> String {
    format!(
        "{} {}{}{}",
        cfg.baud_rate.to_f64() as u64,
        data_bits_digit(cfg.data_bits),
        parity_letter(cfg.parity),
        stop_bits_digit(cfg.stop_bits),
    )
}

fn fmt_uart_plug(cfg: &UartConfig) -> String {
    let mut s = fmt_framing(cfg);
    s.push_str(&format!(
        "  ({}, {})",
        fmt_mode(cfg.mode),
        if cfg.prevent_back_feed {
            "back-feed guard on"
        } else {
            "back-feed guard off"
        }
    ));
    s
}

pub(super) fn uart_plug_json(cfg: &UartConfig) -> serde_json::Value {
    serde_json::json!({
        "baud": cfg.baud_rate.to_f64() as u64,
        "data_bits": data_bits_digit(cfg.data_bits).to_string(),
        "parity": parity_letter(cfg.parity).to_string(),
        "stop_bits": stop_bits_digit(cfg.stop_bits).to_string(),
        "mode": fmt_mode(cfg.mode),
        "prevent_back_feed": cfg.prevent_back_feed,
        "io_level_v": cfg.io_level.map(|v| v.to_f64()),
        "idle_chars": cfg.idle_chars,
    })
}

/// `"115200 8N1"` -> baud, data bits, parity, stop bits.
pub(super) fn parse_uart_value(value: &str) -> Result<(u32, DataBits, Parity, StopBits), String> {
    let (baud, f) = portwright_core::console::line::parse_line(value).map_err(|e| e.to_string())?;
    Ok((baud, f.data_bits, f.parity, f.stop_bits))
}

fn set_uart_plug(ctx: &Context, args: &Set) -> anyhow::Result<ExitCode> {
    let line = match args.value.as_deref() {
        Some(value) => Some(parse_uart_value(value).map_err(anyhow::Error::msg)?),
        None if args.back_feed_guard.is_some() => None,
        None => anyhow::bail!(
            "uart_plug needs a value: \"BAUD BITSPARITYSTOP\", e.g. \"115200 8N1\", or --back-feed-guard on|off"
        ),
    };
    let guard = args.back_feed_guard;
    let got = super::with_dongle(ctx, async |dongle| {
        let s = dongle.device().settings();
        let mut cfg = s.uart_plug().await?;
        if let Some((baud, data_bits, parity, stop_bits)) = line {
            cfg.baud_rate = Baud::new(Prefix::Unit, baud);
            cfg.data_bits = data_bits;
            cfg.parity = parity;
            cfg.stop_bits = stop_bits;
        }
        if let Some(g) = guard {
            cfg.prevent_back_feed = g == Guard::On;
        }
        checked(ctx, s.set_uart_plug(cfg).await)?;
        s.uart_plug().await
    })?;
    print_one(ctx, "uart_plug", &fmt_uart_plug(&got), uart_plug_json(&got))?;
    Ok(ExitCode::Success)
}

fn fmt_cut_current(a: Ampere) -> String {
    format!("{} A", a.to_f64())
}

fn set_plug_vbus_cut_current(ctx: &Context, args: &Set) -> anyhow::Result<ExitCode> {
    let value = args
        .value
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("plug_vbus_cut_current needs a current, e.g. 5A"))?;
    let amps = power::parse_ampere(value).map_err(anyhow::Error::msg)?;
    let current = vbus::milliamps(amps);
    let got = super::with_dongle(ctx, async |dongle| {
        let s = dongle.device().settings();
        checked(ctx, s.set_plug_vbus_cut_current(current).await)?;
        s.plug_vbus_cut_current().await
    })?;
    print_one(
        ctx,
        "plug_vbus_cut_current",
        &fmt_cut_current(got),
        serde_json::json!(got.to_f64()),
    )?;
    Ok(ExitCode::Success)
}

fn fmt_vio(level: Volt) -> String {
    let mv = (level.to_f64() * 1000.0).round();
    if mv == 0.0 {
        "off".to_owned()
    } else {
        format!("{} V", mv / 1000.0)
    }
}

/// `off` as `settings show` prints it, or a level as `pw vio set` takes it.
fn parse_vio(value: &str) -> Result<Volt, String> {
    if value == "off" {
        return Ok(Volt::milli(0));
    }
    let volts = parse_small_volt(value)?;
    Ok(vbus::millivolts(volts))
}

fn set_vio_at_boot(ctx: &Context, args: &Set) -> anyhow::Result<ExitCode> {
    let value = args
        .value
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("vio_at_boot needs a level, e.g. 1.8V, or off"))?;
    let level = parse_vio(value).map_err(anyhow::Error::msg)?;
    let got = super::with_dongle(ctx, async |dongle| {
        let s = dongle.device().settings();
        checked(ctx, s.set_vio_at_boot(level).await)?;
        s.vio_at_boot().await
    })?;
    print_one(
        ctx,
        "vio_at_boot",
        &fmt_vio(got),
        serde_json::json!(got.to_f64()),
    )?;
    Ok(ExitCode::Success)
}

fn fmt_reverse_margin(v: Volt) -> String {
    format!("{} V", v.to_f64())
}

fn set_plug_vbus_reverse_margin(ctx: &Context, args: &Set) -> anyhow::Result<ExitCode> {
    let value = args
        .value
        .as_deref()
        .ok_or_else(|| anyhow::anyhow!("plug_vbus_reverse_margin needs a voltage, e.g. 1V"))?;
    let volts = power::parse_volt(value).map_err(anyhow::Error::msg)?;
    let margin = vbus::millivolts(volts);
    let got = super::with_dongle(ctx, async |dongle| {
        let s = dongle.device().settings();
        checked(ctx, s.set_plug_vbus_reverse_margin(margin).await)?;
        s.plug_vbus_reverse_margin().await
    })?;
    print_one(
        ctx,
        "plug_vbus_reverse_margin",
        &fmt_reverse_margin(got),
        serde_json::json!(got.to_f64()),
    )?;
    Ok(ExitCode::Success)
}

// ---------------------------------------------------------------------------------------------------------------
// reset

fn reset(ctx: &Context) -> anyhow::Result<ExitCode> {
    ctx.note("resetting every setting and the label to defaults; factory data stays");
    super::with_dongle(ctx, async |dongle| {
        checked(ctx, dongle.device().settings().reset().await)
    })?;
    Output::stdout(ctx).emit(&Reset)?;
    Ok(ExitCode::Success)
}

/// `settings reset` went through.
struct Reset;

impl Render for Reset {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(out, "settings {}", th.ok("reset"))
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "reset": true })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Format;
    use crate::output::render;
    use portwright_core::mock::{MockDevice, MockDeviceExt as _};

    #[test]
    fn small_quantity_parses_plain_milli_and_base() {
        assert_eq!(parse_small_volt("20mV"), Ok(0.02));
        assert_eq!(parse_small_volt("0.02V"), Ok(0.02));
        assert_eq!(parse_small_volt("0.02"), Ok(0.02));
        assert_eq!(parse_small_ampere("10mA"), Ok(0.01));
        assert!(parse_small_volt("nope").is_err());
        assert!(parse_small_volt("-1mV").is_err());
    }

    #[test]
    fn vio_level_round_trips() {
        for (value, mv, shown) in [
            ("off", 0, "off"),
            ("0", 0, "off"),
            ("1.8", 1_800, "1.8 V"),
            ("1800mV", 1_800, "1.8 V"),
            ("3.3V", 3_300, "3.3 V"),
        ] {
            let level = parse_vio(value).unwrap();
            assert_eq!(level, Volt::milli(mv), "{value}");
            assert_eq!(fmt_vio(level), shown);
        }
        assert!(parse_vio("on").is_err());
    }

    #[test]
    fn button_action_round_trips() {
        for (s, a) in [
            ("off", ButtonAction::Off),
            ("toggle-vbus", ButtonAction::ToggleVbus),
            ("cycle-vbus", ButtonAction::CycleVbus),
            ("toggle-data", ButtonAction::ToggleData),
        ] {
            assert_eq!(parse_button_action(s), Ok(a));
            assert_eq!(fmt_button_action(a), s);
        }
        assert!(parse_button_action("nope").is_err());
    }

    #[test]
    fn uart_value_parses_baud_and_framing() {
        let (baud, data_bits, parity, stop_bits) = parse_uart_value("115200 8N1").unwrap();
        assert_eq!(baud, 115_200);
        assert!(matches!(data_bits, DataBits::Eight));
        assert!(matches!(parity, Parity::None));
        assert!(matches!(stop_bits, StopBits::Stop1));

        let (baud, data_bits, parity, stop_bits) = parse_uart_value("9600 7E2").unwrap();
        assert_eq!(baud, 9_600);
        assert!(matches!(data_bits, DataBits::Seven));
        assert!(matches!(parity, Parity::Even));
        assert!(matches!(stop_bits, StopBits::Stop2));

        assert!(parse_uart_value("115200").is_err(), "missing framing");
        assert!(parse_uart_value("115200 8N1 extra").is_err(), "extra token");
        assert!(parse_uart_value("115200 4N1").is_err(), "bad data bits");
    }

    #[test]
    fn set_and_reset_text_and_json() {
        let one = One {
            key: "button_action",
            text: fmt_button_action(ButtonAction::CycleVbus).to_string(),
            json: serde_json::json!(button_action_json(ButtonAction::CycleVbus)),
        };
        assert_eq!(render(Format::Text, &one), "button_action  cycle-vbus\n");
        assert_eq!(
            render(Format::Json, &one),
            "{\"button_action\":\"cycle_vbus\"}\n"
        );
        assert_eq!(render(Format::Text, &Reset), "settings reset\n");
        assert_eq!(render(Format::Json, &Reset), "{\"reset\":true}\n");
    }

    #[test]
    fn show_text_and_json() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let mock = MockDevice::start("cli/settings_show");
        let v = rt.block_on(async {
            let dongle = mock.open().await.unwrap();
            let s = dongle.device().settings();
            let v = Values {
                plug_vbus_at_boot: s.plug_vbus_at_boot().await.unwrap(),
                button_action: s.button_action().await.unwrap(),
                meter_window: s.meter_window().await.unwrap(),
                meter_deadband: s.meter_deadband().await.unwrap(),
                uart_plug: s.uart_plug().await.unwrap(),
                plug_vbus_cut_current: s.plug_vbus_cut_current().await.unwrap(),
                vio_at_boot: s.vio_at_boot().await.unwrap(),
                plug_vbus_reverse_margin: s.plug_vbus_reverse_margin().await.unwrap(),
            };
            dongle.close().await.unwrap();
            v
        });
        insta::assert_snapshot!(render(Format::Text, &v));
        insta::assert_snapshot!(render(Format::Json, &v));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn set_and_reset_through_the_mock() {
        let mock = MockDevice::start("cli/settings_set");
        let dongle = mock.open().await.unwrap();
        let s = dongle.device().settings();

        s.set_plug_vbus_at_boot(vbus::force_on(5.5)).await.unwrap();
        assert_eq!(
            s.plug_vbus_at_boot().await.unwrap(),
            VbusMode::ForceOn {
                max_voltage: Volt::milli(5_500)
            }
        );

        let delayed = vbus::auto_delayed(5.5, 0.3, std::time::Duration::from_millis(50));
        s.set_plug_vbus_at_boot(delayed.clone()).await.unwrap();
        assert_eq!(s.plug_vbus_at_boot().await.unwrap(), delayed);

        s.set_button_action(ButtonAction::CycleVbus).await.unwrap();
        assert_eq!(s.button_action().await.unwrap(), ButtonAction::CycleVbus);

        let window = Second::milli(humantime::parse_duration("20ms").unwrap().as_millis() as i32);
        s.set_meter_window(window).await.unwrap();
        assert_eq!(s.meter_window().await.unwrap(), window);

        let (baud, data_bits, parity, stop_bits) = parse_uart_value("9600 7E2").unwrap();
        let mut cfg = s.uart_plug().await.unwrap();
        cfg.baud_rate = Baud::new(Prefix::Unit, baud);
        cfg.data_bits = data_bits;
        cfg.parity = parity;
        cfg.stop_bits = stop_bits;
        s.set_uart_plug(cfg).await.unwrap();
        let got = s.uart_plug().await.unwrap();
        assert_eq!(got.baud_rate, Baud::new(Prefix::Unit, 9_600u32));
        assert!(matches!(got.data_bits, DataBits::Seven));

        s.set_plug_vbus_cut_current(Ampere::milli(4_200))
            .await
            .unwrap();
        let cut = s.plug_vbus_cut_current().await.unwrap();
        assert_eq!(fmt_cut_current(cut), "4.2 A");
        let e = s.set_plug_vbus_cut_current(Ampere::milli(3_300)).await;
        let e = e.unwrap_err().to_string();
        assert!(e.contains("cut current must be 3.6 A to 6 A"), "{e}");

        s.set_vio_at_boot(Volt::milli(1_800)).await.unwrap();
        assert_eq!(fmt_vio(s.vio_at_boot().await.unwrap()), "1.8 V");
        let e = s.set_vio_at_boot(Volt::milli(5_000)).await;
        let e = e.unwrap_err().to_string();
        assert!(e.contains("VIO must be 1.2-3.3 V"), "{e}");

        s.set_plug_vbus_reverse_margin(Volt::milli(1_500))
            .await
            .unwrap();
        let margin = s.plug_vbus_reverse_margin().await.unwrap();
        assert_eq!(fmt_reverse_margin(margin), "1.5 V");

        s.reset().await.unwrap();
        assert_eq!(fmt_vio(s.vio_at_boot().await.unwrap()), "off");
        assert_eq!(s.plug_vbus_at_boot().await.unwrap(), VbusMode::ForceOff);
        assert_eq!(s.button_action().await.unwrap(), ButtonAction::Off);
        let margin = s.plug_vbus_reverse_margin().await.unwrap();
        assert_eq!(fmt_reverse_margin(margin), "1 V");

        dongle.close().await.unwrap();
    }
}
