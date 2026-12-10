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

    /// `(t_s, value in base units)` of `quantity` for the points from `lo` to `hi` (seconds on the trace's clock),
    /// at most two per slice of `slices` equal slices from `lo`: each slice gives its minimum and maximum in time
    /// order, so a chart with a slice per dot column still shows every spike. With `lo` on a multiple of the slice
    /// width, a point stays in its slice as the chart scrolls. Without slices, every point in the range comes.
    pub fn envelope(&self, quantity: Quantity, lo: f64, hi: f64, slices: usize) -> Vec<(f64, f64)> {
        let in_range = self
            .points
            .iter()
            .filter(|p| p.t_s >= lo && p.t_s <= hi)
            .map(|p| (p.t_s, p.value(quantity)));
        if slices == 0 || hi <= lo {
            return in_range.collect();
        }
        #[expect(clippy::cast_precision_loss, reason = "a terminal's width")]
        let slice = (hi - lo) / slices as f64;
        // A point's slice follows from its own time only, so rounding can't move it as `lo` moves.
        let first = (lo / slice).round();
        let mut out = Vec::with_capacity(slices * 2);
        let mut bucket: Option<Bucket> = None;
        for (x, y) in in_range {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "x is from lo to hi, so the index is in 0..=slices"
            )]
            let index = ((x / slice).floor() - first).max(0.0) as usize;
            match &mut bucket {
                Some((i, low, high)) if *i == index => {
                    if y < low.1 {
                        *low = (x, y);
                    }
                    if y > high.1 {
                        *high = (x, y);
                    }
                }
                _ => {
                    if let Some((_, low, high)) = bucket.take() {
                        push_ordered(&mut out, low, high);
                    }
                    bucket = Some((index, (x, y), (x, y)));
                }
            }
        }
        if let Some((_, low, high)) = bucket {
            push_ordered(&mut out, low, high);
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

/// How many recent updates [ClockMap] takes its offset from: enough to catch one delivered without delay, few
/// enough that the two clocks' drift doesn't add up.
pub const CLOCK_UPDATES: usize = 64;

/// Puts the device's timestamps on the host's clock. The offset is the smallest `received - device time` of the
/// last [CLOCK_UPDATES] updates, the one that waited least in transit, so points keep the device's even spacing
/// instead of the jitter of USB delivery.
#[derive(Debug, Clone, Default)]
pub struct ClockMap {
    offsets: VecDeque<f64>,
    device_last_s: Option<f64>,
}

impl ClockMap {
    /// No updates seen yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Note an update the device stamped `device_s` that arrived at `received_s` on the host's clock. A device
    /// time below the last one (the device's count started over) forgets the old offsets.
    pub fn observe(&mut self, device_s: f64, received_s: f64) {
        if self.device_last_s.is_some_and(|last| device_s < last) {
            self.offsets.clear();
        }
        self.device_last_s = Some(device_s);
        self.offsets.push_back(received_s - device_s);
        while self.offsets.len() > CLOCK_UPDATES {
            self.offsets.pop_front();
        }
    }

    /// `device_s` on the host's clock, `None` before the first update.
    pub fn to_host(&self, device_s: f64) -> Option<f64> {
        let offset = self.offsets.iter().copied().reduce(f64::min)?;
        Some(device_s + offset)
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
pub(crate) fn nice_step(rough: f64) -> f64 {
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
    // A value a hair below a prefix's step (999.97 µ) would print as `1000.0` in the smaller prefix: it takes the
    // larger one, where it prints as `1.000`.
    let prefix = if value == 0.0 {
        UNIT
    } else {
        Prefix::for_magnitude(value * (1.0 + 5e-5))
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
    fn values_just_below_a_prefix_step_take_the_larger_prefix() {
        assert_eq!(format_value(0.000_999_999_999_9, "s"), "1.000 ms");
        assert_eq!(format_value(0.000_999_94, "s"), "999.9 µs");
        assert_eq!(format_value(-0.999_999, "A"), "-1.000 A");
        assert_eq!(format_value(0.0, "C"), "0.000 C");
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
        let series = trace.envelope(Quantity::Voltage, 3.0, 4.9, 0);
        assert!((series.first().unwrap().0 - 3.0).abs() < 1e-9);
        assert!((series.last().unwrap().0 - 4.9).abs() < 1e-9);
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
        let env = trace.envelope(Quantity::Current, 0.0, 10.0, 100);
        assert!(env.len() <= 200 + 2, "{}", env.len());
        assert!(
            env.iter().any(|(_, y)| (*y - 0.9).abs() < 1e-9),
            "the spike survives"
        );
        assert!(env.windows(2).all(|w| w[0].0 <= w[1].0), "time order");
        let small = MeterTrace::new(Duration::from_secs(1));
        assert!(small.envelope(Quantity::Voltage, 0.0, 1.0, 10).is_empty());
    }

    #[test]
    fn a_point_keeps_its_slice_as_the_range_scrolls() {
        let mut trace = MeterTrace::new(Duration::from_secs(10));
        for i in 0..1_000 {
            trace.push(Point::new(f64::from(i) * 0.01, &reading(5_000, i % 7)));
        }
        let slice = 0.05;
        // Scrolled by whole slices, the same points come out, shifted by whole slices.
        let a = trace.envelope(Quantity::Current, 2.0, 7.0, 100);
        let b = trace.envelope(Quantity::Current, 2.0 + slice * 3.0, 7.0 + slice * 3.0, 100);
        // The overlap, less its first slice: the range's own edge cuts that one.
        let shared = |(x, _): &&(f64, f64)| *x >= 2.2 && *x < 7.0;
        let a_shared: Vec<_> = a.iter().filter(shared).collect();
        let b_shared: Vec<_> = b.iter().filter(shared).collect();
        assert!(a_shared.len() > 100);
        assert_eq!(a_shared, b_shared);
    }

    #[test]
    fn device_times_map_with_the_shortest_delay() {
        let mut clock = ClockMap::new();
        assert!(clock.to_host(1.0).is_none());
        // Host = device + 100 s, delivered 1 to 9 ms late.
        for (i, delay) in [0.009, 0.001, 0.005, 0.003].iter().enumerate() {
            let device = f64::from(u8::try_from(i).unwrap()) * 0.1;
            clock.observe(device, device + 100.0 + delay);
        }
        let host = clock.to_host(0.25).unwrap();
        assert!((host - 100.251).abs() < 1e-9, "{host}");
        // The device restarted its count: the old offsets go.
        clock.observe(0.0, 200.0);
        assert!((clock.to_host(1.0).unwrap() - 201.0).abs() < 1e-9);
        for i in 0..200 {
            clock.observe(1.0 + f64::from(i), 201.5 + f64::from(i));
        }
        assert!(
            (clock.to_host(300.0).unwrap() - 500.5).abs() < 1e-9,
            "old offsets age out"
        );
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
