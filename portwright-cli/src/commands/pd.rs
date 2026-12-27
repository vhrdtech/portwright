//! `portwright pd` - the USB PD source on the plug (`plug.pd`, API-30): start and stop it, show where it stands, log
//! the messages of both ports (`pd_log`, FW-58) decoded (CORE-14), as text or JSON lines. And `pd caps`: what a charger
//! on the plug offers (`plug.pd.caps`, API-24).

use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};

use super::power::{note_ended, parse_off_after};
use crate::cli::Format;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render, Spinner};
use crate::theme::Theme;
use clap::{Args, Subcommand};
use portwright_core::Dongle;
use portwright_core::api::{PdCapsEnd, PdSource, PdState, RpCurrent};
use portwright_core::client::observe::StreamEvent;
use portwright_core::names::{cc_polarity as cc, pd_state};
use portwright_core::pd::{Charger, Direction, LogEntry, LogItem, LogReader, Outcome, PortEvent};
use ww_si::{Ampere, Second};

#[derive(Debug, Subcommand)]
pub enum Pd {
    /// Show the PD source's setting and where it stands
    Status,
    /// Start or stop the PD source on the plug
    #[command(subcommand)]
    Source(SourceCmd),
    /// Show what a charger offers: the dongle's plug goes into the charger's port
    ///
    /// The computer stays connected to the receptacle. The dongle waits for the charger, asks it for 5 V at 100 mA, and
    /// lets go again. Switch plug VBUS off first (`pw power off`). Until the charger's VBUS is gone, the dongle refuses
    /// to switch plug VBUS on, so that two supplies never meet. Offers above 20 V (EPR) are not read.
    #[command(
        after_help = "Examples:\n  pw pd caps\n  pw pd caps --wait 30s\n  pw --format json pd caps"
    )]
    Caps {
        /// How long to wait for a charger, 1s to 60s
        #[arg(long, value_name = "DURATION", default_value = "10s", value_parser = parse_wait)]
        wait: Duration,
    },
    /// Log the PD messages of both ports, decoded
    ///
    /// Each message comes with the dongle's time, this computer's time (UTC), the port, the direction, the SOP, the
    /// name from the USB PD specification, the header, and the raw bytes. The lines below it say what it means. A
    /// message that cannot be decoded is shown raw with the reason.
    #[command(
        after_help = "Examples:\n  pw pd log --follow\n  pw pd log --restart --for 2 --out pd.jsonl\n  pw --format jsonl pd log --for 10"
    )]
    Log(LogArgs),
}

#[derive(Debug, Args)]
pub struct LogArgs {
    /// Keep logging until interrupted (Ctrl-C), instead of stopping after `--for`
    #[arg(long, conflicts_with = "for_s")]
    follow: bool,
    /// Write the messages to this file as JSON lines as they come in, in addition to the screen
    #[arg(short = 'o', long, value_name = "FILE")]
    out: Option<PathBuf>,
    /// Stop the running source and start it again, to see a negotiation from the attach on
    #[arg(long)]
    restart: bool,
    /// Stop after this many seconds
    #[arg(long = "for", value_name = "SECONDS")]
    for_s: Option<f64>,
}

#[derive(Debug, Subcommand)]
pub enum SourceCmd {
    /// Offer 5 V to the DUT over USB PD; plug VBUS comes on once a sink attaches
    On {
        /// Current the 5 V PDO offers, in A (0.1 to 3); no more than the computer side can give
        #[arg(long, default_value_t = 0.5)]
        current: f64,
        /// SenderResponseTimer in ms (24 to 1000) instead of the spec's 30 ms: out of spec, for a slow sink
        #[arg(long)]
        sender_response_ms: Option<u32>,
        /// Stop the source and turn plug VBUS off after this time, 1s to 24h; the dongle counts. Without it the source
        /// stays on, and a time set earlier ends
        #[arg(long = "for", value_name = "DURATION", value_parser = parse_off_after)]
        off_after: Option<Duration>,
    },
    /// Stop the PD source: CC open, plug VBUS off
    Off,
}

struct Status {
    source: PdSource,
    state: PdState,
}

