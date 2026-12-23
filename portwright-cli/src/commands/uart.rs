//! `portwright uart` - the UARTs of `uart[]` (CLI-20): the plug UART on SBU (`uart[0]`) and the header UART
//! (`uart[1]`, H1 TX / H2 RX). `uart open` is a terminal that also works in pipes, `uart monitor` listens on
//! both SBU lines, `uart break` holds TX low, `uart configure` sets the line. The bridging is
//! `portwright_core::console`.

use std::io::{self, Write};
use std::time::Duration;

use clap::{Args, Subcommand, ValueEnum};
use clap_complete::engine::ArgValueCandidates;
use portwright_core::console::expect::{ExpectOptions, ExpectOutcome, Pattern};
use portwright_core::console::line::parse_framing;
use portwright_core::console::{self, ConsoleOptions, End, RxErrors};
use portwright_core::levels::Side;
use portwright_core::{Dongle, target};
use ww_si::{Baud, Prefix};
use ww_uart::{Mode, MonitorConfig, UartConfig};

use super::settings::{fmt_framing, parse_uart_value, uart_plug_json};
use crate::completion;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;

#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Port {
    /// Header H1 TX, H2 RX
    Header,
    /// The plug SBU lines (SBU1 / SBU2, TX and RX follow the cable orientation)
    Plug,
}

impl From<Port> for Side {
    fn from(p: Port) -> Side {
        match p {
            Port::Header => Side::Header,
            Port::Plug => Side::Plug,
        }
    }
}

#[derive(Debug, Args)]
pub struct Configure {
    /// Baud rate; the dongle sets the nearest its divider can do and says which
    #[arg(value_name = "BAUD", add = ArgValueCandidates::new(completion::bauds))]
    baud: u32,
    /// Data bits, parity, stop bits, e.g. `8N1` or `7E2`
    #[arg(value_name = "FRAMING", default_value = "8N1", add = ArgValueCandidates::new(completion::framings))]
    framing: String,
    /// Which UART
    #[arg(long, value_enum, default_value = "header")]
    port: Port,
}

/// What a line end typed or piped in becomes on TX.
#[derive(Debug, Clone, Copy, ValueEnum)]
pub enum Eol {
    /// `\n`, as read
    Lf,
    /// `\r`
    Cr,
    /// `\r\n`
    Crlf,
}

impl From<Eol> for console::Eol {
    fn from(e: Eol) -> Self {
        match e {
            Eol::Lf => console::Eol::Lf,
            Eol::Cr => console::Eol::Cr,
            Eol::Crlf => console::Eol::CrLf,
        }
    }
}

#[derive(Debug, Args)]
pub(crate) struct Line {
    /// Baud rate; the plug UART takes `settings.uart_plug` when omitted, the header 115200
    #[arg(long, value_name = "BAUD", add = ArgValueCandidates::new(completion::bauds))]
    baud: Option<u32>,
    /// Data bits, parity, stop bits, e.g. `8N1` or `7E2`; the plug UART takes `settings.uart_plug` when omitted
    #[arg(long, value_name = "FRAMING", add = ArgValueCandidates::new(completion::framings))]
    framing: Option<String>,
}

#[derive(Debug, Args)]
pub struct Open {
    /// Which UART
    #[arg(long, value_enum, default_value = "plug")]
    port: Port,
    #[command(flatten)]
    line: Line,
    /// Plug: drive SBU while the device has no VBUS from the dongle (it has its own supply)
    #[arg(long)]
    allow_back_feed: bool,
    /// End once the received bytes contain this text (a prompt, `OK`)
    #[arg(long, value_name = "TEXT")]
    until: Option<String>,
    /// After stdin ends, how long the line must stay quiet before `pw` exits (without `--until`)
    #[arg(long, value_name = "DURATION", default_value = "500ms", value_parser = parse_duration)]
    linger: Duration,
    /// What a line end of stdin becomes on TX
    #[arg(long, value_enum, default_value = "lf")]
    eol: Eol,
}

