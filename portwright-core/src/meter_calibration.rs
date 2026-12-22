//! Calibrating the meter against a reference meter (FW-9): bench points, the constants that fit them, and what is left
//! over. The firmware keeps the constants and applies them (`portwright_board::calibration`).
//!
//! A [Point] is one steady state of the bench: what the reference meter reads and what the dongle reads, averaged and
//! without the calibration it may already have ([measure]). A file of points holds one JSON object per line
//! ([append], [load]). [fit] computes the constants of the board they are from.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use portwright_board::calibration::{
    CURRENT_GAIN_MAX_PPM, CURRENT_OFFSET_MAX_MA, OFFSET_HIGH_MV, OFFSET_LOW_MV, VBUS_GAIN_MAX_PPM,
    VBUS_OFFSET_MAX_MV,
};
/// The constants as the firmware keeps them, with its limits.
pub use portwright_board::calibration::{Calibration, Constants};
use serde::{Deserialize, Serialize};

use crate::api::MeterCalibration;
use crate::levels::Meter;

/// Readings of the dongle averaged into one point.
const READINGS: u32 = 50;
/// Time between two of them: longer than the meter's default window.
const READING_INTERVAL: Duration = Duration::from_millis(20);

/// Below this the reference current counts as none, A.
const NO_LOAD_A: f64 = 0.001;
/// The current gain needs a point with at least this load, A.
const LOAD_MIN_A: f64 = 0.5;
/// A voltage offset needs points this far apart, V: closer ones give only the gain.
const SPAN_MIN_V: f64 = 3.0;
/// A gain alone needs a point of at least this voltage, V.
const GAIN_MIN_V: f64 = 4.0;
/// VBUS of the points for the current offset at 5 V, V.
const LOW_V: std::ops::RangeInclusive<f64> = 4.5..=5.5;
/// VBUS from which a point counts for the current offset at 20 V, V.
const HIGH_MIN_V: f64 = 15.0;
/// The largest error a fitted point may keep, V and A: above it a point was read wrong.
const ERROR_MAX: f64 = 0.02;

/// VBUS at the receptacle, VBUS at the plug and the current to the device under test.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Values {
    /// VBUS at the receptacle, V.
    pub vbus_in_v: f64,
    /// VBUS at the plug, V.
    pub plug_v: f64,
    /// Current to the device under test, A.
    pub current_a: f64,
}

/// One steady state of the bench.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    /// UID of the board.
    pub board: String,
    /// What the reference meter reads.
    pub reference: Values,
    /// What the dongle reads without a calibration.
    pub nominal: Values,
}

/// The constants that fit a board's points.
#[derive(Clone, Debug, PartialEq)]
pub struct Fit {
    /// UID of the board.
    pub board: String,
    /// The constants, inside the firmware's limits.
    pub calibration: Calibration,
    /// Whether a point gave the current offset at 20 V; else it is the one at 5 V.
    pub offset_20v_measured: bool,
    /// Whether the points are far enough apart for the offsets of both voltages; else an offset is part of the gain.
    pub vbus_offset_measured: bool,
    /// Values that nothing checks, because a single point gives them.
    pub alone: Vec<Alone>,
    /// Points whose current is neither used nor checked, counted from 1: the offset at their VBUS is not known.
    pub current_left_out: Vec<usize>,
    /// Calibrated value minus reference, per point.
    pub errors: Vec<Values>,
}

/// A value that rests on one point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Alone {
    /// What the point gives.
    pub quantity: &'static str,
    /// The point, counted from 1.
    pub point: usize,
}

