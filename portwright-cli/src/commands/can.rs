//! `portwright can` - the CAN ports of `can[]` (CLI-41): the plug's SBU lines (`can[0]`) and the header (`can[1]`, H0
//! TX / H3 RX). `can open` sets a port up and leaves it running, `can dump` and `can send` use it in the syntax of
//! `candump -L` and `cansend`, `can close` gives the pins back. The frames and the bit rates are `portwright_core::can`.

use std::io::{self, Write};
use std::time::Duration;

use clap::{Args, Subcommand, ValueEnum};
use clap_complete::engine::ArgValueCandidates;
use portwright_core::can::{
    self, BitRate, CanConfig, ErrorState, Filter, FrameKind, FrameOwned, Mode, Percent, PortState,
    Rate, Received, RxEvent, Setup, frame_text,
};
use portwright_core::levels::Side;
use portwright_core::{Dongle, names};
use ww_si::{Overflow, Prefix, Rounding};

use super::uart::{parse_duration, port_name, stop_on};
use crate::cli::Format;
use crate::completion;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render, Spinner};
use crate::theme::Theme;

/// Frames from which `can send` shows a count.
const COUNTED_FROM: u64 = 100;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Port {
    /// The plug SBU lines: SBU1 receives, SBU2 sends, whatever the cable orientation
    Plug,
    /// Header H0 (sends, 3.3 V) and H3 (receives)
    Header,
}

impl From<Port> for Side {
    fn from(p: Port) -> Side {
        match p {
            Port::Plug => Side::Plug,
            Port::Header => Side::Header,
        }
    }
}

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum ModeArg {
    /// Receive, acknowledge and send
    Normal,
    /// Receive only: nothing is driven, not even the acknowledge
    ListenOnly,
    /// Sent frames come back inside the dongle; the pins are not used
    InternalLoopback,
    /// Sent frames go out on the bus and come back, acknowledged or not
    ExternalLoopback,
}

impl From<ModeArg> for Mode {
    fn from(m: ModeArg) -> Mode {
        match m {
            ModeArg::Normal => Mode::Normal,
            ModeArg::ListenOnly => Mode::ListenOnly,
            ModeArg::InternalLoopback => Mode::InternalLoopback,
            ModeArg::ExternalLoopback => Mode::ExternalLoopback,
        }
    }
}

#[derive(Debug, Args)]
pub struct Open {
    /// Which port
    #[arg(long, value_enum, default_value = "plug")]
    port: Port,
    /// Bit rate; with CAN FD the one of the arbitration phase
    #[arg(long, value_name = "RATE", default_value = "500k", value_parser = rate, add = ArgValueCandidates::new(completion::can_bitrates))]
    bitrate: u32,
    /// CAN FD with this data bit rate: up to 8M on the plug, 3M on the header; without it classic CAN only
    #[arg(long, value_name = "RATE", value_parser = rate, add = ArgValueCandidates::new(completion::can_data_rates))]
    fd: Option<u32>,
    /// Where a bit is sampled, in percent of it
    #[arg(long, value_name = "PERCENT", default_value = "80", value_parser = sample_point)]
    sample_point: u16,
    /// Where a bit of the data phase is sampled, in percent of it
    #[arg(long, value_name = "PERCENT", default_value = "80", value_parser = sample_point, requires = "fd")]
    data_sample_point: u16,
    /// What the port may do
    #[arg(long, value_enum, default_value = "normal")]
    mode: ModeArg,
    /// Receive only these IDs, in hex: `123`, `120:7F0` (ID and mask) or `100-1FF`; repeatable; none: every frame
    #[arg(long = "filter", value_name = "FILTER", value_parser = filter)]
    filters: Vec<Filter>,
    /// Send each frame once, without a second try when it fails
    #[arg(long)]
    one_shot: bool,
    /// After bus-off, go back on the bus after this long, or `manual`: stay off until `pw can recover`
    #[arg(long, value_name = "DURATION", default_value = "100ms", value_parser = recovery)]
    recovery: Recovery,
}

/// `--recovery`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Recovery {
    After(Duration),
    Manual,
}

