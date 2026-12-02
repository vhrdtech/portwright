//! A sliding time window of meter readings with per-quantity statistics, and axes that fit them: the model behind
//! `pw power plot` and the GUI's meter plot. The unit prefix follows the data, so a 3 mA standby current reads in
//! mA (or µA) and a 2 A load in A.

use std::collections::VecDeque;
use std::time::Duration;

use crate::api::MeterReading;

/// Most points one trace keeps, whatever the window: 30 s of `--samples` at ~1.6 kHz fit with room to spare.
pub const POINTS_MAX: usize = 200_000;

/// What a plot shows: VBUS_IN, current to the DUT or power into it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantity {
    Voltage,
    Current,
    Power,
}

impl Quantity {
    /// All quantities, in the order a plot stacks them.
    pub const ALL: [Self; 3] = [Self::Voltage, Self::Current, Self::Power];

    /// The SI unit symbol.
    pub const fn unit(self) -> &'static str {
        match self {
            Self::Voltage => "V",
            Self::Current => "A",
            Self::Power => "W",
        }
    }

    /// The name a plot's title shows.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Voltage => "VBUS",
            Self::Current => "Current",
            Self::Power => "Power",
        }
    }

    /// The narrowest span an axis is zoomed to, in base units: a few steps of the meter, so noise in the last
    /// digit does not fill the plot.
    pub const fn span_min(self) -> f64 {
        match self {
            Self::Voltage => 0.05,
            Self::Current => 0.002,
            Self::Power => 0.01,
        }
    }
}

/// One reading on the trace's time axis.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    /// Seconds on the trace's clock (host time since start, or the device time of a sample).
    pub t_s: f64,
    pub vbus_v: f64,
    pub current_a: f64,
    pub power_w: f64,
}

impl Point {
    /// The point of `reading` at `t_s`.
    pub fn new(t_s: f64, reading: &MeterReading) -> Self {
        Self {
            t_s,
            vbus_v: reading.vbus_in.to_f64(),
            current_a: reading.current.to_f64(),
            power_w: crate::reading_power_w(reading),
        }
    }

    /// The value of `quantity`, in base units.
    pub const fn value(&self, quantity: Quantity) -> f64 {
        match quantity {
            Quantity::Voltage => self.vbus_v,
            Quantity::Current => self.current_a,
            Quantity::Power => self.power_w,
        }
    }
}

/// Last, minimum, maximum and mean of one quantity over the window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stats {
    pub last: f64,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
}

/// Readings of the last `window`, oldest first.
#[derive(Debug, Clone)]
pub struct MeterTrace {
    window: Duration,
    points: VecDeque<Point>,
}

impl MeterTrace {
    /// An empty trace keeping `window` of readings.
    pub fn new(window: Duration) -> Self {
        Self {
            window,
            points: VecDeque::new(),
        }
    }

    /// How much time the trace keeps.
    pub const fn window(&self) -> Duration {
        self.window
    }

    /// Keep `window` from now on; a shorter one drops the older points at once.
    pub fn set_window(&mut self, window: Duration) {
        self.window = window;
        self.trim();
    }

    /// Add a point. One older than the newest (a device clock that restarted) starts the trace over.
    pub fn push(&mut self, point: Point) {
        if self.points.back().is_some_and(|last| point.t_s < last.t_s) {
            self.points.clear();
        }
        self.points.push_back(point);
        self.trim();
    }

    fn trim(&mut self) {
        let Some(newest) = self.points.back().map(|p| p.t_s) else {
            return;
        };
        let oldest_kept = newest - self.window.as_secs_f64();
        while self.points.len() > POINTS_MAX
            || self.points.front().is_some_and(|p| p.t_s < oldest_kept)
        {
            self.points.pop_front();
        }
    }

    /// The points, oldest first.
    pub fn points(&self) -> impl ExactSizeIterator<Item = &Point> {
        self.points.iter()
    }

    /// The newest point.
    pub fn last(&self) -> Option<&Point> {
        self.points.back()
    }

    /// `(seconds before the newest point, value in base units)` of `quantity`, oldest first: x runs from
    /// `-window` to 0.
    pub fn series(&self, quantity: Quantity) -> Vec<(f64, f64)> {
        let newest = self.last().map_or(0.0, |p| p.t_s);
        self.points
            .iter()
            .map(|p| (p.t_s - newest, p.value(quantity)))
            .collect()
    }