impl Fit {
    /// What the points leave open, one sentence each.
    pub fn warnings(&self) -> Vec<String> {
        let mut warnings = Vec::new();
        if !self.vbus_offset_measured {
            warnings.push(format!(
                "VBUS is calibrated only near 5 V: without points {SPAN_MIN_V} V apart an offset is taken for a gain, \
                 and the error at 20 V can be larger than without a calibration"
            ));
        }
        if !self.offset_20v_measured {
            warnings.push(format!(
                "no point without load at {HIGH_MIN_V} V or more: the current offset at 20 V is taken from 5 V"
            ));
        }
        if !self.current_left_out.is_empty() {
            warnings.push(format!(
                "the current of {} is not used: it needs a point without load at {HIGH_MIN_V} V or more",
                points_text(&self.current_left_out)
            ));
        }
        for Alone { quantity, point } in &self.alone {
            warnings.push(format!(
                "{quantity} rests on point {point} alone, so a wrong value there is not noticed: \
                 add a second one like it"
            ));
        }
        warnings
    }
}

/// An error above the limit that is left at a point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outlier {
    /// Counted from 1.
    pub point: usize,
    /// Which of the three values.
    pub quantity: &'static str,
    /// Calibrated value minus reference.
    pub error: f64,
    /// Unit of the error.
    pub unit: &'static str,
}

/// Why a file of points is no calibration.
#[derive(Debug, thiserror::Error)]
pub enum CalibrationError {
    /// The file can't be read or written.
    #[error("{}", .path.display())]
    File {
        /// The file.
        path: PathBuf,
        /// What went wrong.
        source: std::io::Error,
    },
    /// A line is not a point.
    #[error("{}:{line}: not a calibration point", .path.display())]
    Line {
        /// The file.
        path: PathBuf,
        /// Counted from 1.
        line: usize,
        /// What went wrong.
        source: serde_json::Error,
    },
    /// A point that can't be written as JSON.
    #[error("calibration point")]
    Json(#[from] serde_json::Error),
    /// No point at all.
    #[error("no calibration points")]
    NoPoints,
    /// Points of two boards.
    #[error("points of two boards: {0} and {1}")]
    TwoBoards(String, String),
    /// Too little voltage for a gain.
    #[error("{0}: needs a point of at least 4 V")]
    NoVoltage(&'static str),
    /// No point for the current offset.
    #[error("current: needs a point without load (0 A) at 5 V")]
    NoZero,
    /// No point for the current gain.
    #[error("current: needs a point with a load of at least 0.5 A at 5 V")]
    NoLoad,
    /// Loads only at a voltage where the current offset is not known.
    #[error(
        "current: the load of {} is not at 5 V, so it needs a point without load at 15 V or more as well",
        points_text(.0)
    )]
    NoHighZero(Vec<usize>),
    /// The points don't lie on a line. All that are off by more than the limit: the wrong one pulls good ones along.
    #[error("{}", outliers_text(.0))]
    Outliers(Vec<Outlier>),
    /// The constants are outside what the firmware takes.
    #[error(
        "{}: more than the firmware takes, so the board is faulty or a value was read wrong; \
         delete the line of a wrong point from the file and measure it again",
        over_limits(.0)
    )]
    Limits(Constants),
}

/// `point 3`, or `points 1, 2 and 4`.
fn points_text(points: &[usize]) -> String {
    let texts: Vec<String> = points.iter().map(usize::to_string).collect();
    match texts.split_last() {
        Some((last, rest)) if !rest.is_empty() => format!("points {} and {last}", rest.join(", ")),
        Some((last, _)) => format!("point {last}"),
        None => "no point".to_owned(),
    }
}

fn outliers_text(outliers: &[Outlier]) -> String {
    let mut points: Vec<usize> = outliers.iter().map(|o| o.point).collect();
    points.sort_unstable();
    points.dedup();
    let errors: Vec<String> = outliers
        .iter()
        .map(|o| {
            format!(
                "{} {:+.3} {} at point {}",
                o.quantity, o.error, o.unit, o.point
            )
        })
        .collect();
    format!(
        "{} not on one line with the rest ({}), so a value was read wrong; \
         delete the line of the wrong point from the file and measure it again",
        points_text(&points),
        errors.join(", ")
    )
}