#[derive(Debug, Args)]
pub struct Expect {
    /// Text a received line must contain (a regular expression with `--regex`)
    #[arg(value_name = "PATTERN")]
    pattern: String,
    /// Read PATTERN and `--fail-on` as regular expressions (Rust `regex` syntax) instead of plain text
    #[arg(long)]
    regex: bool,
    /// Fail (exit 1) when a line contains this first; repeatable
    #[arg(long, value_name = "PATTERN")]
    fail_on: Vec<String>,
    /// Give up after this long without a match (exit 5)
    #[arg(long, value_name = "DURATION", default_value = "30s", value_parser = parse_duration)]
    timeout: Duration,
    /// Write everything received to this file as it came
    #[arg(long, value_name = "FILE")]
    log: Option<std::path::PathBuf>,
    /// Which UART
    #[arg(long, value_enum, default_value = "plug")]
    port: Port,
    #[command(flatten)]
    line: Line,
    /// Plug: drive SBU while the device has no VBUS from the dongle (it has its own supply)
    #[arg(long)]
    allow_back_feed: bool,
    /// Once the UART listens, cycle VBUS (off for this long, 500 ms without a value), so the boot log is not missed
    #[arg(long, value_name = "OFF", num_args = 0..=1, default_missing_value = "500ms", value_parser = parse_duration)]
    power_cycle: Option<Duration>,
}

#[derive(Debug, Args)]
pub struct Pty {
    /// Which UART
    #[arg(long, value_enum, default_value = "plug")]
    port: Port,
    #[command(flatten)]
    line: Line,
    /// Plug: drive SBU while the device has no VBUS from the dongle (it has its own supply)
    #[arg(long)]
    allow_back_feed: bool,
    /// Also make the pty reachable at this path (a symbolic link, removed at the end)
    #[arg(long, value_name = "PATH")]
    link: Option<std::path::PathBuf>,
    /// End after this long
    #[arg(long = "for", value_name = "DURATION", value_parser = parse_duration)]
    for_: Option<Duration>,
}

#[derive(Debug, Args)]
pub struct Monitor {
    #[command(flatten)]
    line: Line,
    /// End after the first text line that contains this
    #[arg(long, value_name = "TEXT")]
    until: Option<String>,
    /// End after this long
    #[arg(long = "for", value_name = "DURATION", value_parser = parse_duration)]
    for_: Option<Duration>,
}

#[derive(Debug, Args)]
pub struct Break {
    /// Which UART
    #[arg(long, value_enum, default_value = "plug")]
    port: Port,
    /// How long TX is held low, up to 5 s
    #[arg(long = "for", value_name = "DURATION", default_value = "250ms", value_parser = parse_duration)]
    for_: Duration,
}

pub(crate) fn parse_duration(s: &str) -> Result<Duration, String> {
    humantime::parse_duration(s).map_err(|e| e.to_string())
}

#[derive(Debug, Subcommand)]
pub enum Uart {
    /// A terminal on a UART: stdin goes out on TX, what arrives on RX goes to stdout
    ///
    /// Works in pipes: `echo help | pw uart open` sends the line, prints what came back and exits once the line
    /// has been quiet for `--linger` (or at `--until`). From a terminal it runs until Ctrl-C. On the plug the
    /// back-feed guard is on: nothing is driven onto SBU while the dongle gives the device no VBUS.
    ///
    /// Examples: `pw uart open`, `pw uart open --baud 921600`, `echo version | pw uart open --until '> '`,
    /// `pw uart open --port header --eol crlf`.
    Open(Open),

    /// Wait until a received line matches a pattern: exit 0 on a match, 1 on a `--fail-on` line, 5 on timeout
    ///
    /// Reads the UART without sending anything, so it must run before the device boots (a line received while no
    /// `pw` listens is lost, as on any UART): start it first, or let `--power-cycle` cut the power once it listens. The matched line is printed (with `--format json` or `jsonl` a record
    /// that also says how long the wait took). The line still being received is tested too, so a prompt without
    /// a line end matches. Control characters in a line are written as `\xNN` before matching.
    ///
    /// Examples: `pw uart expect 'app: idle'`, `pw uart expect --regex 'channel \d+' --timeout 5s`,
    /// `pw uart expect 'ready' --fail-on panic --log boot.log`,
    /// `pw uart expect 'app: idle' --power-cycle 200ms`.
    Expect(Expect),