    /// [Self::series] cut to at most `columns` x 2 points: each of `columns` equal slices of the window gives its
    /// minimum and maximum, in time order, so a plot one column per slice still shows every spike. A series that
    /// already fits comes whole.
    pub fn envelope(&self, quantity: Quantity, columns: usize) -> Vec<(f64, f64)> {
        let series = self.series(quantity);
        if columns == 0 || series.len() <= columns * 2 {
            return series;
        }
        let window = self.window.as_secs_f64();
        #[expect(clippy::cast_precision_loss, reason = "a terminal's width")]
        let slice = window / columns as f64;
        let mut out = Vec::with_capacity(columns * 2);
        let mut bucket: Option<Bucket> = None;
        for (x, y) in series {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "x is in -window..=0, so the index is in 0..=columns"
            )]
            let index = ((x + window) / slice).max(0.0) as usize;
            match &mut bucket {
                Some((i, lo, hi)) if *i == index => {
                    if y < lo.1 {
                        *lo = (x, y);
                    }
                    if y > hi.1 {
                        *hi = (x, y);
                    }
                }
                _ => {
                    if let Some((_, lo, hi)) = bucket.take() {
                        push_ordered(&mut out, lo, hi);
                    }
                    bucket = Some((index, (x, y), (x, y)));
                }
            }
        }
        if let Some((_, lo, hi)) = bucket {
            push_ordered(&mut out, lo, hi);
        }
        out
    }

    /// Statistics of `quantity` over the window, `None` while empty.
    pub fn stats(&self, quantity: Quantity) -> Option<Stats> {
        let last = self.last()?.value(quantity);
        let mut min = f64::INFINITY;
        let mut max = f64::NEG_INFINITY;
        let mut sum = 0.0;
        for p in &self.points {
            let v = p.value(quantity);
            min = min.min(v);
            max = max.max(v);
            sum += v;
        }
        #[expect(clippy::cast_precision_loss, reason = "POINTS_MAX fits an f64 exactly")]
        let mean = sum / self.points.len() as f64;
        Some(Stats {
            last,
            min,
            max,
            mean,
        })
    }
}

/// One slice of [MeterTrace::envelope]: its index, lowest and highest `(x, y)`.
type Bucket = (usize, (f64, f64), (f64, f64));

/// `a` and `b` in time order, once when they are the same point.
fn push_ordered(out: &mut Vec<(f64, f64)>, a: (f64, f64), b: (f64, f64)) {
    if a == b {
        out.push(a);
    } else if a.0 <= b.0 {
        out.extend([a, b]);
    } else {
        out.extend([b, a]);
    }
}

/// An SI prefix with the factor from base units to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prefix {
    pub symbol: &'static str,
    pub factor: f64,
}

const MICRO: Prefix = Prefix {
    symbol: "µ",
    factor: 1e6,
};
const MILLI: Prefix = Prefix {
    symbol: "m",
    factor: 1e3,
};
const UNIT: Prefix = Prefix {
    symbol: "",
    factor: 1.0,
};

impl Prefix {
    /// The prefix that shows `magnitude` (base units) with 1 to 3 digits before the point: µ, m or none.
    pub fn for_magnitude(magnitude: f64) -> Self {
        let m = magnitude.abs();
        if m >= 1.0 {
            UNIT
        } else if m >= 1e-3 {
            MILLI
        } else {
            MICRO
        }
    }
}

/// A y axis that fits a range of values: round bounds, evenly spaced ticks and the unit to label them in.
#[derive(Debug, Clone, PartialEq)]
pub struct Axis {
    /// Lower bound, base units.
    pub lo: f64,
    /// Upper bound, base units.
    pub hi: f64,
    /// Distance between two ticks, base units.
    pub step: f64,
    pub prefix: Prefix,
    pub unit: &'static str,
}

