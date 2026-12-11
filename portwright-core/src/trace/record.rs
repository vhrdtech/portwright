//! Records a trace: the console's lines and the meter's readings, each at the device time the dongle took it, until
//! a span of device time has passed or `stop` resolves.

use std::future::Future;
use std::time::Duration;

use wire_weaver_client::StreamEvent;
use wire_weaver_client::observe::ObserveEvent;
use ww_si::Second;
use ww_uart::RxChunkOwned;

use super::{Event, Line, Reading};
use crate::api::MeterReading;
use crate::client::observe::{Observer, PowerMeterUpdate};
use crate::console::{MonitorSplitter, RxErrors};
use crate::error::{Error, Result};
use crate::levels::UartPort;

/// How long a trace runs: a span of device time, or until `stop`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RecordOptions {
    /// Ends once an event comes this long after the first one, on the dongle's clock; `None` runs until `stop`.
    pub span: Option<Duration>,
}

/// Why a recording ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// [RecordOptions::span] of device time passed.
    Span,
    /// `stop` resolved.
    Stopped,
    /// The console stream or the meter observation closed, or the dongle went away.
    Closed,
}

/// What a recording took.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Summary {
    pub end: End,
    /// Console lines recorded.
    pub lines: u64,
    /// Meter readings recorded.
    pub readings: u64,
    /// Device time from the first event to the last, s.
    pub span_s: f64,
    /// Console bytes the dongle received but could not deliver.
    pub lost_bytes: u64,
    /// Meter readings the dongle or the host dropped.
    pub missed_readings: u64,
    /// Events that came without a device time and took the latest one seen instead: a firmware without FW-75.
    pub untimed: u64,
    pub errors: RxErrors,
}

/// Most console lines held while the meter's first reading is on its way; older ones are dropped.
const LINES_HELD_MAX: usize = 1_024;

/// Records `port`'s received lines and `meter`'s readings, each event to `on_event` as it arrives (two streams:
/// not sorted across them, [super::Trace::push] sorts). Lines still without a line end are handed over at the end.
///
/// The trace starts at the meter's first reading: the meter reads all the time, so its first reading is when the
/// recording began on the dongle's clock. A reading comes in a batch some time after it was taken, so lines that
/// arrive first wait for it; a line from before it is dropped.
///
/// With a span, the trace holds every line and every reading before its end, whichever stream reaches the end
/// first: a line past the end closes the console, and the meter is read on until a reading is past it too; a
/// reading past the end takes the lines already received, without waiting, and ends the recording. The meter's
/// batches come late, so a reading past the end is the later of the two on a dongle; on a mock every line before
/// it was sent first.
///
/// # Errors
///
/// When either stream fails, or `on_event` does.
pub async fn record(
    port: &mut UartPort,
    meter: &mut Observer<PowerMeterUpdate>,
    options: RecordOptions,
    on_event: impl FnMut(&Event) -> Result<()>,
    stop: impl Future<Output = ()>,
) -> Result<Summary> {
    tokio::pin!(stop);
    let mut rec = Recorder::new(options.span, on_event);
    let end = loop {
        tokio::select! {
            event = port.rx.recv_event(), if !rec.console_done => {
                let event = event.map_err(|e| Error::Link(format!("uart rx: {e}")))?;
                if rec.console(event)? == Flow::Closed {
                    break End::Closed;
                }
            }
            event = meter.recv_event() => {
                let event = event.map_err(|e| Error::Link(format!("meter: {e}")))?;
                if rec.meter(event)? == Flow::Closed {
                    break End::Closed;
                }
                if rec.meter_done {
                    // lines received before the meter passed the end, without moving a mock's clock
                    while !rec.console_done
                        && let Some(event) = port
                            .rx
                            .try_recv_event()
                            .map_err(|e| Error::Link(format!("uart rx: {e}")))?
                    {
                        if rec.console(event)? == Flow::Closed {
                            break;
                        }
                    }
                    break End::Span;
                }
            }
            () = &mut stop => break End::Stopped,
        }
    };
    rec.finish(end)
}

/// Whether a stream goes on after an event.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Flow {
    Open,
    Closed,
}

/// What a recording took so far, and where each stream stands against the span.
struct Recorder<F> {
    clock: Clock,
    splitter: MonitorSplitter,
    /// Lines that came before the meter's first reading.
    held: Vec<Line>,
    on_event: F,
    first_s: Option<f64>,
    last_s: Option<f64>,
    summary: Summary,
    /// A line past the span came: the console's part of the trace is complete.
    console_done: bool,
    /// A reading past the span came: the meter's part of the trace is complete.
    meter_done: bool,
}

