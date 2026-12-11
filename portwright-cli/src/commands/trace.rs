//! `portwright trace` (CLI-38): the console of the device under test and the meter on one time axis, the dongle's
//! clock. `trace record` writes a trace file and shows the console lines as they come; `trace view` shows what the
//! current did from each line to the next, in the terminal or as an HTML page. The recording and the analysis are
//! `portwright_core::trace`.

use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::{Args, Subcommand};
use portwright_core::client::observe::{PowerMeterObserve, periodic};
use portwright_core::levels::Side;
use portwright_core::meter_trace::format_value;
use portwright_core::trace::record::{self, End, RecordOptions, Summary};
use portwright_core::trace::spans::{self, Current, Span};
use portwright_core::trace::{self as core_trace, Event, FORMAT, Header, Line, Trace};

use super::uart::{Port, line_for, parse_duration, port_name, stop_on, warn_rx};
use crate::cli::Format;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;

/// How old a batch of meter samples may get before the dongle sends it.
const SAMPLES_BATCH_AGE: Duration = Duration::from_millis(50);

/// The reading interval on a firmware that takes no meter samples.
const EVERY_FALLBACK: Duration = Duration::from_millis(20);

#[derive(Debug, Subcommand)]
pub enum TraceCmd {
    /// Record the console and the meter on the dongle's clock: console lines on stdout, the trace to `--out`
    #[command(
        after_help = "Examples:\n  pw trace record --power-cycle --for 10s --out boot.jsonl\n  \
                            pw trace record --out run.jsonl          # until Ctrl-C\n  \
                            pw trace record --every 10ms --for 1h --out night.jsonl"
    )]
    Record(Record),
    /// Show a trace file: the current from each console line to the next, in the terminal or as an HTML page
    #[command(
        after_help = "Examples:\n  pw trace view boot.jsonl\n  pw trace view boot.jsonl --html boot.html"
    )]
    View(View),
}

#[derive(Debug, Args)]
pub struct Record {
    /// End after this much device time; without it, Ctrl-C ends the recording
    #[arg(long = "for", value_name = "DURATION", value_parser = parse_duration)]
    for_: Option<Duration>,
    /// Write the trace to this file (JSON lines), for `pw trace view`
    #[arg(long, short = 'o', value_name = "FILE")]
    out: Option<PathBuf>,
    /// One meter reading per interval, the mean of the samples in it, instead of every sample (about 1.6 kHz):
    /// smaller files for long runs
    #[arg(long, value_name = "DURATION", value_parser = parse_duration)]
    every: Option<Duration>,
    /// Which UART the console is on
    #[arg(long, value_enum, default_value = "plug")]
    port: Port,
    #[command(flatten)]
    line: super::uart::Line,
    /// Plug: drive SBU while the device has no VBUS from the dongle (it has its own supply)
    #[arg(long)]
    allow_back_feed: bool,
    /// Once the console and the meter listen, cycle VBUS (off for this long, 500 ms without a value), so the trace
    /// starts with the boot
    #[arg(long, value_name = "OFF", num_args = 0..=1, default_missing_value = "500ms", value_parser = parse_duration)]
    power_cycle: Option<Duration>,
}

#[derive(Debug, Args)]
pub struct View {
    /// The trace file `pw trace record --out` wrote
    #[arg(value_name = "FILE")]
    file: PathBuf,
    /// Write a self-contained HTML page (a plot of the current with the console lines, and the table) instead
    #[arg(long, value_name = "FILE")]
    html: Option<PathBuf>,
}

pub fn run(ctx: &Context, command: TraceCmd) -> anyhow::Result<ExitCode> {
    match command {
        TraceCmd::Record(args) => record(ctx, &args),
        TraceCmd::View(args) => view(ctx, &args),
    }
}

/// How the meter is read.
#[derive(Clone, Copy)]
enum Meter {
    Samples,
    Every(Duration),
}

impl Meter {
    fn describe(self) -> String {
        match self {
            Meter::Samples => "every sample".to_owned(),
            Meter::Every(d) => format!("every {}", format_value(d.as_secs_f64(), "s")),
        }
    }
}