impl Axis {
    /// The axis of `quantity` for values from `min` to `max`, about `ticks` ticks tall (at least 2). The span is
    /// at least [`Quantity::span_min`], centred on the data, and never dips below zero for data that doesn't.
    pub fn fit(quantity: Quantity, min: f64, max: f64, ticks: usize) -> Self {
        let (min, max) = if min.is_finite() && max.is_finite() && min <= max {
            (min, max)
        } else {
            (0.0, 0.0)
        };
        let span_min = quantity.span_min();
        let (mut lo, mut hi) = if max - min < span_min {
            let mid = f64::midpoint(min, max);
            (mid - span_min / 2.0, mid + span_min / 2.0)
        } else {
            let pad = (max - min) * 0.05;
            (min - pad, max + pad)
        };
        if min >= 0.0 && lo < 0.0 {
            hi -= lo;
            lo = 0.0;
        }
        #[expect(clippy::cast_precision_loss, reason = "a handful of ticks")]
        let intervals = ticks.max(2).saturating_sub(1) as f64;
        let step = nice_step((hi - lo) / intervals);
        let lo = (lo / step).floor() * step;
        let hi = (hi / step).ceil() * step;
        let prefix = Prefix::for_magnitude(lo.abs().max(hi.abs()));
        Self {
            lo,
            hi,
            step,
            prefix,
            unit: quantity.unit(),
        }
    }

    /// The tick values from `lo` to `hi`, base units.
    pub fn ticks(&self) -> Vec<f64> {
        let n = ((self.hi - self.lo) / self.step).round();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a small positive count from fit()"
        )]
        let n = n.max(0.0) as usize;
        (0..=n)
            .map(|i| {
                #[expect(clippy::cast_precision_loss, reason = "a small count")]
                let i = i as f64;
                self.lo + self.step * i
            })
            .collect()
    }

    /// Decimals a tick label needs in this axis's prefix.
    pub fn decimals(&self) -> usize {
        let step = self.step * self.prefix.factor;
        let d = -step.log10().floor();
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "clamped to 0..=6"
        )]
        let d = d.clamp(0.0, 6.0) as usize;
        d
    }

    /// `value` (base units) as a tick label, without the unit.
    pub fn label(&self, value: f64) -> String {
        let scaled = value * self.prefix.factor;
        // -0.0 would print as "-0".
        let scaled = if scaled == 0.0 { 0.0 } else { scaled };
        format!("{scaled:.*}", self.decimals())
    }

    /// The unit with its prefix, e.g. `mA`.
    pub fn unit_label(&self) -> String {
        format!("{}{}", self.prefix.symbol, self.unit)
    }
}

/// The smallest 1, 2 or 5 x 10^k at or above `rough`.
fn nice_step(rough: f64) -> f64 {
    if !rough.is_finite() || rough <= 0.0 {
        return 1.0;
    }
    let exp = rough.log10().floor();
    let base = 10f64.powf(exp);
    // A hair above 1, 2 or 5 is that number: 0.002 / 4 is 5.000000000000001e-4.
    let mantissa = rough / base * (1.0 - 1e-9);
    let nice = if mantissa <= 1.0 {
        1.0
    } else if mantissa <= 2.0 {
        2.0
    } else if mantissa <= 5.0 {
        5.0
    } else {
        10.0
    };
    nice * base
}

