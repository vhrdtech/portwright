//! A trace cut at its console lines: what the current did from each line to the next. A reading holds until the
//! next one, so the charge of a span is the sum of each reading's current over the time it held inside the span.

use super::{Reading, Trace};

/// One console line and the current from it to the next line (or the end of the trace).
#[derive(Clone, Debug, PartialEq)]
pub struct Span {
    /// Device time of the line, s.
    pub t_s: f64,
    /// Device time of the next line, or the end of the trace, s.
    pub end_s: f64,
    pub text: String,
    /// The current over the span.
    pub current: Current,
}

/// What the current did over a stretch of time.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Current {
    /// Charge into the device under test, C.
    pub charge_c: f64,
    /// Mean current over the time readings cover, A; `None` when none does.
    pub mean_a: Option<f64>,
    /// Highest reading, A; `None` without a reading.
    pub peak_a: Option<f64>,
}

impl Span {
    /// How long the span lasts, s.
    pub fn duration_s(&self) -> f64 {
        self.end_s - self.t_s
    }
}

/// The trace's spans, one per console line, by time.
pub fn spans(trace: &Trace) -> Vec<Span> {
    let Some(trace_end) = trace.end_s() else {
        return Vec::new();
    };
    trace
        .lines
        .iter()
        .enumerate()
        .map(|(i, line)| {
            let end_s = trace.lines.get(i + 1).map_or(trace_end, |next| next.t_s);
            Span {
                t_s: line.t_s,
                end_s,
                text: line.text.clone(),
                current: current_between(&trace.readings, line.t_s, end_s),
            }
        })
        .collect()
}

/// The current over the whole trace.
pub fn total(trace: &Trace) -> Current {
    match (trace.start_s(), trace.end_s()) {
        (Some(start), Some(end)) => current_between(&trace.readings, start, end),
        _ => Current::default(),
    }
}

/// The current from `from_s` to `to_s`, readings sorted by time.
pub fn current_between(readings: &[Reading], from_s: f64, to_s: f64) -> Current {
    let mut current = Current::default();
    let mut covered_s = 0.0;
    // the reading that holds at `from_s`, if any, then those that start inside
    let first = readings
        .partition_point(|r| r.t_s <= from_s)
        .saturating_sub(1);
    for (i, r) in readings.iter().enumerate().skip(first) {
        if r.t_s >= to_s {
            break;
        }
        let next_s = readings.get(i + 1).map_or(to_s, |n| n.t_s);
        let held_s = next_s.min(to_s) - r.t_s.max(from_s);
        if held_s < 0.0 {
            continue;
        }
        current.charge_c += r.current_a * held_s;
        covered_s += held_s;
        current.peak_a = Some(current.peak_a.map_or(r.current_a, |p| p.max(r.current_a)));
    }
    if covered_s > 0.0 {
        current.mean_a = Some(current.charge_c / covered_s);
    }
    current
}

/// The highest reading in each of `bins` equal parts of `from_s..to_s`; `None` for a part no reading covers.
pub fn peaks(readings: &[Reading], from_s: f64, to_s: f64, bins: usize) -> Vec<Option<f64>> {
    let width = (to_s - from_s) / bins as f64;
    (0..bins)
        .map(|b| {
            let a = from_s + width * b as f64;
            current_between(readings, a, a + width).peak_a
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::{Event, Header, Line};
    use super::*;

    fn reading(t_s: f64, current_a: f64) -> Reading {
        Reading {
            t_s,
            vbus_v: 5.0,
            current_a,
        }
    }

    fn trace() -> Trace {
        let mut t = Trace::new(Header::default());
        for (t_s, a) in [
            (0.0, 0.001),
            (0.1, 0.010),
            (0.2, 0.030),
            (0.3, 0.001),
            (1.0, 0.001),
        ] {
            t.push(Event::Meter(reading(t_s, a)));
        }
        for (t_s, text) in [(0.1, "wake"), (0.2, "tx"), (0.3, "sleep")] {
            t.push(Event::Line(Line {
                t_s,
                text: text.to_owned(),
            }));
        }
        t
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    #[test]
    fn spans_take_the_readings_that_hold_in_them() {
        let spans = spans(&trace());
        assert_eq!(spans.len(), 3);
        assert_eq!(spans[0].text, "wake");
        assert!(close(spans[0].current.charge_c, 0.010 * 0.1));
        assert!(close(spans[1].current.charge_c, 0.030 * 0.1));
        assert_eq!(spans[1].current.peak_a, Some(0.030));
        // the last line runs to the trace's end
        assert!(close(spans[2].duration_s(), 0.7));
        assert!(close(spans[2].current.mean_a.unwrap(), 0.001));
        let total = total(&trace());
        assert!(close(total.charge_c, 0.0001 + 0.001 + 0.003 + 0.0007));
        assert_eq!(total.peak_a, Some(0.030));
    }

    #[test]
    fn a_span_inside_one_reading_holds_it() {
        let readings = [reading(0.0, 0.002), reading(1.0, 0.004)];
        let c = current_between(&readings, 0.25, 0.75);
        assert!(close(c.charge_c, 0.001));
        assert_eq!(c.peak_a, Some(0.002));
        let none = current_between(&readings[..0], 0.0, 1.0);
        assert_eq!(none, Current::default());
        assert_eq!(
            peaks(&readings, 0.0, 2.0, 2),
            vec![Some(0.002), Some(0.004)]
        );
    }
}
