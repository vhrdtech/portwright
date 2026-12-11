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

/// Where a trace starts on the dongle's clock, and how long it runs: a span of device time, or until `stop`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RecordOptions {
    /// The device time the recording began (`Device::now` read before subscribing): events taken before it are
    /// left out.
    pub start: Second,
    /// Ends once an event comes this long after `start`, on the dongle's clock; `None` runs until `stop`.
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
    /// Device time from the start to the last event, s.
    pub span_s: f64,
    /// Console bytes the dongle received but could not deliver.
    pub lost_bytes: u64,
    /// Meter readings the dongle or the host dropped.
    pub missed_readings: u64,
    /// Events that came without a device time and took the latest one seen instead: a firmware without FW-75.
    pub untimed: u64,
    pub errors: RxErrors,
}

/// Records `port`'s received lines and `meter`'s readings, each event to `on_event` as it arrives (two streams:
/// not sorted across them, [super::Trace::push] sorts). Lines still without a line end are handed over at the end.
///
/// The trace starts at [RecordOptions::start]. A stream can still carry events from before it, such as the meter
/// samples an earlier observer left unsent; they are left out. A start older than an event by more than half the
/// device's 32-bit µs clock (35.8 min) reads as after it.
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
    let mut rec = Recorder::new(&options, on_event);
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
    fn new(options: &RecordOptions, on_event: F) -> Self {
        Recorder {
            clock: Clock::new(&options.start, options.span),
            splitter: MonitorSplitter::default(),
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
            if self.clock.is_over(t_s) {
                self.console_done = true;
                break;
            }
            self.line(Line {
                t_s,
                text: text.text,
            })?;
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

    /// The summary of a recording that ended for `end`; without a span's end, the lines still without a line end
    /// go to `on_event` first.
    fn finish(mut self, end: End) -> Result<Summary> {
        if end != End::Span {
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
            (Some(first), Some(last)) => last - self.clock.start_s.min(first),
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
///
/// Each stream gives its times on its own scale: the device's 32-bit µs unwrapped from the first time it saw.
/// The start is full width (`clock.now`); at the first timed event the clock finds the start on the streams' scale
/// by its low 32 bits, and from then on gives every time full width, as `clock.now` counts.
struct Clock {
    span_s: Option<f64>,
    /// [RecordOptions::start], s; the first event's time without `start_us`.
    start_s: f64,
    /// The start in wrapping µs, as the device stamps events; `None` for a time that is not a finite number: the
    /// trace then starts at the first event.
    start_us: Option<u32>,
    /// What a stream's time adds to be full width, from the first timed event.
    offset_s: Option<f64>,
    latest_s: Option<f64>,
}

impl Clock {
    fn new(start: &Second, span: Option<Duration>) -> Self {
        let start_us = start.to_in::<u32>(
            ww_si::Prefix::Micro,
            ww_si::Rounding::Floor,
            ww_si::Overflow::Wrap,
        );
        Clock {
            span_s: span.map(|s| s.as_secs_f64()),
            start_s: start.to_f64(),
            start_us,
            offset_s: None,
            latest_s: None,
        }
    }

    /// The full-width time an event gets: its own, or the latest seen for one without (counted). `None` before any
    /// time, and for an event before the start.
    fn time(&mut self, t_s: Option<f64>, summary: &mut Summary) -> Option<f64> {
        let Some(t_s) = t_s else {
            summary.untimed += 1;
            return self.latest_s;
        };
        let offset_s = match self.offset_s {
            Some(offset_s) => offset_s,
            None => {
                let offset_s = match self.start_us {
                    Some(start_us) => self.start_s - (t_s - since_s(t_s, start_us)),
                    None => {
                        self.start_s = t_s;
                        0.0
                    }
                };
                self.offset_s = Some(offset_s);
                offset_s
            }
        };
        let t_s = t_s + offset_s;
        // half a µs: an event at the start stays in, whatever the rounding of the sums
        if t_s < self.start_s - 0.5e-6 {
            return None;
        }
        self.latest_s = Some(self.latest_s.map_or(t_s, |l| l.max(t_s)));
        Some(t_s)
    }

    /// `t_s` (full width) is past the span: the recording ends before it.
    fn is_over(&self, t_s: f64) -> bool {
        self.span_s.is_some_and(|span| t_s - self.start_s >= span)
    }
}

/// How long after `start_us` the device took an event at `t_s` (negative: before it), by the device's wrapping
/// 32-bit µs: right within 35.8 min either way.
fn since_s(t_s: f64, start_us: u32) -> f64 {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the low 32 bits of the µs count, as the device's wrapping clock has them"
    )]
    let t_us = (t_s * 1e6).round() as i64 as u32;
    #[expect(
        clippy::cast_possible_wrap,
        reason = "a wrapping difference read as signed: before or after"
    )]
    let delta_us = t_us.wrapping_sub(start_us) as i32;
    f64::from(delta_us) / 1e6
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
        let mut clock = Clock::new(&Second::micro(10_000_000_u32), Some(Duration::from_secs(2)));
        assert_eq!(clock.time(None, &mut s), None, "no time seen yet");
        assert_eq!(clock.time(Some(9.9), &mut s), None, "before the start");
        assert_eq!(clock.time(Some(10.0), &mut s), Some(10.0));
        assert!(!clock.is_over(10.0));
        assert_eq!(clock.time(None, &mut s), Some(10.0));
        assert_eq!(s.untimed, 2);
        assert_eq!(clock.time(Some(11.5), &mut s), Some(11.5));
        assert!(!clock.is_over(11.5));
        assert_eq!(clock.time(Some(12.5), &mut s), Some(12.5));
        assert!(clock.is_over(12.5));
    }

    /// The first event a stream gives is older than the start (CLI-74), and the device's 32-bit µs clock wraps
    /// between them: the stream's times count on from that event, the start is full width.
    #[test]
    fn clock_starts_at_its_start_across_a_wrap() {
        const WRAP_US: u64 = 1 << 32;
        let mut s = summary();
        // 1 s before the third wrap of the dongle's clock
        let start = Second::micro(3 * WRAP_US + WRAP_US - 1_000_000);
        let mut clock = Clock::new(&start, Some(Duration::from_secs(2)));
        // the stream saw its first time 3 s before the start: its scale is the low 32 bits from there
        let full_s = |stream_us: u64| (3 * WRAP_US + stream_us) as f64 / 1e6;
        let stale_s = (WRAP_US - 4_000_000) as f64 / 1e6;
        assert_eq!(
            clock.time(Some(stale_s), &mut s),
            None,
            "a sample left from before"
        );
        let start_s = (WRAP_US - 1_000_000) as f64 / 1e6;
        assert_eq!(
            clock.time(Some(start_s), &mut s),
            Some(full_s(WRAP_US - 1_000_000))
        );
        let after_wrap_s = (WRAP_US + 500_000) as f64 / 1e6;
        let t = clock
            .time(Some(after_wrap_s), &mut s)
            .expect("after the start");
        assert!((t - full_s(WRAP_US + 500_000)).abs() < 1e-6, "{t}");
        assert!(!clock.is_over(t));
        assert!(clock.is_over(full_s(WRAP_US + 1_000_000)));
        assert_eq!(s.untimed, 0);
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
        let options = RecordOptions {
            start: Second::micro(0_u32),
            span: Some(Duration::from_secs(1)),
        };
        let mut rec = Recorder::new(&options, |e: &Event| {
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
    fn a_start_in_float_seconds_is_read_in_microseconds() {
        let mut s = summary();
        let mut clock = Clock::new(&Second::new(ww_si::Prefix::Unit, 1.5_f32), None);
        assert_eq!(clock.time(Some(1.0), &mut s), None);
        assert_eq!(clock.time(Some(2.0), &mut s), Some(2.0));
    }
}