impl Status {
    fn source_text(&self) -> String {
        match &self.source {
            PdSource::Off => "off".into(),
            PdSource::Source {
                max_current,
                sender_response,
            } => {
                let mut s = format!("5 V at {:.2} A", amps(max_current));
                if let Some(t) = sender_response {
                    s += &format!(
                        ", SenderResponseTimer {:.0} ms (out of spec)",
                        t.to_f64() * 1000.0
                    );
                }
                s
            }
            _ => "unknown".into(),
        }
    }

    fn state_text(&self) -> (&'static str, String) {
        let detail = match &self.state {
            PdState::Unattached => "waiting for a sink".to_owned(),
            PdState::Attached { cc: c } => format!("{}, negotiating", cc(*c)),
            PdState::Contract { cc: c, contract } => format!(
                "{}, PDO {}, {:.2} V, {:.2} A (max {:.2} A)",
                cc(*c),
                contract.object_position,
                contract.voltage.to_f64(),
                amps(&contract.operating_current),
                amps(&contract.max_current)
            ),
            PdState::NoPd { cc: c } => format!("{}, a sink without PD, 5 V", cc(*c)),
            PdState::Failed { cc: c } => format!("{}, VBUS off until the sink detaches", cc(*c)),
            _ => String::new(),
        };
        (pd_state(&self.state), detail)
    }
}

fn amps(a: &Ampere) -> f64 {
    a.to_f64()
}

impl Render for Status {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(
            out,
            "{}: {}",
            th.key("source"),
            th.value(&self.source_text())
        )?;
        let (state, detail) = self.state_text();
        let state = match self.state {
            PdState::Contract { .. } => th.ok(state),
            PdState::Failed { .. } => th.warn(state),
            _ => th.value(state),
        };
        if detail.is_empty() {
            writeln!(out, "{}: {}", th.key("state"), state)
        } else {
            writeln!(out, "{}: {} ({})", th.key("state"), state, detail)
        }
    }

    fn json(&self) -> serde_json::Value {
        let (state, _) = self.state_text();
        let mut v = serde_json::json!({ "state": state });
        match &self.source {
            PdSource::Source {
                max_current,
                sender_response,
            } => {
                v["source"] = serde_json::json!({
                    "max_current_a": amps(max_current),
                    "sender_response_ms": sender_response.as_ref().map(|t: &Second| t.to_f64() * 1000.0),
                });
            }
            _ => v["source"] = serde_json::Value::Null,
        }
        match &self.state {
            PdState::Attached { cc: c } | PdState::NoPd { cc: c } | PdState::Failed { cc: c } => {
                v["cc"] = cc(*c).into()
            }
            PdState::Contract { cc: c, contract } => {
                v["cc"] = cc(*c).into();
                v["contract"] = serde_json::json!({
                    "object_position": contract.object_position,
                    "voltage_v": contract.voltage.to_f64(),
                    "operating_current_a": amps(&contract.operating_current),
                    "max_current_a": amps(&contract.max_current),
                });
            }
            _ => {}
        }
        v
    }
}

/// One record of the log on the screen.
struct Shown<'a>(&'a LogItem);

/// The last µs of the year 9999, where RFC 3339 ends.
const UTC_US_MAX: u64 = 253_402_300_799_999_999;

/// `host_time_us` as a UTC time in ms, or as the plain number when no calendar has it.
fn utc(host_time_us: u64) -> String {
    if host_time_us > UTC_US_MAX {
        return format!("{host_time_us} us");
    }
    humantime::format_rfc3339_millis(UNIX_EPOCH + Duration::from_micros(host_time_us)).to_string()
}

/// The dongle's time as it stands in front of a line.
fn device_time(t_s: Option<f64>) -> String {
    t_s.map_or_else(|| "-".into(), |t_s| format!("{t_s:.6}"))
}

impl Render for Shown<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        match self.0 {
            LogItem::Event(event) => event_text(event, out, th),
            LogItem::Message(entry) => message_text(entry, out, th),
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::to_value(self.0).expect("a record has only text keys")
    }
}

fn event_text(event: &PortEvent, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
    write!(
        out,
        "{:>12}  {}  {:<15}  {}",
        device_time(event.t_s),
        th.dim(utc(event.host_time_us)),
        th.value(event.source),
        th.key(event.event)
    )?;
    if event.detail.is_empty() {
        writeln!(out)
    } else {
        writeln!(out, " {}", event.detail)
    }
}