    /// A pseudo-terminal bridged to a UART, for tools that want a tty (picocom, pyserial, minicom)
    ///
    /// Prints the path of the pty (`/dev/pts/N`) and runs until Ctrl-C or `--for`: what a program writes there
    /// goes out on TX, what arrives on RX can be read there. The pty is raw; the line is set here with
    /// `--baud` and `--framing`, not by the program. With `--format jsonl` the first record names the pty.
    /// Unix only.
    ///
    /// Examples: `pw uart pty --link /tmp/dut`, then `picocom /tmp/dut`; `pw uart pty --port header --baud 921600`.
    Pty(Pty),

    /// Listen on both plug SBU lines without driving either, each text line tagged A (SBU1) or B (SBU2)
    ///
    /// For a device whose TX and RX lines are not known yet, or to watch both sides of a link. Ends at Ctrl-C,
    /// `--for` or `--until`. `--format jsonl` prints one record per line with the dongle's time.
    ///
    /// Examples: `pw uart monitor`, `pw uart monitor --baud 9600 --until 'login:'`.
    Monitor(Monitor),

    /// Hold TX low for a while (a break), after what was sent before it; the port must be open
    ///
    /// Examples: `pw uart break`, `pw uart break --for 1s`.
    Break(Break),

    /// Set the line (baud rate, framing) until the dongle resets, print what was set
    ///
    /// The header UART runs at 4 Bd ..= 8 Mbaud; above 4 Mbaud only 64 MHz / k is possible: 8, 7.11, 6.4,
    /// 5.82, 5.33 Mbaud. 9 data bits, 5 and 6 are refused.
    Configure(Configure),
}

pub fn run(ctx: &Context, command: Uart) -> anyhow::Result<ExitCode> {
    match command {
        Uart::Configure(args) => configure(ctx, args),
        Uart::Open(args) => open(ctx, args),
        Uart::Expect(args) => expect(ctx, args),
        Uart::Pty(args) => pty(ctx, args),
        Uart::Monitor(args) => monitor(ctx, args),
        Uart::Break(args) => send_break(ctx, args),
    }
}

/// The line `open` and `monitor` ask for: `settings.uart_plug` for the plug (115200 8N1 with the guard on a
/// firmware without settings), 115200 8N1 for the header, then the flags.
pub(crate) async fn line_for(
    dongle: &portwright_core::Dongle,
    side: Side,
    line: &Line,
) -> anyhow::Result<UartConfig> {
    let framing = line.framing.as_deref().map(parse_framing).transpose()?;
    Ok(dongle.uart(side).line(line.baud, framing).await?)
}

/// Ctrl-C, or `limit` running out.
pub(crate) async fn stop_on(limit: Option<Duration>) {
    let limit = async {
        match limit {
            Some(d) => tokio::time::sleep(d).await,
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = limit => {}
    }
}

pub(crate) fn port_name(side: Side) -> &'static str {
    match side {
        Side::Plug => "plug",
        Side::Header => "header",
    }
}

/// What the receiver flagged and the dongle lost, as warnings on stderr. Lost bytes are told also with `-q`.
pub(crate) fn warn_rx(ctx: &Context, lost: u64, errors: &RxErrors) {
    if lost > 0 {
        ctx.warn_loss(format!("{lost} byte(s) lost: the dongle's buffer was full"));
    }
    if !errors.is_empty() {
        let text = format!(
            "line errors: {} framing, {} parity, {} overrun, {} break(s)",
            errors.framing, errors.parity, errors.overrun, errors.breaks
        );
        // an overrun is a byte the receiver dropped
        if errors.overrun > 0 {
            ctx.warn_loss(text);
        } else {
            ctx.warn(text);
        }
    }
}

/// Runs `session` on `side` of `dongle`, with a warning on stderr when the target's level keeps the plug UART from
/// driving (FW-109).
async fn warn_below_vio<T>(
    ctx: &Context,
    dongle: &Dongle,
    side: Side,
    session: impl Future<Output = T>,
) -> T {
    let warning = async {
        if side == Side::Plug
            && let Ok(target) = dongle.vio().below_vio().await
        {
            ctx.warn(format!(
                "nothing is sent: {}; `pw sbu release`, then `pw vio detect` sets VIO to it",
                target::describe(&target)
            ));
        }
    };
    tokio::pin!(session);
    tokio::select! {
        done = &mut session => return done,
        () = warning => {}
    }
    session.await
}