#[derive(Debug, Args)]
pub struct Dump {
    /// Which port; needed only when both are open
    #[arg(long, value_enum)]
    port: Option<Port>,
    /// End after this many frames
    #[arg(short = 'n', long, value_name = "FRAMES", value_parser = clap::value_parser!(u64).range(1..))]
    count: Option<u64>,
    /// End after this long
    #[arg(long = "for", value_name = "DURATION", value_parser = parse_duration)]
    for_: Option<Duration>,
}

#[derive(Debug, Args)]
pub struct Send {
    /// Frames as `cansend` takes them: `123#DEADBEEF`, `1F334455#11` (extended ID), `123#R` (remote), `123##1DEADBEEF`
    /// (CAN FD, flag 1: data bit rate)
    #[arg(required = true, value_name = "FRAME", value_parser = frame)]
    frames: Vec<FrameOwned>,
    /// Which port; needed only when both are open
    #[arg(long, value_enum)]
    port: Option<Port>,
    /// Send the frames this many times
    #[arg(long, value_name = "TIMES", default_value_t = 1, value_parser = clap::value_parser!(u64).range(1..))]
    repeat: u64,
    /// Pause between two frames
    #[arg(long, value_name = "DURATION", default_value = "0s", value_parser = parse_duration)]
    interval: Duration,
    /// Give up when no frame got through for this long (exit 5); the frames still waiting are dropped
    #[arg(long, value_name = "DURATION", default_value = "1s", value_parser = parse_duration)]
    timeout: Duration,
}

#[derive(Debug, Args)]
pub struct OnePort {
    /// Which port; needed only when both are open
    #[arg(long, value_enum)]
    port: Option<Port>,
}

#[derive(Debug, Args)]
pub struct Ports {
    /// Which port; both when omitted
    #[arg(long, value_enum)]
    port: Option<Port>,
}

/// `pw can` (CLI-41).
#[derive(Debug, Subcommand)]
pub enum Can {
    /// Set a CAN port up and leave it running, print the bit rates and sample points it really uses
    ///
    /// The port keeps receiving and acknowledging after `pw` exits, until `pw can close` or a reset of the dongle. The
    /// lines carry logic levels: a real bus (CANH, CANL) needs a transceiver. The plug needs a target with power and
    /// VIO on, the header VIO of at least 3 V. Bit rates whose timing leaves too little room for the clocks of two
    /// nodes are refused.
    #[command(after_help = "Examples:
  pw can open --bitrate 500k
  pw can open --port header --bitrate 1M --fd 2M
  pw can open --mode listen-only --filter 120:7F0 --filter 200-2FF")]
    Open(Open),

    /// Print received frames as `candump -L` does, until Ctrl-C, `--count` or `--for`
    ///
    /// The time is the dongle's, in seconds since it started. `can0` is the plug, `can1` the header. Frames the dongle
    /// could not keep are counted on stderr, and in `jsonl` as a record of their own.
    #[command(after_help = "Examples:
  pw can dump
  pw can dump --count 10 --format jsonl
  pw can dump --for 5s > bus.log")]
    Dump(Dump),

    /// Send frames and wait until another node acknowledged them
    #[command(after_help = "Examples:
  pw can send 321#0102030405060708
  pw can send 123##1DEADBEEF
  pw can send 100#00 101#01 --repeat 50 --interval 10ms")]
    Send(Send),

    /// The mode, bit rates, error state and error counters of the ports
    #[command(after_help = "Examples:
  pw can status
  pw can status --port header --format json")]
    Status(Ports),

    /// Go back on the bus after bus-off now, without waiting for `--recovery`
    #[command(after_help = "Examples:
  pw can recover")]
    Recover(OnePort),

    /// Take the ports off the bus and give their pins back
    #[command(after_help = "Examples:
  pw can close
  pw can close --port plug")]
    Close(Ports),
}

fn rate(s: &str) -> Result<u32, String> {
    can::parse_rate(s).map_err(|e| e.to_string())
}

fn sample_point(s: &str) -> Result<u16, String> {
    can::parse_sample_point(s).map_err(|e| e.to_string())
}

fn filter(s: &str) -> Result<Filter, String> {
    can::parse_filter(s).map_err(|e| e.to_string())
}

fn frame(s: &str) -> Result<FrameOwned, String> {
    frame_text::parse(s).map_err(|e| e.to_string())
}

fn recovery(s: &str) -> Result<Recovery, String> {
    if s == "manual" {
        return Ok(Recovery::Manual);
    }
    parse_duration(s)
        .map(Recovery::After)
        .map_err(|e| format!("{e} (or `manual`)"))
}