/// One line with the message, then its content indented.
fn message_text(entry: &LogEntry, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
    let direction = match entry.direction {
        Direction::Rx => "rx",
        Direction::Tx => "tx",
    };
    write!(
        out,
        "{:>12}  {}  {:<15}  {direction}",
        device_time(entry.device_time_us.map(|us| us as f64 / 1e6)),
        th.dim(utc(entry.host_time_us)),
        th.value(entry.source),
    )?;
    let Some(message) = &entry.decoded else {
        // a hard reset and a damaged message have no SOP and no bytes
        return match entry.outcome {
            Outcome::HardReset => writeln!(out, "  {}", th.bad("Hard Reset")),
            Outcome::Discarded => writeln!(out, "  {}", th.warn("damaged message")),
            Outcome::Ok | Outcome::RetryFail => writeln!(out, "  {}", th.warn("empty message")),
        };
    };
    let name = message.name();
    let name = match message.undecoded {
        Some(_) => th.warn(name),
        None => th.key(name),
    };
    write!(out, "  {}  {name}", entry.sop)?;
    match entry.outcome {
        Outcome::Ok => {}
        Outcome::RetryFail => write!(out, " {}", th.bad("(not sent)"))?,
        Outcome::Discarded => write!(out, " {}", th.warn("(damaged)"))?,
        Outcome::HardReset => write!(out, " {}", th.bad("(cut short by a hard reset)"))?,
    }
    if let Some(header) = &message.header {
        let header = format!(
            "id {}, {}, {}",
            header.message_id, header.sender, header.revision
        );
        write!(out, "  {}", th.dim(header))?;
    }
    writeln!(out, "  [{}]", entry.raw)?;
    for line in message.lines() {
        writeln!(out, "{:14}{line}", "")?;
    }
    Ok(())
}

/// How often the log compares the dongle's clock with the computer's, so that their drift does not add up.
const CLOCK_SYNC_EVERY: Duration = Duration::from_secs(30);
/// How many readings of the dongle's clock one comparison takes: the fastest answer counts.
const CLOCK_READINGS: usize = 8;