impl<F: FnMut(&Event) -> Result<()>> Recorder<F> {
    fn new(span: Option<Duration>, on_event: F) -> Self {
        Recorder {
            clock: Clock::new(span),
            splitter: MonitorSplitter::default(),
            held: Vec::new(),
            on_event,
            first_s: None,
            last_s: None,
            summary: Summary {
                end: End::Closed,
                lines: 0,
                readings: 0,
                span_s: 0.0,
                lost_bytes: 0,
                missed_readings: 0,
                untimed: 0,
                errors: RxErrors::default(),
            },
            console_done: false,
            meter_done: false,
        }
    }

    /// Takes one event of the console's stream.
    fn console(&mut self, event: StreamEvent<RxChunkOwned, Second>) -> Result<Flow> {
        match event {
            StreamEvent::Item { value, t, .. } => {
                self.summary.errors.add(value.flags.as_ref());
                let t_us = t.and_then(|t| micros(&t));
                self.chunk(t_us, &value.bytes.into_inner())?;
            }
            StreamEvent::Gap { units, .. } => self.summary.lost_bytes += units,
            StreamEvent::Closed | StreamEvent::Disconnected => return Ok(Flow::Closed),
            _ => {}
        }
        Ok(Flow::Open)
    }

    /// The console's `bytes`, received at `t_us`.
    fn chunk(&mut self, t_us: Option<i64>, bytes: &[u8]) -> Result<()> {
        for text in self.splitter.feed(ww_uart::MonitorLine::A, t_us, bytes) {
            let t = text.t_us.map(|us| us as f64 / 1e6);
            let Some(t_s) = self.clock.time(t, &mut self.summary) else {
                continue;
            };
            let line = Line {
                t_s,
                text: text.text,
            };
            if !self.clock.started {
                if self.held.len() == LINES_HELD_MAX {
                    self.held.remove(0);
                }
                self.held.push(line);
                continue;
            }
            if self.clock.is_over(t_s) {
                self.console_done = true;
                break;
            }
            self.line(line)?;
        }
        Ok(())
    }

    /// Takes one event of the meter's observation.
    fn meter(&mut self, event: ObserveEvent<PowerMeterUpdate>) -> Result<Flow> {
        match event {
            ObserveEvent::Update(u) => {
                self.summary.missed_readings += u64::from(u.missed);
                let Some(batch) = u.value.reading else {
                    return Ok(Flow::Open);
                };
                let rows = batch
                    .into_samples(u.t, u.sample_times.as_deref())
                    .map_err(|e| Error::Link(format!("meter samples: {e}")))?;
                self.readings(
                    rows.into_iter()
                        .map(|(r, t)| (r, t.as_ref().map(Second::to_f64))),
                )?;
            }
            ObserveEvent::Dropped { events } => self.summary.missed_readings += events,
            ObserveEvent::Ended => return Ok(Flow::Closed),
            ObserveEvent::Disconnected | ObserveEvent::Resumed => {}
        }
        Ok(Flow::Open)
    }

    /// The meter's readings, each at its device time in s.
    fn readings(
        &mut self,
        rows: impl IntoIterator<Item = (MeterReading, Option<f64>)>,
    ) -> Result<()> {
        for (r, t) in rows {
            if !self.clock.started {
                self.start(t, &r)?;
                continue;
            }
            let Some(t_s) = self.clock.time(t, &mut self.summary) else {
                continue;
            };
            if self.clock.is_over(t_s) {
                self.meter_done = true;
                break;
            }
            self.reading(t_s, &r)?;
        }
        Ok(())
    }

    /// The meter's first reading `r`, at `t`: the start, then the lines that waited for it.
    fn start(&mut self, t: Option<f64>, r: &MeterReading) -> Result<()> {
        self.clock
            .start(t.or_else(|| self.held.first().map(|l| l.t_s)));
        if let Some(t_s) = self.clock.time(t, &mut self.summary) {
            self.reading(t_s, r)?;
        }
        for line in std::mem::take(&mut self.held) {
            if self.clock.time(Some(line.t_s), &mut self.summary).is_none() {
                continue;
            }
            if self.clock.is_over(line.t_s) {
                self.console_done = true;
                break;
            }
            self.line(line)?;
        }
        Ok(())
    }