pub fn run(ctx: &Context, command: Can) -> anyhow::Result<ExitCode> {
    match command {
        Can::Open(args) => open(ctx, args),
        Can::Dump(args) => dump(ctx, args),
        Can::Send(args) => send(ctx, args),
        Can::Status(args) => {
            let state = super::with_dongle(ctx, async |d| ports(d, args.port).await)?;
            Output::stdout(ctx).emit(&state)?;
            Ok(ExitCode::Success)
        }
        Can::Recover(args) => {
            let state = with_port(ctx, args.port, async |dongle, side, _| {
                dongle.can(side).recover().await?;
                Ok(ports_of(dongle, &[side]).await?)
            })?;
            Output::stdout(ctx).emit(&state)?;
            Ok(ExitCode::Success)
        }
        Can::Close(args) => {
            let state = super::with_dongle(ctx, async |dongle| {
                for side in sides(args.port) {
                    dongle.can(side).disable().await?;
                }
                ports(dongle, args.port).await
            })?;
            Output::stdout(ctx).emit(&state)?;
            Ok(ExitCode::Success)
        }
    }
}

fn sides(port: Option<Port>) -> Vec<Side> {
    match port {
        Some(p) => vec![p.into()],
        None => vec![Side::Plug, Side::Header],
    }
}

async fn ports(dongle: &Dongle, port: Option<Port>) -> portwright_core::Result<PortStates> {
    ports_of(dongle, &sides(port)).await
}

async fn ports_of(dongle: &Dongle, sides: &[Side]) -> portwright_core::Result<PortStates> {
    let mut states = Vec::with_capacity(sides.len());
    for &side in sides {
        states.push((side, dongle.can(side).state().await?));
    }
    Ok(PortStates(states))
}

/// Runs `f` on the port asked for, or on the one that is open, with its configuration.
fn with_port<T>(
    ctx: &Context,
    port: Option<Port>,
    f: impl AsyncFnOnce(&Dongle, Side, &CanConfig) -> anyhow::Result<T>,
) -> anyhow::Result<T> {
    let selector = super::selector(ctx)?;
    super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let result = match open_port(&dongle, port).await {
            Ok((side, config)) => f(&dongle, side, &config).await,
            Err(e) => Err(e),
        };
        dongle.close().await?;
        result
    })
}

/// The port to work on: it must be open.
async fn open_port(dongle: &Dongle, port: Option<Port>) -> anyhow::Result<(Side, CanConfig)> {
    let mut open = Vec::new();
    for side in sides(port) {
        let config = dongle.can(side).config().await?;
        if config.mode != Mode::Off {
            open.push((side, config));
        }
    }
    let mut open = open.into_iter();
    match (open.next(), open.next()) {
        (Some(one), None) => Ok(one),
        (Some(_), Some(_)) => {
            anyhow::bail!("both CAN ports are open: give `--port plug` or `--port header`")
        }
        (None, _) => match port {
            Some(p) => {
                let name = port_name(p.into());
                anyhow::bail!("the {name} CAN port is closed: `pw can open --port {name}` opens it")
            }
            None => anyhow::bail!("no CAN port is open: `pw can open` opens one"),
        },
    }
}

fn setup(args: &Open) -> Setup {
    let mut setup = match args.fd {
        Some(data_rate) => Setup::fd(args.bitrate, data_rate),
        None => Setup::classic(args.bitrate),
    };
    setup.sample_point = args.sample_point;
    if let Some((_, sample_point)) = &mut setup.data {
        *sample_point = args.data_sample_point;
    }
    setup.mode = args.mode.into();
    setup.one_shot = args.one_shot;
    setup.recovery = match args.recovery {
        Recovery::After(d) => Some(d),
        Recovery::Manual => None,
    };
    setup
}

fn open(ctx: &Context, args: Open) -> anyhow::Result<ExitCode> {
    let side = Side::from(args.port);
    let config = setup(&args).to_config();
    let filters = can::filter_config(args.filters)?;
    let state = super::with_dongle(ctx, async |dongle| {
        let port = dongle.can(side);
        // off first: no frame the filters reject comes through
        port.disable().await?;
        port.set_filters(filters).await?;
        port.configure(config).await?;
        ports_of(dongle, &[side]).await
    })?;
    Output::stdout(ctx).emit(&state)?;
    Ok(ExitCode::Success)
}