/// Tells `reader` what the dongle's clock reads now; nothing for a firmware without `clock.now`.
async fn sync_clock(
    ctx: &Context,
    dongle: &Dongle,
    reader: &mut LogReader,
) -> portwright_core::Result<()> {
    for _ in 0..CLOCK_READINGS {
        match dongle.device().now().await {
            Ok(device) => reader.sync(device, ctx.host.clock.now()),
            Err(e) if e.is_unimplemented() => break,
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Where the log goes: the screen, and the file of `--out`.
struct LogOutput {
    /// `None` once the screen went away while a file takes the log.
    screen: Option<Output<Box<dyn Write + Send>>>,
    file: Option<BufWriter<File>>,
}

impl LogOutput {
    fn new(ctx: &Context, args: &LogArgs) -> anyhow::Result<Self> {
        let file = args
            .out
            .as_deref()
            .map(|path| {
                File::create(ctx.host.path(path))
                    .map(BufWriter::new)
                    .map_err(|e| anyhow::anyhow!("creating {}: {e}", path.display()))
            })
            .transpose()?;
        Ok(LogOutput {
            screen: Some(Output::stdout(ctx)),
            file,
        })
    }

    /// Writes one record: messages go to the file too.
    fn record(&mut self, item: &LogItem) -> anyhow::Result<()> {
        if let (Some(file), LogItem::Message(entry)) = (&mut self.file, item) {
            entry.write_line(file)?;
            file.flush()?;
        }
        // With a file the capture is what counts: a screen that goes away (`| head`) ends the screen output, not the
        // capture (FW-56).
        if let Some(screen) = &mut self.screen
            && let Err(e) = screen.record(&Shown(item))
        {
            if self.file.is_none() || !crate::exit::is_broken_pipe(&e) {
                return Err(e);
            }
            self.screen = None;
        }
        Ok(())
    }
}

/// Stops the running source and starts it again.
async fn restart(dongle: &Dongle, source: &PdSource) -> anyhow::Result<()> {
    if matches!(source, PdSource::Off) {
        anyhow::bail!("the PD source is off: `portwright pd source on` first");
    }
    let plug = dongle.plug();
    plug.set_pd_source(PdSource::Off).await?;
    plug.set_pd_source(source.clone())
        .await
        .map_err(not_started)?;
    Ok(())
}

/// The error of a restart that stopped the source and could not start it again.
fn not_started(e: portwright_core::Error) -> anyhow::Error {
    anyhow::Error::new(e).context(
        "the PD source was stopped and did not start again: `portwright pd source on` starts it",
    )
}

/// Logs until `span` is over or Ctrl-C; a dongle that goes away is an error.
async fn capture(
    ctx: &Context,
    dongle: &Dongle,
    args: &LogArgs,
    span: Option<Duration>,
    output: &mut LogOutput,
) -> anyhow::Result<()> {
    let mut messages = dongle.pd_log().await?;
    let mut reader = LogReader::new();
    sync_clock(ctx, dongle, &mut reader).await?;
    let source = dongle.plug().pd_source().await?;
    let mut interrupt = std::pin::pin!(tokio::signal::ctrl_c());
    if args.restart {
        let mut restart = std::pin::pin!(restart(dongle, &source));
        let interrupted = tokio::select! {
            // in this order, so that Ctrl-C is caught before the source stops
            biased;
            _ = &mut interrupt => true,
            restarted = &mut restart => {
                restarted?;
                false
            }
        };
        if interrupted {
            // the source may be off right now: it is started again before the log ends
            return restart.await;
        }
    }
    if let PdSource::Source {
        sender_response: Some(t),
        ..
    } = &source
    {
        ctx.note(format!(
            "SenderResponseTimer overridden to {:.0} ms (out of spec)",
            t.to_f64() * 1000.0
        ));
    }
    let start = tokio::time::Instant::now();
    let end = span.and_then(|span| start.checked_add(span));
    let mut clock_sync = tokio::time::interval_at(start + CLOCK_SYNC_EVERY, CLOCK_SYNC_EVERY);
    loop {
        let event = async {
            match end {
                Some(end) => tokio::time::timeout_at(end, messages.recv_event())
                    .await
                    .ok(),
                None => Some(messages.recv_event().await),
            }
        };
        tokio::select! {
            event = event => match event {
                None => break,
                Some(Ok(StreamEvent::Item { value, .. })) => {
                    output.record(&reader.read(&value, ctx.host.clock.now()))?;
                }
                Some(Ok(StreamEvent::Gap { units, .. })) => {
                    reader.gap();
                    ctx.warn_loss(format!("{units} record(s) lost"));
                }
                Some(Ok(StreamEvent::Disconnected)) => {
                    anyhow::bail!("the link to the dongle went down");
                }
                Some(Ok(StreamEvent::Closed)) => anyhow::bail!("the dongle closed the PD log"),
                Some(Ok(_)) => {}
                Some(Err(e)) => anyhow::bail!("PD log stream: {e}"),
            },
            _ = clock_sync.tick() => {
                if let Err(e) = sync_clock(ctx, dongle, &mut reader).await {
                    ctx.warn(format!("the dongle's clock was not read: {e}"));
                }
            }
            _ = &mut interrupt => break,
        }
    }
    Ok(())
}

fn log(ctx: &Context, args: &LogArgs) -> anyhow::Result<ExitCode> {
    if matches!(ctx.format, Format::Json) {
        anyhow::bail!("`pd log` streams data: use `--format text` or `--format jsonl`");
    }
    if !args.follow && args.for_s.is_none() {
        anyhow::bail!("`pd log` needs `--follow` (until Ctrl-C) or `--for SECONDS`");
    }
    let span = args
        .for_s
        .map(Duration::try_from_secs_f64)
        .transpose()
        .map_err(|e| anyhow::anyhow!("--for: {e}"))?;
    let mut output = LogOutput::new(ctx, args)?;
    let selector = super::selector(ctx)?;
    super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        capture(ctx, &dongle, args, span, &mut output).await?;
        dongle.close().await?;
        Ok(ExitCode::Success)
    })
}

/// How long `pd caps` waits for a charger: what the firmware takes.
fn parse_wait(duration: &str) -> Result<Duration, String> {
    let wait = humantime::parse_duration(duration).map_err(|err| err.to_string())?;
    if !(WAIT_MIN..=WAIT_MAX).contains(&wait) {
        return Err("the wait must be from 1s to 60s".to_owned());
    }
    Ok(wait)
}

const WAIT_MIN: Duration = Duration::from_secs(1);
const WAIT_MAX: Duration = Duration::from_secs(60);

/// `pd caps`: a charger and what it offers.
struct Caps(Charger);

impl Caps {
    /// What the end of the exchange means for the user, where it is not the contract.
    fn note(&self) -> Option<String> {
        Some(match &self.0.end {
            PdCapsEnd::Contract | PdCapsEnd::NoPd => return None,
            PdCapsEnd::Refused => "the charger refused 5 V at 100 mA".to_owned(),
            PdCapsEnd::NoFit => {
                "the charger offers no 5 V at 100 mA, nothing was requested".to_owned()
            }
            PdCapsEnd::NoAnswer => "the charger stopped answering".to_owned(),
            PdCapsEnd::Disconnected => "the charger went away during the exchange".to_owned(),
            PdCapsEnd::OverVoltage { .. } => format!(
                "the charger gave {:.2} V, more than the 5 V of the request: the dongle let go at once",
                self.0.vbus_v
            ),
            _ => "the exchange ended for a reason this version of pw does not know".to_owned(),
        })
    }

    fn rp_text(&self) -> &'static str {
        match self.0.rp {
            RpCurrent::DefaultUsb => "USB default, 0.5 A",
            RpCurrent::A1_5 => "1.5 A",
            RpCurrent::A3_0 => "3 A",
            RpCurrent::None => "none",
            _ => "unknown",
        }
    }
}