    /// The summary of a recording that ended for `end`; without a span's end, the held lines and the lines still
    /// without a line end go to `on_event` first.
    fn finish(mut self, end: End) -> Result<Summary> {
        if end != End::Span {
            // without a reading from the meter, the lines are all there is
            for line in std::mem::take(&mut self.held) {
                self.line(line)?;
            }
            for text in self.splitter.finish() {
                let t = text.t_us.map(|us| us as f64 / 1e6);
                if let Some(t_s) = self.clock.time(t, &mut self.summary) {
                    self.line(Line {
                        t_s,
                        text: text.text,
                    })?;
                }
            }
        }
        self.summary.end = end;
        self.summary.span_s = match (self.first_s, self.last_s) {
            (Some(first), Some(last)) => last - first,
            _ => 0.0,
        };
        Ok(self.summary)
    }

    fn line(&mut self, line: Line) -> Result<()> {
        self.covers(line.t_s);
        self.summary.lines += 1;
        (self.on_event)(&Event::Line(line))
    }

    fn reading(&mut self, t_s: f64, r: &MeterReading) -> Result<()> {
        self.covers(t_s);
        self.summary.readings += 1;
        (self.on_event)(&Event::Meter(reading(t_s, r)))
    }

    fn covers(&mut self, t_s: f64) {
        self.first_s = Some(self.first_s.map_or(t_s, |f| f.min(t_s)));
        self.last_s = Some(self.last_s.map_or(t_s, |l| l.max(t_s)));
    }
}

fn reading(t_s: f64, r: &MeterReading) -> Reading {
    Reading {
        t_s,
        vbus_v: r.vbus_in.to_f64(),
        current_a: r.current.to_f64(),
    }
}

/// `t` in whole µs.
fn micros(t: &Second) -> Option<i64> {
    t.to_in::<i64>(
        ww_si::Prefix::Micro,
        ww_si::Rounding::Floor,
        ww_si::Overflow::Checked,
    )
}

/// The recording's view of the device clock: where it started, the latest time seen, and the end.
struct Clock {
    span_s: Option<f64>,
    /// The meter's first reading came: events before [Clock::first_s] are dropped from now on.
    started: bool,
    first_s: Option<f64>,
    latest_s: Option<f64>,
}

impl Clock {
    fn new(span: Option<Duration>) -> Self {
        Clock {
            span_s: span.map(|s| s.as_secs_f64()),
            started: false,
            first_s: None,
            latest_s: None,
        }
    }

    /// The trace starts at `first_s`; `None` (a firmware without device time) at the first time seen.
    fn start(&mut self, first_s: Option<f64>) {
        self.started = true;
        self.first_s = first_s;
    }

    /// The time an event gets: its own, or the latest seen for one without (counted). `None` before any time, and
    /// once started for an event before the start.
    fn time(&mut self, t_s: Option<f64>, summary: &mut Summary) -> Option<f64> {
        let t_s = match t_s {
            Some(t) => t,
            None => {
                summary.untimed += 1;
                self.latest_s?
            }
        };
        if self.started && t_s < *self.first_s.get_or_insert(t_s) {
            return None;
        }
        self.latest_s = Some(self.latest_s.map_or(t_s, |l| l.max(t_s)));
        Some(t_s)
    }