fn dump(ctx: &Context, args: Dump) -> anyhow::Result<ExitCode> {
    if ctx.format == Format::Json {
        anyhow::bail!("`can dump` streams data: use `--format text` or `--format jsonl`");
    }
    with_port(ctx, args.port, async |dongle, side, _| {
        let mut rx = dongle.can(side).rx().await?;
        let spinner = Spinner::counting(ctx, format!("{} CAN", port_name(side)), "frames");
        let mut out = Output::stdout(ctx).with_spinner(&spinner);
        let stop = stop_on(args.for_);
        tokio::pin!(stop);
        let mut left = args.count.unwrap_or(u64::MAX);
        while left > 0 {
            let event = tokio::select! {
                event = rx.recv() => event?,
                () = &mut stop => break,
            };
            match event {
                RxEvent::Frame(frame) => {
                    out.record(&DumpLine { side, frame })?;
                    left -= 1;
                }
                RxEvent::Lost(frames) => {
                    if ctx.format == Format::Jsonl {
                        out.record(&Lost { side, frames })?;
                    }
                    spinner.suspend(|| ctx.warn_loss(format!("{frames} frames lost here")));
                }
            }
        }
        rx.close().await?;
        Ok(ExitCode::Success)
    })
}

fn send(ctx: &Context, args: Send) -> anyhow::Result<ExitCode> {
    let sent = with_port(ctx, args.port, async |dongle, side, config| {
        for frame in &args.frames {
            can::check_frame(frame, config).map_err(|why| {
                anyhow::anyhow!("{} is not sent: {why}", frame_text::display(frame))
            })?;
        }
        send_frames(ctx, dongle, side, &args).await
    })?;
    Output::stdout(ctx).emit(&sent)?;
    Ok(if sent.is_timeout {
        ExitCode::Timeout
    } else if sent.unsent > 0 {
        ExitCode::Failure
    } else {
        ExitCode::Success
    })
}

async fn send_frames(
    ctx: &Context,
    dongle: &Dongle,
    side: Side,
    args: &Send,
) -> anyhow::Result<Sent> {
    let port = dongle.can(side);
    let total = args.repeat.saturating_mul(args.frames.len() as u64);
    // reading clears the error of an earlier frame
    port.protocol_status().await?;
    let mut tx = port.tx().await?;
    let spinner = (total >= COUNTED_FROM || !args.interval.is_zero())
        .then(|| Spinner::new(ctx, format!("sending {total} frames")));
    let mut queued = 0;
    'all: for _ in 0..args.repeat {
        for frame in &args.frames {
            if queued > 0 && !args.interval.is_zero() {
                tokio::time::sleep(args.interval).await;
            }
            if !tx.send_within(frame.clone(), args.timeout).await? {
                break 'all;
            }
            queued += 1;
            if let Some(spinner) = &spinner {
                spinner.set_message(format!("sending, {queued} of {total} frames"));
            }
        }
    }
    let is_done = tx.flush_within(args.timeout).await?;
    if !is_done {
        port.tx_abort().await?;
        // their answers come at once
        tx.flush_within(args.timeout).await?;
    }
    let sent = tx.sent();
    let unsent = total - sent.acknowledged - sent.unknown;
    if sent.unknown > 0 {
        ctx.warn_loss(format!(
            "{} frames without an answer whether they were sent",
            sent.unknown
        ));
    }
    tx.close().await?;
    let state = port.state().await?;
    let error = match (&state.silenced, state.status.last_error) {
        _ if unsent == 0 => None,
        (Some(why), _) => Some(why.to_string()),
        (None, Some(e)) => Some(names::can_error(e).to_owned()),
        (None, None) if state.status.state == ErrorState::BusOff => {
            Some(names::can_error_state(ErrorState::BusOff).to_owned())
        }
        (None, None) => None,
    };
    Ok(Sent {
        side,
        sent: sent.acknowledged,
        unsent,
        is_timeout: !is_done,
        error,
    })
}

/// What `can send` did.
struct Sent {
    side: Side,
    sent: u64,
    unsent: u64,
    /// The bus stood still for `--timeout`.
    is_timeout: bool,
    /// Why frames did not get through.
    error: Option<String>,
}