/// The constants that are over their limits.
fn over_limits(c: &Constants) -> String {
    let offset = |name: &str, value: i32, max: i32, unit: &str| {
        (value.saturating_abs() > max).then(|| format!("{name} offset {value:+} {unit}"))
    };
    let gain = |name: &str, ppm: i32, max: i32| {
        (ppm.saturating_abs() > max).then(|| format!("{name} gain {:+.1} %", f64::from(ppm) / 1e4))
    };
    [
        offset(
            "receptacle VBUS",
            c.vbus_in_offset_mv,
            VBUS_OFFSET_MAX_MV,
            "mV",
        ),
        gain("receptacle VBUS", c.vbus_in_gain_ppm, VBUS_GAIN_MAX_PPM),
        offset("plug VBUS", c.vbus_plug_offset_mv, VBUS_OFFSET_MAX_MV, "mV"),
        gain("plug VBUS", c.vbus_plug_gain_ppm, VBUS_GAIN_MAX_PPM),
        offset("current", c.current_offset_ma, CURRENT_OFFSET_MAX_MA, "mA"),
        offset(
            "current 20 V",
            c.current_offset_20v_ma,
            CURRENT_OFFSET_MAX_MA,
            "mA",
        ),
        gain("current", c.current_gain_ppm, CURRENT_GAIN_MAX_PPM),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(", ")
}

/// The dongle's readings now, averaged over about a second, without the calibration in use.
pub async fn measure(meter: &Meter<'_>) -> crate::Result<Values> {
    measure_with(meter, tokio::time::sleep).await
}

/// As [measure], for a bench whose time passes in `wait`.
pub async fn measure_with<F: Future<Output = ()>>(
    meter: &Meter<'_>,
    wait: impl Fn(Duration) -> F,
) -> crate::Result<Values> {
    let calibration = meter.calibration().await?;
    let mut sum = Values {
        vbus_in_v: 0.0,
        plug_v: 0.0,
        current_a: 0.0,
    };
    for _ in 0..READINGS {
        let reading = meter.reading().await?;
        sum.vbus_in_v += reading.vbus_in.to_f64();
        sum.current_a += reading.current.to_f64();
        sum.plug_v += meter.vbus_plug().await?.to_f64();
        wait(READING_INTERVAL).await;
    }
    let n = f64::from(READINGS);
    let mean = Values {
        vbus_in_v: sum.vbus_in_v / n,
        plug_v: sum.plug_v / n,
        current_a: sum.current_a / n,
    };
    Ok(to_nominal(&calibration, &mean))
}

/// The nominal readings behind values that `calibration` corrected.
fn to_nominal(calibration: &MeterCalibration, values: &Values) -> Values {
    let c = calibration;
    let undo = |value: f64, offset: f64, gain: f64| value / (1.0 + gain) + offset;
    let gain = |g: crate::api::GainCorrection| f64::from(g.get()) * 1e-6;
    let current_offset = offset_at(
        c.current_offset.to_f64(),
        c.current_offset_20v.to_f64(),
        values.vbus_in_v,
    );
    Values {
        vbus_in_v: undo(
            values.vbus_in_v,
            c.vbus_in_offset.to_f64(),
            gain(c.vbus_in_gain),
        ),
        plug_v: undo(
            values.plug_v,
            c.vbus_plug_offset.to_f64(),
            gain(c.vbus_plug_gain),
        ),
        current_a: undo(values.current_a, current_offset, gain(c.current_gain)),
    }
}

/// The current offset at `vbus_v`, between the ones at 5 V and at 20 V as the firmware takes it, in their unit.
fn offset_at(at_5v: f64, at_20v: f64, vbus_v: f64) -> f64 {
    let (low, high) = (
        f64::from(OFFSET_LOW_MV) / 1e3,
        f64::from(OFFSET_HIGH_MV) / 1e3,
    );
    at_5v + (at_20v - at_5v) * (vbus_v.clamp(low, high) - low) / (high - low)
}

/// Adds `point` to the file, which is created when there is none.
pub fn append(path: &Path, point: &Point) -> Result<(), CalibrationError> {
    let mut line = serde_json::to_string(point)?;
    line.push('\n');
    OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .and_then(|mut file| file.write_all(line.as_bytes()))
        .map_err(|source| CalibrationError::File {
            path: path.to_owned(),
            source,
        })
}

/// The points of a file, empty lines left out.
pub fn load(path: &Path) -> Result<Vec<Point>, CalibrationError> {
    let file_error = |source| CalibrationError::File {
        path: path.to_owned(),
        source,
    };
    let mut points = Vec::new();
    for (n, line) in BufReader::new(File::open(path).map_err(file_error)?)
        .lines()
        .enumerate()
    {
        let line = line.map_err(file_error)?;
        if line.trim().is_empty() {
            continue;
        }
        points.push(
            serde_json::from_str(&line).map_err(|source| CalibrationError::Line {
                path: path.to_owned(),
                line: n + 1,
                source,
            })?,
        );
    }
    Ok(points)
}

/// The constants that fit `points` best, or why there are none.
pub fn fit(points: &[Point]) -> Result<Fit, CalibrationError> {
    let first = points.first().ok_or(CalibrationError::NoPoints)?;
    if let Some(other) = points.iter().find(|p| p.board != first.board) {
        return Err(CalibrationError::TwoBoards(
            first.board.clone(),
            other.board.clone(),
        ));
    }
    let vbus_in = fit_voltage(points, |v| v.vbus_in_v)
        .ok_or(CalibrationError::NoVoltage("receptacle VBUS"))?;
    let plug = fit_voltage(points, |v| v.plug_v).ok_or(CalibrationError::NoVoltage("plug VBUS"))?;
    let mut constants = Constants {
        vbus_in_offset_mv: thousandths(vbus_in.offset.unwrap_or(0.0)),
        vbus_in_gain_ppm: ppm(vbus_in.gain),
        vbus_plug_offset_mv: thousandths(plug.offset.unwrap_or(0.0)),
        vbus_plug_gain_ppm: ppm(plug.gain),
        ..Constants::default()
    };
    // a voltage typed wrong also decides which points the current is fitted from, so the voltages are checked first
    let errors = errors_of(&constants, points);
    let mut outliers = outliers_of(&errors, "receptacle VBUS", "V", |e| e.vbus_in_v);
    outliers.extend(outliers_of(&errors, "plug VBUS", "V", |e| e.plug_v));
    if !outliers.is_empty() {
        return Err(CalibrationError::Outliers(outliers));
    }

    let current = fit_current(points)?;
    constants.current_offset_ma = thousandths(current.offset);
    constants.current_offset_20v_ma = thousandths(current.offset_20v.unwrap_or(current.offset));
    constants.current_gain_ppm = ppm(current.gain);
    let errors = errors_of(&constants, points);
    let mut outliers = outliers_of(&errors, "current", "A", |e| e.current_a);
    outliers.retain(|o| !current.left_out.contains(&o.point));
    if !outliers.is_empty() {
        return Err(CalibrationError::Outliers(outliers));
    }

    let calibration = Calibration::new(constants).ok_or(CalibrationError::Limits(constants))?;
    let alone = [
        ("receptacle VBUS", &vbus_in.alone),
        ("plug VBUS", &plug.alone),
        ("the current gain", &current.alone),
    ]
    .into_iter()
    .flat_map(|(quantity, points)| points.iter().map(move |&point| Alone { quantity, point }))
    .collect();
    Ok(Fit {
        board: first.board.clone(),
        calibration,
        offset_20v_measured: current.offset_20v.is_some(),
        vbus_offset_measured: vbus_in.offset.is_some() && plug.offset.is_some(),
        alone,
        current_left_out: current.left_out,
        errors,
    })
}

fn errors_of(constants: &Constants, points: &[Point]) -> Vec<Values> {
    points.iter().map(|p| error_of(constants, p)).collect()
}

/// The points where one value is off by more than [ERROR_MAX].
fn outliers_of(
    errors: &[Values],
    quantity: &'static str,
    unit: &'static str,
    of: impl Fn(&Values) -> f64,
) -> Vec<Outlier> {
    (1..)
        .zip(errors.iter().map(of))
        .filter(|(_, error)| error.abs() > ERROR_MAX)
        .map(|(point, error)| Outlier {
            point,
            quantity,
            error,
            unit,
        })
        .collect()
}

/// The constants of one voltage.
struct VoltageFit {
    /// V; `None` when the points are too close together for it.
    offset: Option<f64>,
    gain: f64,
    /// Points without which the others would not give the same constants, counted from 1: nothing checks them.
    alone: Vec<usize>,
}

/// Offset and gain of one voltage by least squares; the gain alone from points close together.
fn fit_voltage(points: &[Point], of: impl Fn(&Values) -> f64) -> Option<VoltageFit> {
    let pairs: Vec<(f64, f64)> = points
        .iter()
        .map(|p| (of(&p.nominal), of(&p.reference)))
        .collect();
    if !pairs.iter().any(|p| p.0 >= GAIN_MIN_V && p.1 >= GAIN_MIN_V) {
        return None;
    }
    // reference voltages of all points but the one at `left_out`
    let span = |left_out: Option<usize>| {
        let (lowest, highest) = pairs
            .iter()
            .enumerate()
            .filter(|(n, _)| Some(*n) != left_out)
            .fold((f64::MAX, f64::MIN), |(low, high), (_, p)| {
                (low.min(p.1), high.max(p.1))
            });
        highest - lowest
    };
    if span(None) < SPAN_MIN_V {
        return Some(VoltageFit {
            offset: None,
            gain: gain_through_zero(&pairs),
            alone: if pairs.len() == 1 {
                vec![1]
            } else {
                Vec::new()
            },
        });
    }
    let alone = (0..pairs.len())
        .filter(|&n| span(Some(n)) < SPAN_MIN_V)
        .map(|n| n + 1)
        .collect();
    let n = pairs.len() as f64;
    let mean_x = pairs.iter().map(|p| p.0).sum::<f64>() / n;
    let mean_y = pairs.iter().map(|p| p.1).sum::<f64>() / n;
    let xx: f64 = pairs.iter().map(|p| (p.0 - mean_x).powi(2)).sum();
    let xy: f64 = pairs.iter().map(|p| (p.0 - mean_x) * (p.1 - mean_y)).sum();
    // equal readings of different voltages: no line, and errors that name the points
    let slope = if xx > 0.0 { xy / xx } else { 0.0 };
    let offset = if slope > 0.0 {
        mean_x - mean_y / slope
    } else {
        0.0
    };
    Some(VoltageFit {
        offset: Some(offset),
        gain: slope - 1.0,
        alone,
    })
}

/// The gain of `(nominal, reference)` pairs without an offset; not all nominal values are 0.
fn gain_through_zero(pairs: &[(f64, f64)]) -> f64 {
    let xy: f64 = pairs.iter().map(|p| p.0 * p.1).sum();
    let xx: f64 = pairs.iter().map(|p| p.0 * p.0).sum();
    xy / xx - 1.0
}

/// The constants of the current, A.
struct CurrentFit {
    offset: f64,
    offset_20v: Option<f64>,
    gain: f64,
    /// The one load the gain is from, counted from 1; empty when there are more.
    alone: Vec<usize>,
    /// Points away from 5 V while the offset is known only there, counted from 1.
    left_out: Vec<usize>,
}

fn fit_current(points: &[Point]) -> Result<CurrentFit, CalibrationError> {
    let zeros = |vbus: &dyn Fn(f64) -> bool| {
        let of: Vec<(f64, f64)> = points
            .iter()
            .filter(|p| p.reference.current_a.abs() < NO_LOAD_A && vbus(p.reference.vbus_in_v))
            .map(|p| (p.reference.vbus_in_v, p.nominal.current_a))
            .collect();
        let n = of.len() as f64;
        (!of.is_empty()).then(|| {
            (
                of.iter().map(|z| z.0).sum::<f64>() / n,
                of.iter().map(|z| z.1).sum::<f64>() / n,
            )
        })
    };
    let (low_v, offset) = zeros(&|v| LOW_V.contains(&v)).ok_or(CalibrationError::NoZero)?;
    // the line through the two measured offsets, taken to 20 V
    let offset_20v = zeros(&|v| v >= HIGH_MIN_V).map(|(high_v, high)| {
        offset + (high - offset) * (f64::from(OFFSET_HIGH_MV) / 1e3 - low_v) / (high_v - low_v)
    });
    let left_out: Vec<usize> = (1..)
        .zip(points)
        .filter(|(_, p)| offset_20v.is_none() && !LOW_V.contains(&p.reference.vbus_in_v))
        .map(|(n, _)| n)
        .collect();
    // number, nominal current without the offset, reference
    let loads: Vec<(usize, f64, f64)> = (1..)
        .zip(points)
        .filter(|(_, p)| p.reference.current_a.abs() >= NO_LOAD_A)
        .map(|(n, p)| {
            let at = offset_at(offset, offset_20v.unwrap_or(offset), p.reference.vbus_in_v);
            (n, p.nominal.current_a - at, p.reference.current_a)
        })
        .collect();
    // the numbers of the loads that are large enough for a gain
    let large = |used: bool| -> Vec<usize> {
        loads
            .iter()
            .filter(|l| left_out.contains(&l.0) != used)
            .filter(|l| l.1.abs() >= LOAD_MIN_A / 2.0 && l.2.abs() >= LOAD_MIN_A)
            .map(|l| l.0)
            .collect()
    };
    let (used, unused) = (large(true), large(false));
    if used.is_empty() {
        return Err(if unused.is_empty() {
            CalibrationError::NoLoad
        } else {
            CalibrationError::NoHighZero(unused)
        });
    }
    let pairs: Vec<(f64, f64)> = loads
        .iter()
        .filter(|l| !left_out.contains(&l.0))
        .map(|l| (l.1, l.2))
        .collect();
    Ok(CurrentFit {
        offset,
        offset_20v,
        gain: gain_through_zero(&pairs),
        alone: if used.len() == 1 { used } else { Vec::new() },
        left_out,
    })
}

/// What the calibrated value of `point` is off by.
fn error_of(c: &Constants, point: &Point) -> Values {
    let apply = |nominal: f64, offset: f64, gain_ppm: i32| {
        (nominal - offset) * (1.0 + f64::from(gain_ppm) * 1e-6)
    };
    let (nominal, reference) = (&point.nominal, &point.reference);
    let milli = |v: i32| f64::from(v) * 1e-3;
    let vbus_in_v = apply(
        nominal.vbus_in_v,
        milli(c.vbus_in_offset_mv),
        c.vbus_in_gain_ppm,
    );
    let current_offset = offset_at(
        milli(c.current_offset_ma),
        milli(c.current_offset_20v_ma),
        vbus_in_v,
    );
    Values {
        vbus_in_v: vbus_in_v - reference.vbus_in_v,
        plug_v: apply(
            nominal.plug_v,
            milli(c.vbus_plug_offset_mv),
            c.vbus_plug_gain_ppm,
        ) - reference.plug_v,
        current_a: apply(nominal.current_a, current_offset, c.current_gain_ppm)
            - reference.current_a,
    }
}

/// `value` in whole thousandths; a value beyond `i32` ends at its limit, which no constant takes.
fn thousandths(value: f64) -> i32 {
    (value * 1e3).round() as i32
}

/// `gain` in whole parts per million, as [thousandths].
fn ppm(gain: f64) -> i32 {
    (gain * 1e6).round() as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The constants of the board the points below are from.
    fn truth() -> Constants {
        Constants {
            vbus_in_offset_mv: 15,
            vbus_in_gain_ppm: -5_000,
            vbus_plug_offset_mv: -10,
            vbus_plug_gain_ppm: 8_000,
            current_offset_ma: 40,
            current_offset_20v_ma: -50,
            current_gain_ppm: 12_000,
        }
    }

    /// What that board reads at `vbus` with `current` drawn.
    fn point(vbus: f64, current: f64) -> Point {
        let reference = Values {
            vbus_in_v: vbus,
            plug_v: vbus - 0.05 * current,
            current_a: current,
        };
        let calibration = Calibration::to_api(Calibration::new(truth()));
        Point {
            board: "0049002A".to_owned(),
            nominal: to_nominal(&calibration, &reference),
            reference,
        }
    }

    fn bench() -> Vec<Point> {
        vec![
            point(5.0, 0.0),
            point(5.0, 2.0),
            point(20.0, 0.0),
            point(20.0, 3.0),
        ]
    }

    /// The constants in the order of their fields.
    fn fields(c: &Constants) -> [i32; 7] {
        [
            c.vbus_in_offset_mv,
            c.vbus_in_gain_ppm,
            c.vbus_plug_offset_mv,
            c.vbus_plug_gain_ppm,
            c.current_offset_ma,
            c.current_offset_20v_ma,
            c.current_gain_ppm,
        ]
    }

    /// Within 1 mV and 1 mA for offsets, 100 ppm for gains.
    #[track_caller]
    fn assert_near(got: &Constants, want: &Constants) {
        let near = fields(got)
            .iter()
            .zip(fields(want))
            .zip([1, 100, 1, 100, 1, 1, 100])
            .all(|((got, want), tolerance)| (got - want).abs() <= tolerance);
        assert!(near, "{got:?}, not {want:?}");
    }

    #[test]
    fn finds_the_constants_of_a_board() {
        let fit = fit(&bench()).unwrap();
        assert_near(fit.calibration.constants(), &truth());
        assert!(fit.offset_20v_measured && fit.vbus_offset_measured);
        assert_eq!(fit.warnings(), Vec::<String>::new());
        assert!(fit.errors.iter().all(|e| e.vbus_in_v.abs() < 0.002
            && e.plug_v.abs() < 0.002
            && e.current_a.abs() < 0.002));
    }

    #[test]
    fn the_high_offset_is_taken_from_15_v_to_20_v() {
        let points = [point(5.0, 0.0), point(5.0, 2.0), point(15.0, 0.0)];
        assert_near(fit(&points).unwrap().calibration.constants(), &truth());
    }

    #[test]
    fn points_at_5_v_give_gains_and_one_current_offset() {
        let fit = fit(&[point(5.0, 0.0), point(5.0, 2.0)]).unwrap();
        let c = fit.calibration.constants();
        assert_eq!((c.vbus_in_offset_mv, c.vbus_plug_offset_mv), (0, 0));
        assert_eq!(c.current_offset_20v_ma, c.current_offset_ma);
        assert!(!fit.offset_20v_measured && !fit.vbus_offset_measured);
        let warnings = fit.warnings();
        assert!(
            warnings[0].starts_with("VBUS is calibrated only near 5 V"),
            "{warnings:?}"
        );
    }

    #[test]
    fn a_load_at_20_v_counts_only_with_the_offset_there() {
        let with_5v = [point(5.0, 0.0), point(5.0, 2.0), point(20.0, 3.0)];
        let fitted = fit(&with_5v).unwrap();
        let c = fitted.calibration.constants();
        assert!((c.current_gain_ppm - 12_000).abs() <= 100, "{c:?}");
        assert_eq!(fitted.current_left_out, [3]);
        assert!(!fitted.offset_20v_measured);
        let e = fit(&[point(5.0, 0.0), point(20.0, 3.0)]).unwrap_err();
        assert!(
            matches!(&e, CalibrationError::NoHighZero(points) if points[..] == [2]),
            "{e}"
        );
    }

    #[test]
    fn a_value_from_one_point_is_said() {
        let alone = |points: &[Point]| -> Vec<(&'static str, usize)> {
            let fit = fit(points).unwrap();
            fit.alone.iter().map(|a| (a.quantity, a.point)).collect()
        };
        assert_eq!(alone(&bench()), []);
        // 20 V read as 20.2 V: no other point tells
        let mut lone = [point(5.0, 0.0), point(5.0, 2.0), point(20.0, 0.0)];
        lone[2].reference.vbus_in_v = 20.2;
        assert_eq!(
            alone(&lone),
            [
                ("receptacle VBUS", 3),
                ("plug VBUS", 3),
                ("the current gain", 2)
            ]
        );
    }

    #[test]
    fn missing_points_are_named() {
        assert!(matches!(fit(&[]), Err(CalibrationError::NoPoints)));
        assert!(matches!(
            fit(&[point(5.0, 2.0)]),
            Err(CalibrationError::NoZero)
        ));
        assert!(matches!(
            fit(&[point(5.0, 0.0), point(5.0, 0.1)]),
            Err(CalibrationError::NoLoad)
        ));
        let mut plug_off = point(5.0, 0.0);
        (plug_off.reference.plug_v, plug_off.nominal.plug_v) = (0.0, 0.0);
        assert!(matches!(
            fit(&[plug_off]),
            Err(CalibrationError::NoVoltage("plug VBUS"))
        ));
    }

    #[test]
    fn wrong_points_are_refused() {
        let mut two_boards = bench();
        two_boards[1].board = "0050".to_owned();
        assert!(matches!(
            fit(&two_boards),
            Err(CalibrationError::TwoBoards(..))
        ));
        // 6 % off in every point: a line, but not of a working board
        let mut limits = bench();
        for p in &mut limits {
            p.reference.vbus_in_v *= 1.06;
        }
        let e = fit(&limits).unwrap_err();
        assert!(matches!(e, CalibrationError::Limits(_)), "{e}");
        assert!(e.to_string().starts_with("receptacle VBUS gain +"), "{e}");
    }

    #[test]
    fn every_point_over_the_limit_is_named() {
        let named = |change: fn(&mut Vec<Point>)| -> (Vec<(&'static str, usize)>, String) {
            let mut points = bench();
            change(&mut points);
            match fit(&points) {
                Err(e @ CalibrationError::Outliers(_)) => {
                    let text = e.to_string();
                    let CalibrationError::Outliers(o) = e else {
                        unreachable!()
                    };
                    (o.iter().map(|o| (o.quantity, o.point)).collect(), text)
                }
                other => panic!("{other:?}"),
            }
        };
        // point 4 is wrong and pulls point 3 along
        let (points, text) = named(|p| p[3].reference.vbus_in_v += 0.2);
        assert_eq!(points, [("receptacle VBUS", 3), ("receptacle VBUS", 4)]);
        assert!(text.starts_with("points 3 and 4 not on one line"), "{text}");
        assert!(text.contains("delete the line"), "{text}");
        // 20 V typed as 2.0: the points are named, not the gain it gives
        let (points, _) = named(|p| p[3].reference.vbus_in_v = 2.0);
        assert_eq!(points, [("receptacle VBUS", 3), ("receptacle VBUS", 4)]);
        // 3 A typed as 3.1
        let (points, _) = named(|p| p[3].reference.current_a = 3.1);
        assert_eq!(points, [("current", 2), ("current", 4)]);
    }

    #[test]
    fn a_file_keeps_its_points() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("board.jsonl");
        assert!(matches!(load(&path), Err(CalibrationError::File { .. })));
        for p in bench() {
            append(&path, &p).unwrap();
        }
        let points = load(&path).unwrap();
        assert_eq!(points.len(), 4);
        assert_near(fit(&points).unwrap().calibration.constants(), &truth());
        std::fs::write(&path, "\nvolts\n").unwrap();
        assert!(matches!(
            load(&path),
            Err(CalibrationError::Line { line: 2, .. })
        ));
    }
}