    /// `t_s` is past the span: the recording ends before it.
    fn is_over(&self, t_s: f64) -> bool {
        matches!((self.first_s, self.span_s), (Some(first), Some(span)) if t_s - first >= span)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary() -> Summary {
        Summary {
            end: End::Closed,
            lines: 0,
            readings: 0,
            span_s: 0.0,
            lost_bytes: 0,
            missed_readings: 0,
            untimed: 0,
            errors: RxErrors::default(),
        }
    }

    #[test]
    fn clock_ends_after_the_span() {
        let mut s = summary();
        let mut clock = Clock::new(Some(Duration::from_secs(2)));
        assert_eq!(clock.time(None, &mut s), None, "no time seen yet");
        assert_eq!(
            clock.time(Some(9.9), &mut s),
            Some(9.9),
            "before the start: held"
        );
        clock.start(Some(10.0));
        assert_eq!(
            clock.time(Some(9.9), &mut s),
            None,
            "before the start: dropped"
        );
        assert_eq!(clock.time(Some(10.0), &mut s), Some(10.0));
        assert!(!clock.is_over(10.0));
        assert_eq!(clock.time(None, &mut s), Some(10.0));
        assert_eq!(s.untimed, 2);
        assert_eq!(clock.time(Some(11.5), &mut s), Some(11.5));
        assert!(!clock.is_over(11.5));
        assert_eq!(clock.time(Some(12.5), &mut s), Some(12.5));
        assert!(clock.is_over(12.5));
    }

    /// One event as it reaches the host: a console chunk at a device time in ms, or a meter batch of readings
    /// at device times in ms.
    #[derive(Clone)]
    enum Arrival {
        Console(i64, &'static str),
        Meter(Vec<i64>),
    }

    /// Feeds `arrivals` to a recording of 1 s as [record] takes them: the console until a line past the end, the
    /// meter until a reading past the end, then the console chunks still queued. Answers the summary and the
    /// events, sorted by time.
    fn recorded(arrivals: &[Arrival]) -> (Summary, Vec<(i64, String)>) {
        let mut events = Vec::new();
        let mut rec = Recorder::new(Some(Duration::from_secs(1)), |e: &Event| {
            events.push(match e {
                Event::Line(l) => ((l.t_s * 1e3).round() as i64, l.text.clone()),
                Event::Meter(r) => ((r.t_s * 1e3).round() as i64, "reading".to_owned()),
                Event::Header(_) | Event::Unknown => {
                    unreachable!("record hands over lines and readings only")
                }
            });
            Ok(())
        });
        let r = MeterReading {
            vbus_in: crate::api::Volt::milli(5_000),
            current: crate::api::Ampere::milli(1),
        };
        let mut queued = arrivals.iter();
        for arrival in queued.by_ref() {
            match arrival {
                Arrival::Console(_, _) if rec.console_done => {}
                Arrival::Console(t_ms, text) => {
                    rec.chunk(Some(t_ms * 1_000), text.as_bytes()).unwrap()
                }
                Arrival::Meter(ts) => {
                    rec.readings(ts.iter().map(|t| (r.clone(), Some(*t as f64 / 1e3))))
                        .unwrap();
                    if rec.meter_done {
                        break;
                    }
                }
            }
        }
        for arrival in queued {
            if let Arrival::Console(t_ms, text) = arrival
                && !rec.console_done
            {
                rec.chunk(Some(t_ms * 1_000), text.as_bytes()).unwrap();
            }
        }
        let summary = rec.finish(End::Span).unwrap();
        events.sort();
        (summary, events)
    }

    /// The meter's batches of 32 readings, one every ms from 0, as a dongle sends them.
    fn batches(until_ms: i64) -> Vec<Arrival> {
        (0..until_ms)
            .collect::<Vec<_>>()
            .chunks(32)
            .map(|ts| Arrival::Meter(ts.to_vec()))
            .collect()
    }

    /// A line just before the end and one past it, and the batch with the last readings before the end in between:
    /// whichever stream the host takes first near the end, the trace is the same (a book transcript on a loaded
    /// machine had 15 readings or the last line fewer).
    #[test]
    fn either_stream_first_gives_the_same_trace() {
        let lines = [
            Arrival::Console(500, "half\r\n"),
            Arrival::Console(999, "last\r\n"),
            Arrival::Console(1_010, "past\r\n"),
        ];
        let meter = batches(1_056);
        // in device time: each batch after its last reading, a line at its time
        let mut in_order: Vec<(i64, Arrival)> = lines
            .iter()
            .map(|a| match a {
                Arrival::Console(t, _) => (*t, a.clone()),
                Arrival::Meter(_) => unreachable!("lines only"),
            })
            .collect();
        for b in &meter {
            if let Arrival::Meter(ts) = b {
                in_order.push((*ts.last().unwrap(), b.clone()));
            }
        }
        in_order.sort_by_key(|(t, _)| *t);
        let in_order: Vec<Arrival> = in_order.into_iter().map(|(_, a)| a).collect();
        let console_first: Vec<Arrival> = lines.iter().chain(&meter).cloned().collect();
        let meter_first: Vec<Arrival> = meter.iter().chain(&lines).cloned().collect();
        let (summary, events) = recorded(&in_order);
        assert_eq!(summary.end, End::Span);
        assert_eq!(summary.lines, 2, "{events:?}");
        assert_eq!(summary.readings, 1_000, "every reading before the end");
        assert_eq!(summary.span_s, 0.999);
        for (name, arrivals) in [
            ("console first", console_first),
            ("meter first", meter_first),
        ] {
            let (s, e) = recorded(&arrivals);
            assert_eq!(s, summary, "{name}");
            assert_eq!(e, events, "{name}");
        }
    }

    #[test]
    fn a_clock_without_a_start_time_takes_the_first() {
        let mut s = summary();
        let mut clock = Clock::new(None);
        clock.start(None);
        assert_eq!(clock.time(Some(3.0), &mut s), Some(3.0));
        assert_eq!(clock.time(Some(2.0), &mut s), None);
    }
}