impl Render for Sent {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let s = if self.sent == 1 { "" } else { "s" };
        write!(
            out,
            "{} frame{s} sent on {}",
            th.value(self.sent),
            can::interface(self.side)
        )?;
        if self.unsent > 0 {
            write!(out, ", {}", th.bad(format!("{} not sent", self.unsent)))?;
        }
        match &self.error {
            Some(e) => writeln!(out, ": {}", th.bad(e)),
            None => writeln!(out),
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "port": port_name(self.side),
            "sent": self.sent,
            "unsent": self.unsent,
            "error": self.error,
        })
    }
}

/// One line of `can dump`.
struct DumpLine {
    side: Side,
    frame: Received,
}

impl Render for DumpLine {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let t = self.frame.t_us.unwrap_or(0);
        let time = format!("({}.{:06})", t / 1_000_000, t % 1_000_000);
        writeln!(
            out,
            "{} {} {}",
            th.dim(time),
            can::interface(self.side),
            th.value(frame_text::display(&self.frame.frame))
        )
    }

    fn json(&self) -> serde_json::Value {
        let frame = &self.frame.frame;
        let data: String = frame.data.iter().map(|b| format!("{b:02x}")).collect();
        let mut json = serde_json::json!({
            "t_us": self.frame.t_us,
            "port": port_name(self.side),
            "id": frame.id.raw(),
            "extended": frame.id.is_extended(),
            "data": data,
        });
        match frame.kind {
            FrameKind::Fd { brs, esi } => {
                json["fd"] = true.into();
                json["brs"] = brs.into();
                json["esi"] = esi.into();
            }
            FrameKind::Remote { .. } => json["remote"] = true.into(),
            _ => {}
        }
        json
    }
}

/// Frames the dongle could not keep, at their place between the others.
struct Lost {
    side: Side,
    frames: u64,
}

impl Render for Lost {
    fn text(&self, _out: &mut dyn Write, _th: &Theme) -> io::Result<()> {
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "port": port_name(self.side), "lost": self.frames })
    }
}

/// The ports as they run.
struct PortStates(Vec<(Side, PortState)>);

fn rate_text(rate: Option<Rate>) -> String {
    match rate {
        Some(r) => format!(
            "{}, sampled at {}",
            BitRate(r.bit_rate),
            Percent(r.sample_point)
        ),
        None => "unknown".to_owned(),
    }
}

/// How long after a bus-off the port goes back, in ms.
fn recovery_ms(config: &CanConfig) -> Option<u64> {
    config
        .bus_off_recovery
        .and_then(|t| t.to_in(Prefix::Milli, Rounding::Truncate, Overflow::Checked))
}

impl PortStates {
    fn rows(state: &PortState, th: &Theme, out: &mut dyn Write) -> io::Result<()> {
        let config = &state.config;
        let mut row = |key: &str, value: &dyn std::fmt::Display| {
            writeln!(out, "  {} {value}", th.key(format!("{key:<8}")))
        };
        row("rate", &rate_text(Rate::of(&config.nominal)))?;
        if let Some(fd) = &config.fd {
            row("data", &rate_text(Rate::of(&fd.data)))?;
        }
        let status = &state.status;
        let name = names::can_error_state(status.state);
        let name = match status.state {
            ErrorState::Active => th.ok(name),
            ErrorState::BusOff => th.bad(name),
            _ => th.warn(name),
        };
        let counters = format!(
            "{name}, transmit errors {}, receive errors {}",
            status.tec, status.rec
        );
        row("bus", &counters)?;
        if let Some(e) = status.last_error.or(status.last_data_error) {
            row("last", &th.warn(names::can_error(e)))?;
        }
        if config.options.one_shot {
            row("send", &"each frame once")?;
        }
        match recovery_ms(config) {
            Some(ms) => row("bus-off", &format!("back on the bus after {ms} ms")),
            None => row("bus-off", &"stays off the bus until `pw can recover`"),
        }
    }
}

impl Render for PortStates {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        for (side, state) in &self.0 {
            let mode = names::can_mode(state.config.mode);
            let name = format!("{} ({})", port_name(*side), can::interface(*side));
            if !state.is_open() {
                writeln!(out, "{} {}", th.heading(name), th.dim(mode))?;
                continue;
            }
            write!(out, "{} {}", th.heading(name), th.value(mode))?;
            match &state.silenced {
                Some(why) => writeln!(out, ", {}", th.bad(format!("not sending: {why}")))?,
                None => writeln!(out)?,
            }
            PortStates::rows(state, th, out)?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        let ports: Vec<_> = self
            .0
            .iter()
            .map(|(side, state)| port_json(*side, state))
            .collect();
        serde_json::json!({ "ports": ports })
    }
}