fn record(ctx: &Context, args: &Record) -> anyhow::Result<ExitCode> {
    if ctx.format == Format::Json {
        anyhow::bail!("`trace record` streams data: use `--format text` or `--format jsonl`");
    }
    let side = Side::from(args.port);
    let mut file = match &args.out {
        Some(path) => Some(BufWriter::new(
            std::fs::File::create(ctx.host.path(path))
                .map_err(|e| anyhow::anyhow!("{}: {e}", path.display()))?,
        )),
        None => None,
    };
    let selector = super::selector(ctx)?;
    let mut out = Output::stdout(ctx);
    let (summary, meter) = super::runtime()?.block_on(async {
        let dongle = super::open(ctx, selector.as_ref()).await?;
        let mut config = line_for(&dongle, side, &args.line).await?;
        if args.allow_back_feed {
            config.prevent_back_feed = false;
        }
        let (set, mut port) = dongle.uart(side).open(config).await?;
        // the trace starts here on the dongle's clock, before any event it could take (CLI-74)
        let start = dongle.device().now().await?;
        // printed times count from it, as `pw trace view` counts them from the header's start
        let t0 = Some(start.to_f64()).filter(|s| s.is_finite());
        // `--every`: one reading per interval, the mean of the samples in it (API-71); every one arrives
        let every = args.every.unwrap_or(Duration::ZERO);
        let (mut observer, meter) = match dongle
            .meter()
            .observe_samples_every(every, SAMPLES_BATCH_AGE)
            .await
        {
            Ok(o) => (o, args.every.map_or(Meter::Samples, Meter::Every)),
            Err(e) if e.is_unimplemented() => {
                let fallback = args.every.unwrap_or(EVERY_FALLBACK);
                writeln!(
                    ctx.host.stderr.writer(),
                    "portwright: warning: this firmware takes no meter samples (feature meter-samples): \
                     a reading every {} instead",
                    format_value(fallback.as_secs_f64(), "s")
                )?;
                let cfg = PowerMeterObserve::default().reading(periodic(fallback));
                (dongle.meter().observe(cfg).await?, Meter::Every(fallback))
            }
            Err(e) => return Err(e.into()),
        };
        let header = Header {
            format: FORMAT,
            serial: Some(dongle.entry().serial.clone()),
            console: port_name(side).to_owned(),
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a baud rate the dongle set: positive, far below u32::MAX"
            )]
            baud: Some(set.baud_rate.to_f64().round() as u32),
            meter: meter.describe(),
            start_s: t0,
        };
        let header = Event::Header(header);
        if let Some(f) = file.as_mut() {
            header.write_to(f)?;
        }
        if ctx.format == Format::Jsonl {
            out.record(&Recorded(&header, None))?;
        }
        if let Some(off) = args.power_cycle {
            let off_ms = i32::try_from(off.as_millis()).unwrap_or(i32::MAX);
            dongle
                .plug()
                .vbus_cycle(ww_si::Second::milli(off_ms), false, None)
                .await?;
        }
        let options = RecordOptions {
            start,
            span: args.for_,
        };
        let summary = record::record(
            &mut port,
            &mut observer,
            options,
            |event| {
                if let Some(f) = file.as_mut() {
                    event.write_to(f).map_err(io_error)?;
                }
                if ctx.format == Format::Jsonl || matches!(event, Event::Line(_)) {
                    out.record(&Recorded(event, t0))
                        .map_err(|e| portwright_core::Error::Link(e.to_string()))?;
                }
                Ok(())
            },
            stop_on(None),
        )
        .await?;
        drop(port);
        drop(observer);
        dongle.close().await?;
        anyhow::Ok((summary, meter))
    })?;
    if let Some(mut f) = file {
        f.flush()?;
    }
    warn_rx(ctx, summary.lost_bytes, &summary.errors)?;
    report(ctx, &summary, meter, args.out.as_deref())?;
    if summary.end == End::Closed {
        anyhow::bail!(
            "the dongle closed the uart {} stream or the meter",
            port_name(side)
        );
    }
    Ok(ExitCode::Success)
}

fn io_error(e: io::Error) -> portwright_core::Error {
    portwright_core::Error::Link(format!("trace file: {e}"))
}

/// What the recording took and what it missed, on stderr.
fn report(ctx: &Context, s: &Summary, meter: Meter, out: Option<&Path>) -> io::Result<()> {
    let mut err = ctx.host.stderr.writer();
    if s.untimed > 0 {
        writeln!(
            err,
            "portwright: warning: {} event(s) came without the dongle's time and took the latest one: update the \
             firmware (`pw fw update`)",
            s.untimed
        )?;
    }
    if s.missed_readings > 0 {
        let hint = match meter {
            Meter::Samples => "; `--every 10ms` sends fewer",
            Meter::Every(_) => "; a longer `--every` sends fewer",
        };
        writeln!(
            err,
            "portwright: warning: {} meter reading(s) missed: the link was full{hint}",
            s.missed_readings
        )?;
    }
    if ctx.quiet {
        return Ok(());
    }
    let th = Theme::for_sink(ctx.color, &ctx.host.stderr);
    write!(
        err,
        "portwright: {} of device time, {} console line(s), {} meter reading(s) ({})",
        format_value(s.span_s, "s"),
        s.lines,
        s.readings,
        meter.describe(),
    )?;
    match out {
        Some(path) => writeln!(
            err,
            "\nportwright: {} {}",
            th.dim("next:"),
            th.key(format!("pw trace view {}", path.display()))
        ),
        None => writeln!(err),
    }
}

/// One event of `trace record`: a console line with its time since the start, or with `--format jsonl` the record
/// the trace file has.
struct Recorded<'a>(&'a Event, Option<f64>);