fn open(ctx: &Context, args: Open) -> anyhow::Result<ExitCode> {
    if ctx.format == crate::cli::Format::Json {
        anyhow::bail!("`uart open` streams data: use `--format text` or `--format jsonl`");
    }
    let side = Side::from(args.port);
    let options = ConsoleOptions {
        until: args.until.as_ref().map(|u| u.as_bytes().to_vec()),
        linger: args.linger,
        eol: args.eol.into(),
    };
    let interactive = ctx.host.stdin.is_terminal();
    let selector = super::selector(ctx)?;
    let summary = super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let mut config = line_for(&dongle, side, &args.line).await?;
        if args.allow_back_feed {
            config.prevent_back_feed = false;
        }
        let (set, mut port) = dongle.uart(side).open(config).await?;
        if interactive {
            ctx.note(format!(
                "uart {} at {}, Ctrl-C to quit",
                port_name(side),
                fmt_framing(&set)
            ));
        }
        let input = console::ChannelInput::new(ctx.host.stdin.pieces());
        let summary = match ctx.format {
            // raw bytes: what the device sent, as it sent it
            crate::cli::Format::Text => {
                let mut out = ctx.host.stdout.writer();
                let run = console::run(&mut port, input, &mut out, &options, stop_on(None));
                warn_below_vio(ctx, &dongle, side, run).await?
            }
            // one record per received text line
            _ => {
                let mut out = Output::stdout(ctx);
                let mut lines = console::TextLines::new(|text| {
                    out.record(&RxLine(text.to_owned()))
                        .map_err(|e| portwright_core::Error::Link(e.to_string()))
                });
                let run = console::run(&mut port, input, &mut lines, &options, stop_on(None));
                let summary = warn_below_vio(ctx, &dongle, side, run).await?;
                lines.finish()?;
                summary
            }
        };
        drop(port);
        dongle.close().await?;
        anyhow::Ok(summary)
    })?;
    warn_rx(ctx, summary.lost, &summary.errors);
    if summary.end == End::Closed {
        anyhow::bail!("the dongle closed the uart {} stream", port_name(side));
    }
    Ok(ExitCode::Success)
}

fn pattern(source: &str, regex: bool) -> anyhow::Result<Pattern> {
    if regex {
        Pattern::regex(source).map_err(|e| anyhow::anyhow!("pattern `{source}`: {e}"))
    } else {
        Ok(Pattern::text(source))
    }
}

fn expect(ctx: &Context, args: Expect) -> anyhow::Result<ExitCode> {
    let side = Side::from(args.port);
    let options = ExpectOptions {
        pattern: pattern(&args.pattern, args.regex)?,
        fail_on: args
            .fail_on
            .iter()
            .map(|p| pattern(p, args.regex))
            .collect::<anyhow::Result<_>>()?,
        timeout: args.timeout,
    };
    let mut log: Box<dyn Write> = match &args.log {
        Some(path) => Box::new(
            std::fs::File::create(ctx.host.path(path))
                .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?,
        ),
        None => Box::new(io::sink()),
    };
    let selector = super::selector(ctx)?;
    let summary = super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let mut config = line_for(&dongle, side, &args.line).await?;
        if args.allow_back_feed {
            config.prevent_back_feed = false;
        }
        let (_, mut port) = dongle.uart(side).open(config).await?;
        if let Some(off) = args.power_cycle {
            dongle
                .plug()
                .vbus_cycle(
                    portwright_core::vbus::milliseconds(off.as_secs_f64()),
                    false,
                    None,
                )
                .await?;
        }
        let run = console::expect::expect(&mut port, &options, &mut log, stop_on(None));
        let summary = warn_below_vio(ctx, &dongle, side, run).await?;
        drop(port);
        dongle.close().await?;
        anyhow::Ok(summary)
    })?;
    log.flush()?;
    warn_rx(ctx, summary.lost, &summary.errors);
    match &summary.outcome {
        ExpectOutcome::Matched { line } => {
            Output::stdout(ctx).emit(&Expected {
                line,
                elapsed: summary.elapsed,
            })?;
            Ok(ExitCode::Success)
        }
        ExpectOutcome::FailedOn { index, line } => {
            let source = options.fail_on.get(*index).map_or("", Pattern::source);
            let failed = format!("failed: `{source}` matched the line `{line}`");
            Ok(ctx.fail(ExitCode::Failure, failed))
        }
        ExpectOutcome::Timeout => {
            let timed_out = format!(
                "timed out: no line matched `{}` in {}",
                options.pattern.source(),
                fmt_elapsed(args.timeout)
            );
            Ok(ctx.fail(ExitCode::Timeout, timed_out))
        }
        ExpectOutcome::Closed => {
            anyhow::bail!("the dongle closed the uart {} stream", port_name(side))
        }
        // Ctrl-C ends the wait like it ends any other command
        ExpectOutcome::Stopped => Ok(ExitCode::Failure),
    }
}