fn port_json(side: Side, state: &PortState) -> serde_json::Value {
    let config = &state.config;
    let mut json = serde_json::json!({
        "port": port_name(side),
        "interface": can::interface(side),
        "mode": names::can_mode(config.mode),
    });
    if !state.is_open() {
        return json;
    }
    let percent = |rate: Rate| f64::from(rate.sample_point) / 10.0;
    let nominal = Rate::of(&config.nominal);
    let data = config.fd.as_ref().and_then(|fd| Rate::of(&fd.data));
    json["bitrate"] = nominal.map(|r| r.bit_rate).into();
    json["sample_point_percent"] = nominal.map(percent).into();
    json["data_bitrate"] = data.map(|r| r.bit_rate).into();
    json["data_sample_point_percent"] = data.map(percent).into();
    json["one_shot"] = config.options.one_shot.into();
    json["recovery_ms"] = recovery_ms(config).into();
    json["state"] = names::can_error_state(state.status.state).into();
    json["tec"] = state.status.tec.into();
    json["rec"] = state.status.rec.into();
    json["last_error"] = state
        .status
        .last_error
        .or(state.status.last_data_error)
        .map(names::can_error)
        .into();
    json["silenced"] = state.silenced.as_ref().map(ToString::to_string).into();
    json
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::render;
    use portwright_core::FirmwareVariant;
    use portwright_core::mock::{MockDevice, MockDeviceExt as _, MockState};

    #[test]
    fn recoveries() {
        assert_eq!(recovery("manual"), Ok(Recovery::Manual));
        assert_eq!(
            recovery("50ms"),
            Ok(Recovery::After(Duration::from_millis(50)))
        );
        assert!(recovery("soon").is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn states_name_the_sample_points_in_use() {
        let mock = MockDevice::start_with(
            "cli/can_states",
            MockState {
                firmware_variant: FirmwareVariant::Lab,
                ..MockState::default()
            },
        );
        let dongle = mock.open().await.unwrap();
        let mut asked = Setup::fd(1_000_000, 5_000_000);
        asked.mode = Mode::InternalLoopback;
        asked.recovery = None;
        dongle
            .can(Side::Plug)
            .configure(asked.to_config())
            .await
            .unwrap();
        let states = ports(&dongle, None).await.unwrap();
        insta::assert_snapshot!(render(Format::Text, &states), @"
        plug (can0) internal-loopback
          rate     1 Mbit/s, sampled at 80 %
          data     5 Mbit/s, sampled at 75 %
          bus      active, transmit errors 0, receive errors 0
          bus-off  stays off the bus until `pw can recover`
        header (can1) closed
        ");
        insta::assert_snapshot!(render(Format::Json, &states), @r#"{"ports":[{"bitrate":1000000,"data_bitrate":5000000,"data_sample_point_percent":75.0,"interface":"can0","last_error":null,"mode":"internal-loopback","one_shot":false,"port":"plug","rec":0,"recovery_ms":null,"sample_point_percent":80.0,"silenced":null,"state":"active","tec":0},{"interface":"can1","mode":"closed","port":"header"}]}"#);
    }

    #[test]
    fn dump_lines_are_candump_lines() {
        let line = |frame| DumpLine {
            side: Side::Header,
            frame: Received {
                t_us: Some(12_000_345),
                frame: frame_text::parse(frame).unwrap(),
                filter: None,
            },
        };
        insta::assert_snapshot!(render(Format::Text, &line("123#DEADBEEF")), @"(12.000345) can1 123#DEADBEEF");
        insta::assert_snapshot!(render(Format::Json, &line("18FF0001##1AABB")), @r#"{"brs":true,"data":"aabb","esi":false,"extended":true,"fd":true,"id":419364865,"port":"header","t_us":12000345}"#);
        insta::assert_snapshot!(render(Format::Json, &line("123#R")), @r#"{"data":"","extended":false,"id":291,"port":"header","remote":true,"t_us":12000345}"#);
    }
}