impl Render for Recorded<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        match self.0 {
            Event::Line(Line { t_s, text }) => {
                let t = t_s - self.1.unwrap_or(*t_s);
                writeln!(out, "{}  {text}", th.dim(format!("{t:>9.3} s")))
            }
            _ => Ok(()),
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::to_value(self.0).expect("an event is plain data that always serializes")
    }
}

fn view(ctx: &Context, args: &View) -> anyhow::Result<ExitCode> {
    let path = ctx.host.path(&args.file);
    let file =
        std::fs::File::open(&path).map_err(|e| anyhow::anyhow!("{}: {e}", args.file.display()))?;
    let trace = Trace::read(BufReader::new(file))
        .map_err(|e| anyhow::anyhow!("{}: {e}", args.file.display()))?;
    if let Some(html) = &args.html {
        let title = args.file.file_name().map_or_else(
            || args.file.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
        std::fs::write(
            ctx.host.path(html),
            core_trace::html::render(&trace, &title),
        )
        .map_err(|e| anyhow::anyhow!("{}: {e}", html.display()))?;
        if !ctx.quiet {
            writeln!(
                ctx.host.stderr.writer(),
                "portwright: page written to {}",
                html.display()
            )?;
        }
        return Ok(ExitCode::Success);
    }
    Output::stdout(ctx).emit(&Spans::of(&trace))?;
    Ok(ExitCode::Success)
}

/// The spans of a trace, times from its start, and the whole trace's current.
struct Spans {
    header: Header,
    spans: Vec<Span>,
    start_s: f64,
    span_s: f64,
    total: Current,
}

impl Spans {
    fn of(trace: &Trace) -> Self {
        let start_s = trace.start_s().unwrap_or(0.0);
        Spans {
            header: trace.header.clone(),
            spans: spans::spans(trace),
            start_s,
            span_s: trace.end_s().unwrap_or(start_s) - start_s,
            total: spans::total(trace),
        }
    }
}

/// `seconds` rounded to the µs the dongle's clock counts in, without the float noise of a difference.
fn micros(seconds: f64) -> f64 {
    (seconds * 1e6).round() / 1e6
}

/// `value` with its unit, `-` without a value.
fn or_dash(value: Option<f64>, unit: &str) -> String {
    value.map_or_else(|| "-".to_owned(), |v| format_value(v, unit))
}

/// `value` to 9 significant digits, past what the meter resolves: a sum's float noise (`4.239000000000474e-6`) gone.
fn significant(value: f64) -> f64 {
    format!("{value:.8e}")
        .parse()
        .expect("an f64 formatted with `{:e}` parses")
}

fn current_json(c: &Current) -> serde_json::Value {
    serde_json::json!({
        "charge_c": significant(c.charge_c),
        "mean_a": c.mean_a.map(significant),
        "peak_a": c.peak_a,
    })
}

impl Render for Spans {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(
            out,
            "{} {} of device time, {} console line(s), meter {}",
            th.heading("trace:"),
            format_value(self.span_s, "s"),
            self.spans.iter().filter(|s| s.text.is_some()).count(),
            self.header.meter
        )?;
        writeln!(
            out,
            "{}",
            th.dim(format!(
                "{:>9}  {:>8}  {:>8}  {:>8}  {:>8}  console line",
                "t", "span", "mean", "peak", "charge"
            ))
        )?;
        for s in &self.spans {
            writeln!(
                out,
                "{}  {:>8}  {:>8}  {:>8}  {:>8}  {}",
                th.dim(format!("{:>7.3} s", s.t_s - self.start_s)),
                format_value(s.duration_s(), "s"),
                or_dash(s.current.mean_a, "A"),
                or_dash(s.current.peak_a, "A"),
                format_value(s.current.charge_c, "C"),
                match &s.text {
                    Some(text) => text.clone(),
                    None => th.dim("(before the first line)").to_string(),
                }
            )?;
        }
        writeln!(
            out,
            "{}  {:>8}  {:>8}  {:>8}  {:>8}",
            th.heading(format!("{:>9}", "total")),
            format_value(self.span_s, "s"),
            or_dash(self.total.mean_a, "A"),
            or_dash(self.total.peak_a, "A"),
            format_value(self.total.charge_c, "C"),
        )
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "header": self.header,
            "span_s": micros(self.span_s),
            "total": current_json(&self.total),
            "spans": self.spans.iter().map(|s| self.span_json(s)).collect::<Vec<_>>(),
        })
    }

    fn jsonl(&self) -> Vec<serde_json::Value> {
        self.spans.iter().map(|s| self.span_json(s)).collect()
    }
}

impl Spans {
    fn span_json(&self, s: &Span) -> serde_json::Value {
        let mut v = current_json(&s.current);
        v["t_s"] = serde_json::json!(micros(s.t_s - self.start_s));
        v["span_s"] = serde_json::json!(micros(s.duration_s()));
        // `null` for the span before the first line
        v["text"] = serde_json::json!(s.text);
        v
    }
}
