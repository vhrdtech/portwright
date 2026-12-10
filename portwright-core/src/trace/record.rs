//! Records a trace: the console's lines and the meter's readings, each at the device time the dongle took it, until
//! a span of device time has passed or `stop` resolves.

use std::future::Future;
use std::time::Duration;

use wire_weaver_client::StreamEvent;
use wire_weaver_client::observe::ObserveEvent;
use ww_si::Second;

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
    let mut clock = Clock::new(options.span);
    let mut splitter = MonitorSplitter::default();
    let mut held: Vec<Line> = Vec::new();
    let mut emit = Emit {
        on_event,
        first_s: None,
        last_s: None,
    };
    let mut summary = Summary {
        end: End::Closed,
        lines: 0,
        readings: 0,
        span_s: 0.0,
        lost_bytes: 0,
        missed_readings: 0,
        untimed: 0,
        errors: RxErrors::default(),
    };
    let end = loop {
        tokio::select! {
            event = port.rx.recv_event() => {
                match event.map_err(|e| Error::Link(format!("uart rx: {e}")))? {
                    StreamEvent::Item { value, t, .. } => {
                        summary.errors.add(value.flags.as_ref());
                        let t_us = t.and_then(|t| micros(&t));
                        let bytes = value.bytes.into_inner();
                        for text in splitter.feed(ww_uart::MonitorLine::A, t_us, &bytes) {
                            let Some(t_s) = clock.time(text.t_us.map(|us| us as f64 / 1e6), &mut summary) else {
                                continue;
                            };
                            let line = Line { t_s, text: text.text };
                            if !clock.started {
                                if held.len() == LINES_HELD_MAX {
                                    held.remove(0);
                                }
                                held.push(line);
                                continue;
                            }
                            if clock.is_over(t_s) {
                                break;
                            }
                            emit.line(line, &mut summary)?;
                        }
                        if clock.over {
                            break End::Span;
                        }
                    }
                    StreamEvent::Gap { units, .. } => summary.lost_bytes += units,
                    StreamEvent::Closed | StreamEvent::Disconnected => break End::Closed,
                    _ => {}
                }
            }
            event = meter.recv_event() => {
                match event.map_err(|e| Error::Link(format!("meter: {e}")))? {
                    ObserveEvent::Update(u) => {
                        summary.missed_readings += u64::from(u.missed);
                        let Some(batch) = u.value.reading else { continue };
                        let rows = batch
                            .into_samples(u.t, u.sample_times.as_deref())
                            .map_err(|e| Error::Link(format!("meter samples: {e}")))?;
                        for (r, t) in rows {
                            let t = t.as_ref().map(Second::to_f64);
                            if !clock.started {
                                // the start, then the lines that waited for it
                                clock.start(t.or_else(|| held.first().map(|l| l.t_s)));
                                if let Some(t_s) = clock.time(t, &mut summary) {
                                    emit.reading(t_s, &r, &mut summary)?;
                                }
                                for line in held.drain(..) {
                                    let kept = clock.time(Some(line.t_s), &mut summary).is_some();
                                    if kept && !clock.is_over(line.t_s) {
                                        emit.line(line, &mut summary)?;
                                    }
                                }
                                continue;
                            }
                            let Some(t_s) = clock.time(t, &mut summary) else {
                                continue;
                            };
                            if clock.is_over(t_s) {
                                break;
                            }
                            emit.reading(t_s, &r, &mut summary)?;
                        }
                        if clock.over {
                            break End::Span;
                        }
                    }
                    ObserveEvent::Dropped { events } => summary.missed_readings += events,
                    ObserveEvent::Ended => break End::Closed,
                    ObserveEvent::Disconnected | ObserveEvent::Resumed => {}
                }
            }
            () = &mut stop => break End::Stopped,
        }
    };
    summary.end = end;
    if end != End::Span {
        // without a reading from the meter, the lines are all there is
        for line in held {
            emit.line(line, &mut summary)?;
        }
        for text in splitter.finish() {
            if let Some(t_s) = clock.time(text.t_us.map(|us| us as f64 / 1e6), &mut summary) {
                let line = Line {
                    t_s,
                    text: text.text,
                };
                emit.line(line, &mut summary)?;
            }
        }
    }
    summary.span_s = match (emit.first_s, emit.last_s) {
        (Some(first), Some(last)) => last - first,
        _ => 0.0,
    };
    Ok(summary)
}

/// Hands the recorded events to `on_event`, counting them and the device time they cover.
struct Emit<F> {
    on_event: F,
    first_s: Option<f64>,
    last_s: Option<f64>,
}

impl<F: FnMut(&Event) -> Result<()>> Emit<F> {
    fn line(&mut self, line: Line, summary: &mut Summary) -> Result<()> {
        self.covers(line.t_s);
        summary.lines += 1;
        (self.on_event)(&Event::Line(line))
    }

    fn reading(&mut self, t_s: f64, r: &MeterReading, summary: &mut Summary) -> Result<()> {
        self.covers(t_s);
        summary.readings += 1;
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
    over: bool,
}

impl Clock {
    fn new(span: Option<Duration>) -> Self {
        Clock {
            span_s: span.map(|s| s.as_secs_f64()),
            started: false,
            first_s: None,
            latest_s: None,
            over: false,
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
    fn is_over(&mut self, t_s: f64) -> bool {
        let over =
            matches!((self.first_s, self.span_s), (Some(first), Some(span)) if t_s - first >= span);
        self.over |= over;
        over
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
        assert!(clock.over);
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