impl Render for Caps {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let charger = &self.0;
        let pd = match charger.revision {
            Some(revision) => th.ok(format!("yes, revision {revision}")),
            None => th.warn("no".to_owned()),
        };
        writeln!(out, "{}: {pd}", th.key("USB PD"))?;
        writeln!(
            out,
            "{}: {}",
            th.key("Type-C current"),
            th.value(self.rp_text())
        )?;
        writeln!(
            out,
            "{}: {}",
            th.key("VBUS"),
            th.value(format!("{:.2} V", charger.vbus_v))
        )?;
        if !charger.offers.is_empty() {
            let rows: Vec<[String; 5]> = charger
                .offers
                .iter()
                .map(|offer| {
                    [
                        offer.position.to_string(),
                        offer.object.kind().to_owned(),
                        offer.voltage_text(),
                        offer.current_text(),
                        offer.power_text(),
                    ]
                })
                .collect();
            let heads = ["#", "kind", "voltage", "current", "power"];
            let widths: [usize; 5] = std::array::from_fn(|i| {
                rows.iter()
                    .map(|row| row[i].len())
                    .fold(heads[i].len(), usize::max)
            });
            let [n, kind, volts, amps, _] = widths;
            writeln!(
                out,
                "{:n$}  {:kind$}  {:volts$}  {:amps$}  {}",
                th.key(heads[0]),
                th.key(heads[1]),
                th.key(heads[2]),
                th.key(heads[3]),
                th.key(heads[4])
            )?;
            for [a, b, c, d, e] in &rows {
                writeln!(out, "{a:n$}  {b:kind$}  {c:volts$}  {d:amps$}  {e}")?;
            }
        }
        if charger.epr_capable {
            let text =
                "the charger has offers above 20 V too (EPR), which the dongle does not read";
            writeln!(out, "{}: {text}", th.key("note"))?;
        }
        if let Some(note) = self.note() {
            writeln!(out, "{}: {}", th.key("note"), th.warn(note))?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!(self.0)
    }
}

fn caps(ctx: &Context, wait: Duration) -> anyhow::Result<ExitCode> {
    let spinner = Spinner::new(ctx, "waiting for the charger on the plug");
    let charger = super::with_dongle(ctx, async |dongle| dongle.plug().pd_caps(wait).await)?;
    drop(spinner);
    Output::stdout(ctx).emit(&Caps(charger))?;
    Ok(ExitCode::Success)
}