/// `value` (base units) in the prefix that suits it, with 3 significant digits and the unit: `16.2 mA`, `5.01 V`.
pub fn format_value(value: f64, unit: &str) -> String {
    let prefix = if value == 0.0 {
        UNIT
    } else {
        Prefix::for_magnitude(value)
    };
    let scaled = value * prefix.factor;
    let decimals = match scaled.abs() {
        a if a >= 100.0 => 1,
        a if a >= 10.0 => 2,
        _ => 3,
    };
    let scaled = if scaled == 0.0 { 0.0 } else { scaled };
    format!("{scaled:.decimals$} {}{unit}", prefix.symbol)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::{Ampere, Volt};

    fn reading(mv: i32, ma: i32) -> MeterReading {
        MeterReading {
            vbus_in: Volt::milli(mv),
            current: Ampere::milli(ma),
        }
    }

    #[test]
    fn window_drops_old_points() {
        let mut trace = MeterTrace::new(Duration::from_secs(2));
        for i in 0..50 {
            trace.push(Point::new(f64::from(i) * 0.1, &reading(5_000, i)));
        }
        let first = trace.points().next().unwrap().t_s;
        assert!((first - 2.9).abs() < 1e-9, "{first}");
        let s = trace.stats(Quantity::Current).unwrap();
        assert!((s.last - 0.049).abs() < 1e-9);
        assert!((s.min - 0.029).abs() < 1e-9);
        let series = trace.series(Quantity::Voltage);
        assert!((series.first().unwrap().0 + 2.0).abs() < 1e-9);
        assert_eq!(series.last().unwrap().0, 0.0);
        trace.set_window(Duration::from_secs(1));
        assert_eq!(trace.points().len(), 11);
    }

    #[test]
    fn envelope_keeps_spikes() {
        let mut trace = MeterTrace::new(Duration::from_secs(10));
        for i in 0..=10_000 {
            let ma = if i == 5_000 { 900 } else { 10 };
            trace.push(Point::new(f64::from(i) * 0.001, &reading(5_000, ma)));
        }
        let env = trace.envelope(Quantity::Current, 100);
        assert!(env.len() <= 200 + 2, "{}", env.len());
        assert!(
            env.iter().any(|(_, y)| (*y - 0.9).abs() < 1e-9),
            "the spike survives"
        );
        assert!(env.windows(2).all(|w| w[0].0 <= w[1].0), "time order");
        let small = MeterTrace::new(Duration::from_secs(1));
        assert!(small.envelope(Quantity::Voltage, 10).is_empty());
    }

    #[test]
    fn a_clock_going_back_starts_over() {
        let mut trace = MeterTrace::new(Duration::from_secs(10));
        trace.push(Point::new(5.0, &reading(5_000, 1)));
        trace.push(Point::new(1.0, &reading(5_000, 2)));
        assert_eq!(trace.points().len(), 1);
    }

    #[test]
    fn empty_trace_has_no_stats() {
        assert!(
            MeterTrace::new(Duration::from_secs(1))
                .stats(Quantity::Power)
                .is_none()
        );
    }

    #[test]
    fn standby_current_reads_in_milliamps() {
        let axis = Axis::fit(Quantity::Current, 0.0152, 0.0171, 5);
        assert_eq!(axis.unit_label(), "mA");
        assert!(axis.lo <= 0.0152 && axis.hi >= 0.0171, "{axis:?}");
        assert!(axis.hi - axis.lo < 0.01, "zoomed to the data: {axis:?}");
        let labels: Vec<_> = axis.ticks().iter().map(|t| axis.label(*t)).collect();
        assert_eq!(labels, ["15.0", "15.5", "16.0", "16.5", "17.0", "17.5"]);
    }

    #[test]
    fn a_load_reads_in_amps() {
        let axis = Axis::fit(Quantity::Current, 0.1, 1.9, 5);
        assert_eq!(axis.unit_label(), "A");
        let labels: Vec<_> = axis.ticks().iter().map(|t| axis.label(*t)).collect();
        assert_eq!(labels, ["0.0", "0.5", "1.0", "1.5", "2.0"]);
    }

    #[test]
    fn micro_amps_and_flat_data() {
        let axis = Axis::fit(Quantity::Current, 0.0, 0.0, 5);
        assert_eq!(axis.lo, 0.0, "no negative axis for data that isn't");
        assert!((axis.hi - 0.002).abs() < 1e-12, "{axis:?}");
        assert_eq!(axis.unit_label(), "mA");
        let tiny = Axis::fit(Quantity::Power, 0.0, 0.000_2, 3);
        assert_eq!(tiny.unit_label(), "mW");
    }

    #[test]
    fn voltage_stays_in_volts_and_back_feed_goes_negative() {
        let axis = Axis::fit(Quantity::Voltage, 5.01, 5.02, 4);
        assert_eq!(axis.unit_label(), "V");
        assert_eq!(axis.decimals(), 2);
        let neg = Axis::fit(Quantity::Current, -0.05, 0.01, 4);
        assert!(neg.lo < -0.05 && neg.hi >= 0.01, "{neg:?}");
    }

    #[test]
    fn nan_falls_back_to_zero() {
        let axis = Axis::fit(Quantity::Voltage, f64::NAN, 1.0, 4);
        assert_eq!(axis.lo, 0.0);
    }

    #[test]
    fn values_pick_their_prefix() {
        assert_eq!(format_value(0.016_23, "A"), "16.23 mA");
        assert_eq!(format_value(5.012, "V"), "5.012 V");
        assert_eq!(format_value(1.5, "A"), "1.500 A");
        assert_eq!(format_value(0.000_42, "W"), "420.0 µW");
        assert_eq!(format_value(0.0, "A"), "0.000 A");
    }

    #[test]
    fn steps_are_1_2_5() {
        assert_eq!(nice_step(0.3), 0.5);
        assert_eq!(nice_step(0.15), 0.2);
        assert_eq!(nice_step(7.0), 10.0);
        assert_eq!(nice_step(0.0), 1.0);
    }
}
