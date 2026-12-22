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

/// The constants as the firmware keeps them, with its limits.
pub use portwright_board::calibration::{Calibration, Constants};
use portwright_board::calibration::{OFFSET_HIGH_MV, OFFSET_LOW_MV};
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
const ERROR_MAX: f64 = 0.05;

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
    /// Calibrated value minus reference, per point.
    pub errors: Vec<Values>,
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
    #[error("current: needs a point with a load of at least 0.5 A")]
    NoLoad,
    /// The points don't lie on a line.
    #[error(
        "point {point}: {quantity} is off by {error:.3} {unit} after the fit, so a value was read wrong"
    )]
    Outlier {
        /// Counted from 1.
        point: usize,
        /// Which of the three values.
        quantity: &'static str,
        /// Calibrated value minus reference.
        error: f64,
        /// Unit of the error.
        unit: &'static str,
    },
    /// The constants are outside what the firmware takes.
    #[error("constants outside the firmware's limits, so a value or the board is wrong: {0:?}")]
    Limits(Constants),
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
    let (vbus_in_offset, vbus_in_gain) = fit_voltage(points, |v| v.vbus_in_v)
        .ok_or(CalibrationError::NoVoltage("receptacle VBUS"))?;
    let (plug_offset, plug_gain) =
        fit_voltage(points, |v| v.plug_v).ok_or(CalibrationError::NoVoltage("plug VBUS"))?;
    let current = fit_current(points)?;
    let constants = Constants {
        vbus_in_offset_mv: thousandths(vbus_in_offset),
        vbus_in_gain_ppm: ppm(vbus_in_gain),
        vbus_plug_offset_mv: thousandths(plug_offset),
        vbus_plug_gain_ppm: ppm(plug_gain),
        current_offset_ma: thousandths(current.offset),
        current_offset_20v_ma: thousandths(current.offset_20v.unwrap_or(current.offset)),
        current_gain_ppm: ppm(current.gain),
    };
    let calibration = Calibration::new(constants).ok_or(CalibrationError::Limits(constants))?;
    let errors: Vec<Values> = points.iter().map(|p| error_of(&constants, p)).collect();
    for (n, e) in errors.iter().enumerate() {
        for (quantity, error, unit) in [
            ("receptacle VBUS", e.vbus_in_v, "V"),
            ("plug VBUS", e.plug_v, "V"),
            ("current", e.current_a, "A"),
        ] {
            if error.abs() > ERROR_MAX {
                return Err(CalibrationError::Outlier {
                    point: n + 1,
                    quantity,
                    error,
                    unit,
                });
            }
        }
    }
    Ok(Fit {
        board: first.board.clone(),
        calibration,
        offset_20v_measured: current.offset_20v.is_some(),
        errors,
    })
}

/// Offset (V) and gain of one voltage by least squares; the gain alone from points close together.
fn fit_voltage(points: &[Point], of: impl Fn(&Values) -> f64) -> Option<(f64, f64)> {
    let pairs: Vec<(f64, f64)> = points
        .iter()
        .map(|p| (of(&p.nominal), of(&p.reference)))
        .collect();
    let highest = pairs.iter().map(|p| p.1).fold(f64::MIN, f64::max);
    let lowest = pairs.iter().map(|p| p.1).fold(f64::MAX, f64::min);
    let far_enough = pairs.iter().any(|p| p.0 >= GAIN_MIN_V) && highest >= GAIN_MIN_V;
    if !far_enough {
        return None;
    }
    if highest - lowest < SPAN_MIN_V {
        return Some((0.0, gain_through_zero(&pairs)));
    }
    let n = pairs.len() as f64;
    let mean_x = pairs.iter().map(|p| p.0).sum::<f64>() / n;
    let mean_y = pairs.iter().map(|p| p.1).sum::<f64>() / n;
    let xx: f64 = pairs.iter().map(|p| (p.0 - mean_x).powi(2)).sum();
    let xy: f64 = pairs.iter().map(|p| (p.0 - mean_x) * (p.1 - mean_y)).sum();
    // equal readings of different voltages: no line, and no gain the limits would take
    let slope = if xx > 0.0 { xy / xx } else { 0.0 };
    let offset = if slope > 0.0 {
        mean_x - mean_y / slope
    } else {
        0.0
    };
    Some((offset, slope - 1.0))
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
    let loads: Vec<(f64, f64)> = points
        .iter()
        .filter(|p| p.reference.current_a.abs() >= NO_LOAD_A)
        .map(|p| {
            let at = offset_at(offset, offset_20v.unwrap_or(offset), p.reference.vbus_in_v);
            (p.nominal.current_a - at, p.reference.current_a)
        })
        .collect();
    let loaded = loads
        .iter()
        .any(|l| l.0.abs() >= LOAD_MIN_A / 2.0 && l.1.abs() >= LOAD_MIN_A);
    if !loaded {
        return Err(CalibrationError::NoLoad);
    }
    Ok(CurrentFit {
        offset,
        offset_20v,
        gain: gain_through_zero(&loads),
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
        assert!(fit.offset_20v_measured);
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
        assert!(!fit.offset_20v_measured);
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
        // one voltage read 0.2 V off
        let mut outlier = bench();
        outlier[3].reference.vbus_in_v += 0.2;
        assert!(matches!(
            fit(&outlier),
            Err(CalibrationError::Outlier { .. })
        ));
        // 6 % off in every point: a line, but not of a working board
        let mut limits = bench();
        for p in &mut limits {
            p.reference.vbus_in_v *= 1.06;
        }
        assert!(matches!(fit(&limits), Err(CalibrationError::Limits(_))));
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