fn fmt_elapsed(d: Duration) -> String {
    format!("{:.2} s", d.as_secs_f64())
}

/// The line `uart expect` matched.
struct Expected<'a> {
    line: &'a str,
    elapsed: Duration,
}

impl Render for Expected<'_> {
    fn text(&self, out: &mut dyn Write, _th: &Theme) -> io::Result<()> {
        writeln!(out, "{}", self.line)
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "result": "matched",
            "line": self.line,
            "elapsed_ms": u64::try_from(self.elapsed.as_millis()).unwrap_or(u64::MAX),
        })
    }
}

/// One text line `uart open` received, under `--format jsonl`.
struct RxLine(String);

impl Render for RxLine {
    fn text(&self, out: &mut dyn Write, _th: &Theme) -> io::Result<()> {
        writeln!(out, "{}", self.0)
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "dir": "rx", "text": self.0 })
    }
}

/// What `uart pty` prints once the pty is up.
struct PtyReady {
    port: &'static str,
    path: String,
    line: String,
}

impl Render for PtyReady {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(out, "{}", th.value(&self.path))
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "port": self.port, "path": self.path, "line": self.line })
    }
}

#[cfg(unix)]
fn pty(ctx: &Context, args: Pty) -> anyhow::Result<ExitCode> {
    use portwright_core::console::pty::Pty as Term;
    let side = Side::from(args.port);
    let selector = super::selector(ctx)?;
    let summary = super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let mut config = line_for(&dongle, side, &args.line).await?;
        if args.allow_back_feed {
            config.prevent_back_feed = false;
        }
        let (set, mut port) = dongle.uart(side).open(config).await?;
        let mut term = Term::open()?;
        if let Some(link) = &args.link {
            term.link(link)?;
        }
        Output::stdout(ctx).emit(&PtyReady {
            port: port_name(side),
            path: args
                .link
                .as_deref()
                .unwrap_or(term.path())
                .display()
                .to_string(),
            line: fmt_framing(&set),
        })?;
        ctx.note(format!(
            "uart {} at {} on {}, Ctrl-C to quit",
            port_name(side),
            fmt_framing(&set),
            term.path().display()
        ));
        let run = console::pty::run(&mut port, &term, stop_on(args.for_));
        let summary = warn_below_vio(ctx, &dongle, side, run).await?;
        drop(port);
        drop(term);
        dongle.close().await?;
        anyhow::Ok(summary)
    })?;
    warn_rx(ctx, summary.lost, &summary.errors);
    if summary.discarded > 0 {
        ctx.warn_loss(format!(
            "{} byte(s) dropped: nothing read the pty",
            summary.discarded
        ));
    }
    if summary.end == End::Closed {
        anyhow::bail!("the dongle closed the uart {} stream", port_name(side));
    }
    Ok(ExitCode::Success)
}

#[cfg(not(unix))]
fn pty(_ctx: &Context, _args: Pty) -> anyhow::Result<ExitCode> {
    anyhow::bail!("`uart pty` needs a Unix system (Linux, macOS)")
}