pub fn run(ctx: &Context, command: Pd) -> anyhow::Result<ExitCode> {
    match &command {
        Pd::Log(args) => return log(ctx, args),
        Pd::Caps { wait } => return caps(ctx, *wait),
        Pd::Status | Pd::Source(_) => {}
    }
    let mut ended = None;
    let status = super::with_dongle(ctx, async |dongle| {
        let plug = dongle.plug();
        match command {
            Pd::Status | Pd::Log(_) | Pd::Caps { .. } => {}
            Pd::Source(SourceCmd::On {
                current,
                sender_response_ms,
                off_after,
            }) => {
                let source = portwright_core::pd::source(current, sender_response_ms);
                let set = plug
                    .with_off_after(off_after, plug.set_pd_source(source))
                    .await?;
                ended = set.ended;
            }
            Pd::Source(SourceCmd::Off) => plug.set_pd_source(PdSource::Off).await?,
        }
        Ok(Status {
            source: plug.pd_source().await?,
            state: plug.pd_state().await?,
        })
    })?;
    note_ended(ctx, ended);
    Output::stdout(ctx).emit(&status)?;
    Ok(ExitCode::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_core::mock::{MockDevice, MockDeviceExt as _};
    use portwright_core::pd::{Decoder, HexBytes, Packet, Sop};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn source_on_and_off() {
        let mock = MockDevice::start("cli/pd_source");
        let dongle = mock.open().await.unwrap();
        let plug = dongle.plug();
        assert_eq!(plug.pd_state().await.unwrap(), PdState::Off);
        plug.set_pd_source(portwright_core::pd::source(0.5, Some(100)))
            .await
            .unwrap();
        assert_eq!(
            plug.pd_source().await.unwrap(),
            portwright_core::pd::source(0.5, Some(100))
        );
        assert_eq!(plug.pd_state().await.unwrap(), PdState::Unattached);
        plug.set_pd_source(PdSource::Off).await.unwrap();
        assert_eq!(plug.pd_source().await.unwrap(), PdSource::Off);
        dongle.close().await.unwrap();
    }

    /// The message says that the source is off now, and the exit code stays the one of the cause.
    #[test]
    fn a_restart_that_fails_half_way_says_so() {
        let err = not_started(portwright_core::Error::Unimplemented {
            item: "Plug::pd_source".into(),
        });
        assert_eq!(ExitCode::from(&err), ExitCode::DeviceError);
        let text = format!("{err:#}");
        assert!(text.starts_with("the PD source was stopped"), "{text}");
        assert!(text.contains("`portwright pd source on`"), "{text}");
    }

    fn a_charger(end: PdCapsEnd, revision: Option<u8>) -> Caps {
        Caps(Charger {
            rp: RpCurrent::A1_5,
            rp_current_ma: Some(1_500),
            vbus_v: 5.08,
            revision,
            epr_capable: false,
            end,
            offers: Vec::new(),
        })
    }

    fn caps_text(caps: &Caps) -> String {
        let mut text = Vec::new();
        caps.text(&mut text, &Theme::plain()).unwrap();
        String::from_utf8(text).unwrap()
    }

    #[test]
    fn a_charger_without_pd_shows_its_type_c_current() {
        let caps = a_charger(PdCapsEnd::NoPd, None);
        assert_eq!(
            caps_text(&caps),
            "USB PD: no\nType-C current: 1.5 A\nVBUS: 5.08 V\n"
        );
        let json = caps.json();
        assert_eq!(
            (&json["end"], &json["rp"]),
            (&"no-pd".into(), &"1.5A".into())
        );
        assert_eq!(json["revision"], serde_json::Value::Null);
    }

    #[test]
    fn an_exchange_without_a_contract_says_why() {
        let refused = caps_text(&a_charger(PdCapsEnd::Refused, Some(2)));
        assert!(
            refused.contains("note: the charger refused 5 V"),
            "{refused}"
        );
        let mut caps = a_charger(PdCapsEnd::Contract, Some(3));
        caps.0.epr_capable = true;
        assert!(caps_text(&caps).contains("does not read"));
    }

    fn text(item: &LogItem) -> String {
        let mut text = Vec::new();
        Shown(item).text(&mut text, &Theme::plain()).unwrap();
        String::from_utf8(text).unwrap()
    }

    fn entry(outcome: Outcome, raw: &[u8]) -> LogItem {
        let decoded = (!raw.is_empty()).then(|| {
            Decoder::new().decode(&Packet {
                direction: Direction::Tx,
                sop: Sop::Sop,
                delivered: outcome == Outcome::Ok,
                bytes: raw,
            })
        });
        LogItem::Message(Box::new(LogEntry {
            source: "portwright.plug",
            direction: Direction::Tx,
            sop: Sop::Sop,
            device_time_us: Some(1_500_000),
            host_time_us: 1_798_804_801_500_000,
            outcome,
            raw: HexBytes(raw.to_vec()),
            decoded,
        }))
    }

    /// Source_Capabilities with one PDO, 5 V 0.5 A (USB PD R3.2 Tables 6.1 and 6.9).
    #[test]
    fn a_message_shows_its_times_header_bytes_and_content() {
        let item = entry(Outcome::Ok, &[0xA1, 0x11, 0x32, 0x90, 0x01, 0x00]);
        let text = text(&item);
        let mut lines = text.lines();
        assert_eq!(
            lines.next(),
            Some(
                "    1.500000  2027-01-01T12:00:01.500Z  portwright.plug  tx  SOP  Source_Capabilities  \
                 id 0, source DFP, PD 3.x  [a11132900100]"
            )
        );
        let content = lines.next().unwrap();
        assert!(content.starts_with("              1: "), "{text}");
        assert!(content.contains("5 V"), "{text}");
        assert!(content.contains("0.5 A"), "{text}");
        assert_eq!(lines.next(), None);

        let json = Shown(&item).json();
        assert_eq!(json["direction"], "tx");
        assert_eq!(json["sop"], "sop");
        assert_eq!(json["outcome"], "ok");
        assert_eq!(json["raw"], "a11132900100");
        assert_eq!(json["source"], "portwright.plug");
        assert_eq!(json["device_time_us"], 1_500_000);
        assert_eq!(json["host_time_us"], 1_798_804_801_500_000_u64);
        assert_eq!(json["decoded"]["header"]["type"], "source_capabilities");
    }

    /// Control message 0x1F is reserved (USB PD R3.2 Table 6.5).
    #[test]
    fn what_is_not_decoded_shows_the_bytes_and_the_reason() {
        let text = text(&entry(Outcome::Ok, &[0xBF, 0x01]));
        assert!(text.contains("reserved control message 0x1f"), "{text}");
        assert!(text.contains("[bf01]"), "{text}");
        assert!(text.contains("not decoded: "), "{text}");
    }

    #[test]
    fn messages_that_did_not_get_through_say_so() {
        let cases: [(Outcome, &[u8], &str); 4] = [
            (Outcome::RetryFail, &[0xA3, 0x01], "Accept (not sent)"),
            (
                Outcome::HardReset,
                &[0xA3, 0x01],
                "Accept (cut short by a hard reset)",
            ),
            (Outcome::HardReset, &[], "tx  Hard Reset\n"),
            (Outcome::Discarded, &[], "tx  damaged message\n"),
        ];
        for (outcome, raw, shown) in cases {
            let text = text(&entry(outcome, raw));
            assert!(text.contains(shown), "{text}");
        }
    }

    #[test]
    fn events_have_a_name_and_a_detail() {
        let event = |event, detail| {
            LogItem::Event(PortEvent {
                t_s: Some(1.5),
                host_time_us: 1_798_804_801_500_000,
                source: "portwright.host",
                event,
                detail,
            })
        };
        let vbus = event("vbus", "on");
        assert_eq!(
            text(&vbus),
            "    1.500000  2027-01-01T12:00:01.500Z  portwright.host  vbus on\n"
        );
        let json = Shown(&vbus).json();
        assert_eq!(json["event"], "vbus");
        assert_eq!(json["detail"], "on");
        assert_eq!(json["t_s"], 1.5);
        assert!(text(&event("cable_reset", "")).ends_with("  cable_reset\n"));
    }

    #[test]
    fn a_time_past_the_calendar_is_a_number() {
        assert_eq!(utc(UTC_US_MAX), "9999-12-31T23:59:59.999Z");
        assert_eq!(utc(u64::MAX), "18446744073709551615 us");
    }
}