fn monitor(ctx: &Context, args: Monitor) -> anyhow::Result<ExitCode> {
    let selector = super::selector(ctx)?;
    let theme = match ctx.format {
        crate::cli::Format::Text => Theme::for_sink(ctx.color, &ctx.host.stdout),
        _ => Theme::plain(),
    };
    let format = ctx.format;
    let mut collected = Vec::new();
    let summary = super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let line = line_for(&dongle, Side::Plug, &args.line).await?;
        let config = MonitorConfig {
            baud_rate: line.baud_rate,
            data_bits: line.data_bits,
            parity: line.parity,
            stop_bits: line.stop_bits,
            io_level: line.io_level,
            idle_chars: line.idle_chars,
        };
        let (_, mut stream) = dongle.uart(Side::Plug).monitor(config).await?;
        let mut out = ctx.host.stdout.writer();
        let summary = console::monitor(
            &mut stream,
            args.until.as_deref(),
            |text| {
                let record = MonitorRecord(text.clone());
                match format {
                    crate::cli::Format::Text => record.text(&mut out, &theme)?,
                    crate::cli::Format::Jsonl => writeln!(out, "{}", record.json())?,
                    crate::cli::Format::Json => collected.push(record.json()),
                }
                Ok(out.flush()?)
            },
            stop_on(args.for_),
        )
        .await?;
        drop(stream);
        dongle.close().await?;
        anyhow::Ok(summary)
    })?;
    if format == crate::cli::Format::Json {
        writeln!(
            ctx.host.stdout.writer(),
            "{}",
            serde_json::Value::Array(collected)
        )?;
    }
    warn_rx(ctx, summary.lost, &summary.errors);
    if summary.end == End::Closed {
        anyhow::bail!("the dongle closed the uart monitor stream");
    }
    Ok(ExitCode::Success)
}

/// One text line of `uart monitor`.
struct MonitorRecord(console::MonitorText);

fn line_tag(line: ww_uart::MonitorLine) -> &'static str {
    match line {
        ww_uart::MonitorLine::B => "B",
        _ => "A",
    }
}

impl Render for MonitorRecord {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(out, "{}  {}", th.dim(line_tag(self.0.line)), self.0.text)
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "line": line_tag(self.0.line),
            "t_us": self.0.t_us,
            "text": self.0.text,
        })
    }
}

fn send_break(ctx: &Context, args: Break) -> anyhow::Result<ExitCode> {
    let side = Side::from(args.port);
    let duration = portwright_core::vbus::milliseconds(args.for_.as_secs_f64());
    super::with_dongle(ctx, async |dongle| {
        dongle.uart(side).send_break(duration).await
    })?;
    Output::stdout(ctx).emit(&crate::output::KeyValue(
        "break",
        &format!("{} ms", args.for_.as_millis()),
    ))?;
    Ok(ExitCode::Success)
}

fn configure(ctx: &Context, args: Configure) -> anyhow::Result<ExitCode> {
    let (baud, data_bits, parity, stop_bits) =
        parse_uart_value(&format!("{} {}", args.baud, args.framing)).map_err(anyhow::Error::msg)?;
    let asked = UartConfig {
        baud_rate: Baud::new(Prefix::Unit, baud),
        data_bits,
        parity,
        stop_bits,
        mode: Mode::Asynchronous,
        prevent_back_feed: false,
        io_level: None,
        idle_chars: ww_si::Fixed::new(ww_uart::IDLE_CHARS_DEFAULT),
    };
    let side = Side::from(args.port);
    let got = super::with_dongle(ctx, async |dongle| dongle.uart(side).configure(asked).await)?;
    Output::stdout(ctx).emit(&Configured { asked: baud, got })?;
    Ok(ExitCode::Success)
}

/// How far the rate set is from the one asked for, in percent.
fn error_pct(asked: u32, got: &UartConfig) -> f64 {
    (got.baud_rate.to_f64() / asked as f64 - 1.0) * 100.0
}

/// `uart configure`: the line settings the dongle set, and how far its rate is from the one asked for.
struct Configured {
    asked: u32,
    got: UartConfig,
}

impl Render for Configured {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let err = error_pct(self.asked, &self.got);
        writeln!(
            out,
            "{}  {}",
            th.value(fmt_framing(&self.got)),
            th.dim(format!("({err:+.2} % from {})", self.asked))
        )
    }

    fn json(&self) -> serde_json::Value {
        let err = error_pct(self.asked, &self.got);
        let mut json = uart_plug_json(&self.got);
        json["baud_asked"] = self.asked.into();
        json["baud_error_pct"] = ((err * 100.0).round() / 100.0).into();
        json
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rate_error() {
        let mut got = UartConfig {
            baud_rate: Baud::new(Prefix::Unit, 5_818_182u32),
            data_bits: ww_uart::DataBits::Eight,
            parity: ww_uart::Parity::None,
            stop_bits: ww_uart::StopBits::Stop1,
            mode: Mode::Asynchronous,
            prevent_back_feed: false,
            io_level: None,
            idle_chars: ww_si::Fixed::new(1),
        };
        assert!((error_pct(6_000_000, &got) - -3.03).abs() < 0.01);
        got.baud_rate = Baud::new(Prefix::Unit, 921_739u32);
        assert!((error_pct(921_600, &got) - 0.015).abs() < 0.001);
    }

    #[test]
    fn monitor_lines_are_tagged() {
        let record = |line, t_us, text: &str| {
            MonitorRecord(console::MonitorText {
                line,
                t_us: Some(t_us),
                text: text.to_owned(),
            })
        };
        let a = record(ww_uart::MonitorLine::A, 1_204_000, "app: idle\\x1b[0m");
        let b = record(ww_uart::MonitorLine::B, 1_310_500, "help");
        insta::assert_snapshot!(format!(
            "{}{}",
            crate::output::render(crate::cli::Format::Text, &a),
            crate::output::render(crate::cli::Format::Text, &b)
        ));
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Json, &b));
    }

    #[test]
    fn pty_ready_names_the_path() {
        let ready = PtyReady {
            port: "plug",
            path: "/dev/pts/5".to_owned(),
            line: "115200 8N1".to_owned(),
        };
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Text, &ready));
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Jsonl, &ready));
    }

    #[test]
    fn plug_line_defaults_keep_the_guard() {
        assert!(portwright_core::console::line::default_line(true).prevent_back_feed);
        assert!(!portwright_core::console::line::default_line(false).prevent_back_feed);
        assert_eq!(
            fmt_framing(&portwright_core::console::line::default_line(true)),
            "115200 8N1"
        );
    }

    /// The texts of the serial port (API-20) tell the user what to run.
    #[test]
    fn the_serial_ports_texts_name_commands_that_exist() {
        use clap::CommandFactory;
        let mut named = 0;
        for text in portwright_board::acm::Text::ALL {
            for rest in text.as_str().split("pw ").skip(1) {
                let cli = crate::cli::Cli::command();
                let mut at = &cli;
                let mut words = rest.split(|c: char| !c.is_ascii_alphanumeric());
                while at.has_subcommands() {
                    let word = words.next().unwrap_or_default();
                    at = at
                        .find_subcommand(word)
                        .unwrap_or_else(|| panic!("no `{word}` in `pw {rest}`"));
                }
                named += 1;
            }
        }
        assert!(named >= 5, "{named}");
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_open_serial_port_is_named_as_the_owner() {
        use portwright_core::mock::MockDeviceExt as _;
        let mock = portwright_core::mock::MockDevice::start("cli/uart-acm");
        let dongle = mock.open().await.unwrap();
        dongle.vio().set_volts(3.3).await.unwrap();
        mock.with(|s| s.serial_open()).await;
        let line = portwright_core::console::line::default_line(true);
        let refused = dongle.uart(Side::Plug).open(line).await.err().unwrap();
        insta::assert_snapshot!(refused, @"Uart::configure: In use by uart[0] serial port (a terminal program)");
        dongle.close().await.unwrap();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn configure_answers_the_rate_set() {
        use portwright_core::mock::MockDeviceExt as _;
        let mock = portwright_core::mock::MockDevice::start("cli/uart");
        let dongle = mock.open().await.unwrap();
        dongle.vio().set_volts(3.3).await.unwrap();
        let (baud, data_bits, parity, stop_bits) = parse_uart_value("6000000 8N1").unwrap();
        let asked = UartConfig {
            baud_rate: Baud::new(Prefix::Unit, baud),
            data_bits,
            parity,
            stop_bits,
            mode: Mode::Asynchronous,
            prevent_back_feed: false,
            io_level: None,
            idle_chars: ww_si::Fixed::new(ww_uart::IDLE_CHARS_DEFAULT),
        };
        let got = dongle
            .uart(Side::Header)
            .configure(asked.clone())
            .await
            .unwrap();
        assert_eq!(fmt_framing(&got), "5818182 8N1");
        let shown = Configured {
            asked: 6_000_000,
            got: got.clone(),
        };
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Text, &shown));
        insta::assert_snapshot!(crate::output::render(crate::cli::Format::Json, &shown));
        let mut nine = asked;
        nine.data_bits = ww_uart::DataBits::Nine;
        assert!(dongle.uart(Side::Header).configure(nine).await.is_err());
        dongle.close().await.unwrap();
    }
}
