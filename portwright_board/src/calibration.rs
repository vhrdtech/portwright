//! The meter's calibration (FW-9): offset and gain of the receptacle's VBUS, the plug's VBUS and the current, one set
//! per board.
//!
//! The nominal reading is what the schematic's divider and shunt give. A calibrated value is
//! `(nominal - offset) x (1 + gain)`, where the offset is the nominal reading at zero. The current amplifier's offset
//! moves with the bus voltage, so it is known at 5 V and at 20 V and interpolated by the measured VBUS.
//!
//! The firmware keeps the constants as a record of [`RECORD_LEN`] bytes in the settings store, under the store's
//! factory key: a settings reset and an update leave it, and the store checks its CRC-32C. A record that is damaged, of
//! another format or outside the limits below is no calibration: the board then reads nominal values.
//!
//! # What a wrong calibration can do
//!
//! The guard compares calibrated values with the limits of a VBUS mode, so constants that are wrong but inside the
//! limits move the point where it trips. On a board whose nominal readings are exact:
//!
//! | Limit | Farthest trip point |
//! |---|---|
//! | `max_voltage` 21 V | 21.75 V |
//! | `max_current` 3.3 A | 3.78 A |
//!
//! The error of the nominal reading adds to that: a board that reads 2 % low trips at 22.19 V instead of 21.75 V.
//!
//! Two cuts do not use the calibration: the rating guard at 22 V compares ADC codes
//! ([`crate::power::divider_code_x16`]), and the comparator cuts over-current in hardware
//! ([`crate::power::cut_threshold_code`]).

use portwright_api::{MeterCalibration, MeterError};
use ww_si::{Ampere, Fixed, Volt};

use crate::power::milli;

/// Largest offset of a VBUS reading, mV.
pub const VBUS_OFFSET_MAX_MV: i32 = 100;
/// Largest gain correction of a VBUS reading, ppm.
pub const VBUS_GAIN_MAX_PPM: i32 = 30_000;
/// Largest offset of the current reading, mA.
pub const CURRENT_OFFSET_MAX_MA: i32 = 300;
/// Largest gain correction of the current reading, ppm.
pub const CURRENT_GAIN_MAX_PPM: i32 = 50_000;

/// VBUS at which [`Constants::current_offset_ma`] is measured, mV.
pub const OFFSET_LOW_MV: i32 = 5_000;
/// VBUS at which [`Constants::current_offset_20v_ma`] is measured, mV.
pub const OFFSET_HIGH_MV: i32 = 20_000;

/// Bytes of a stored record: the format, then the constants in the order of [`Constants`], little endian, offsets as
/// `i16` and gains as `i32`.
pub const RECORD_LEN: usize = 21;
/// First byte of a record.
const FORMAT: u8 = 1;

/// The constants of one board, not checked: [`Calibration::new`] does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Constants {
    /// Receptacle VBUS: nominal reading at 0 V, mV.
    pub vbus_in_offset_mv: i32,
    /// Receptacle VBUS: gain correction, ppm.
    pub vbus_in_gain_ppm: i32,
    /// Plug VBUS: nominal reading at 0 V, mV.
    pub vbus_plug_offset_mv: i32,
    /// Plug VBUS: gain correction, ppm.
    pub vbus_plug_gain_ppm: i32,
    /// Nominal current reading at 0 A with VBUS at [`OFFSET_LOW_MV`], mA.
    pub current_offset_ma: i32,
    /// Nominal current reading at 0 A with VBUS at [`OFFSET_HIGH_MV`], mA.
    pub current_offset_20v_ma: i32,
    /// Current: gain correction, ppm.
    pub current_gain_ppm: i32,
}

/// Constants inside the limits of this module.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Calibration(Constants);

impl Calibration {
    /// No correction: the readings the schematic gives.
    pub const NOMINAL: Self = Self(Constants {
        vbus_in_offset_mv: 0,
        vbus_in_gain_ppm: 0,
        vbus_plug_offset_mv: 0,
        vbus_plug_gain_ppm: 0,
        current_offset_ma: 0,
        current_offset_20v_ma: 0,
        current_gain_ppm: 0,
    });

    /// `constants` when each is inside its limit.
    pub fn new(constants: Constants) -> Option<Self> {
        let c = &constants;
        let within = |value: i32, max: i32| (-max..=max).contains(&value);
        (within(c.vbus_in_offset_mv, VBUS_OFFSET_MAX_MV)
            && within(c.vbus_in_gain_ppm, VBUS_GAIN_MAX_PPM)
            && within(c.vbus_plug_offset_mv, VBUS_OFFSET_MAX_MV)
            && within(c.vbus_plug_gain_ppm, VBUS_GAIN_MAX_PPM)
            && within(c.current_offset_ma, CURRENT_OFFSET_MAX_MA)
            && within(c.current_offset_20v_ma, CURRENT_OFFSET_MAX_MA)
            && within(c.current_gain_ppm, CURRENT_GAIN_MAX_PPM))
        .then_some(Self(constants))
    }

    /// The constants.
    pub fn constants(&self) -> &Constants {
        &self.0
    }

    /// Receptacle VBUS from its nominal reading, mV.
    pub fn vbus_in_mv(&self, nominal_mv: u16) -> u16 {
        voltage(
            nominal_mv,
            self.0.vbus_in_offset_mv,
            self.0.vbus_in_gain_ppm,
        )
    }

    /// Plug VBUS from its nominal reading, mV.
    pub fn vbus_plug_mv(&self, nominal_mv: u16) -> u16 {
        voltage(
            nominal_mv,
            self.0.vbus_plug_offset_mv,
            self.0.vbus_plug_gain_ppm,
        )
    }

    /// The current from its nominal reading, mA, with the receptacle's VBUS at `vbus_in_mv`. Outside 5 V to 20 V the
    /// offset of the nearer end applies.
    pub fn current_ma(&self, nominal_ma: i16, vbus_in_mv: u16) -> i16 {
        let low = self.0.current_offset_ma;
        let over = i32::from(vbus_in_mv).clamp(OFFSET_LOW_MV, OFFSET_HIGH_MV) - OFFSET_LOW_MV;
        // at most 600 mA x 15 000 mV
        let offset =
            low + (self.0.current_offset_20v_ma - low) * over / (OFFSET_HIGH_MV - OFFSET_LOW_MV);
        corrected(i32::from(nominal_ma), offset, self.0.current_gain_ppm)
            .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
    }

    /// The record to store.
    pub fn encode(&self) -> [u8; RECORD_LEN] {
        let c = &self.0;
        // an offset is at most 300: it fits
        let offset = |value: i32| (value as i16).to_le_bytes();
        let [a0, a1] = offset(c.vbus_in_offset_mv);
        let [b0, b1, b2, b3] = c.vbus_in_gain_ppm.to_le_bytes();
        let [c0, c1] = offset(c.vbus_plug_offset_mv);
        let [d0, d1, d2, d3] = c.vbus_plug_gain_ppm.to_le_bytes();
        let [e0, e1] = offset(c.current_offset_ma);
        let [f0, f1] = offset(c.current_offset_20v_ma);
        let [g0, g1, g2, g3] = c.current_gain_ppm.to_le_bytes();
        [
            FORMAT, a0, a1, b0, b1, b2, b3, c0, c1, d0, d1, d2, d3, e0, e1, f0, f1, g0, g1, g2, g3,
        ]
    }

    /// The calibration of a stored record, `None` for another length or format and for constants outside the limits.
    pub fn decode(record: &[u8]) -> Option<Self> {
        let &[
            FORMAT,
            a0,
            a1,
            b0,
            b1,
            b2,
            b3,
            c0,
            c1,
            d0,
            d1,
            d2,
            d3,
            e0,
            e1,
            f0,
            f1,
            g0,
            g1,
            g2,
            g3,
        ] = record
        else {
            return None;
        };
        let offset = |bytes: [u8; 2]| i32::from(i16::from_le_bytes(bytes));
        Self::new(Constants {
            vbus_in_offset_mv: offset([a0, a1]),
            vbus_in_gain_ppm: i32::from_le_bytes([b0, b1, b2, b3]),
            vbus_plug_offset_mv: offset([c0, c1]),
            vbus_plug_gain_ppm: i32::from_le_bytes([d0, d1, d2, d3]),
            current_offset_ma: offset([e0, e1]),
            current_offset_20v_ma: offset([f0, f1]),
            current_gain_ppm: i32::from_le_bytes([g0, g1, g2, g3]),
        })
    }

    /// The constants of `meter.store_calibration`, `None` outside the limits or for a number that isn't read. Its
    /// `calibrated` says nothing here. Offsets are whole mV and mA: a finer part is cut off.
    pub fn from_api(c: &MeterCalibration) -> Option<Self> {
        let volt = |v: &Volt| milli(v.prefix, &v.value);
        let ampere = |a: &Ampere| milli(a.prefix, &a.value);
        Self::new(Constants {
            vbus_in_offset_mv: volt(&c.vbus_in_offset)?,
            vbus_in_gain_ppm: c.vbus_in_gain.get(),
            vbus_plug_offset_mv: volt(&c.vbus_plug_offset)?,
            vbus_plug_gain_ppm: c.vbus_plug_gain.get(),
            current_offset_ma: ampere(&c.current_offset)?,
            current_offset_20v_ma: ampere(&c.current_offset_20v)?,
            current_gain_ppm: c.current_gain.get(),
        })
    }

    /// `meter.calibration` of a board with `calibration`, nominal values without one.
    pub fn to_api(calibration: Option<Self>) -> MeterCalibration {
        let c = calibration.unwrap_or(Self::NOMINAL).0;
        MeterCalibration {
            calibrated: calibration.is_some(),
            vbus_in_offset: Volt::milli(c.vbus_in_offset_mv),
            vbus_in_gain: Fixed::new(c.vbus_in_gain_ppm),
            current_offset: Ampere::milli(c.current_offset_ma),
            current_gain: Fixed::new(c.current_gain_ppm),
            current_offset_20v: Ampere::milli(c.current_offset_20v_ma),
            vbus_plug_offset: Volt::milli(c.vbus_plug_offset_mv),
            vbus_plug_gain: Fixed::new(c.vbus_plug_gain_ppm),
        }
    }
}

/// What `meter.store_calibration` stores: the asked constants, or why not. `has_record` is true unless the store
/// says it holds none: a record of another format, outside the limits or not readable now may be a good calibration
/// to other firmware, so it needs `replace` too. One whose CRC is wrong is no record to the store. The limits hold for
/// a replacement as well.
pub fn to_store(
    has_record: bool,
    asked: &MeterCalibration,
    replace: bool,
) -> Result<Calibration, MeterError> {
    let new = Calibration::from_api(asked).ok_or(MeterError::CalibrationRange)?;
    if has_record && !replace {
        return Err(MeterError::AlreadyCalibrated);
    }
    Ok(new)
}

fn voltage(nominal_mv: u16, offset_mv: i32, gain_ppm: i32) -> u16 {
    corrected(i32::from(nominal_mv), offset_mv, gain_ppm).clamp(0, i32::from(u16::MAX)) as u16
}

/// `(nominal - offset) x (1 + gain)`, rounded. The largest product is a `u16` voltage of 65 535 mV less its offset
/// times [`VBUS_GAIN_MAX_PPM`], 1.97e9, which an `i32` holds; an `i16` current times its gain is smaller.
fn corrected(nominal: i32, offset: i32, gain_ppm: i32) -> i32 {
    let value = nominal - offset;
    let product = value * gain_ppm;
    let half = if product < 0 { -500_000 } else { 500_000 };
    value + (product + half) / 1_000_000
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every constant at `sign` times its limit.
    fn at_the_limits(sign: i32) -> Constants {
        Constants {
            vbus_in_offset_mv: sign * VBUS_OFFSET_MAX_MV,
            vbus_in_gain_ppm: sign * VBUS_GAIN_MAX_PPM,
            vbus_plug_offset_mv: sign * VBUS_OFFSET_MAX_MV,
            vbus_plug_gain_ppm: sign * VBUS_GAIN_MAX_PPM,
            current_offset_ma: sign * CURRENT_OFFSET_MAX_MA,
            current_offset_20v_ma: sign * CURRENT_OFFSET_MAX_MA,
            current_gain_ppm: sign * CURRENT_GAIN_MAX_PPM,
        }
    }

    fn example() -> Calibration {
        Calibration::new(Constants {
            vbus_in_offset_mv: 12,
            vbus_in_gain_ppm: -4_000,
            vbus_plug_offset_mv: -7,
            vbus_plug_gain_ppm: 10_000,
            current_offset_ma: 30,
            current_offset_20v_ma: -60,
            current_gain_ppm: 20_000,
        })
        .unwrap()
    }

    #[test]
    fn nominal_changes_nothing() {
        let c = Calibration::NOMINAL;
        for mv in [0, 1, 5_000, 25_800, u16::MAX] {
            assert_eq!(c.vbus_in_mv(mv), mv);
            assert_eq!(c.vbus_plug_mv(mv), mv);
        }
        for ma in [i16::MIN, -3_000, 0, 1, 6_600, i16::MAX] {
            assert_eq!(c.current_ma(ma, 12_000), ma);
        }
    }

    #[test]
    fn corrects_offset_then_gain() {
        let c = example();
        // (5012 - 12) x 0.996
        assert_eq!(c.vbus_in_mv(5_012), 4_980);
        // (4993 + 7) x 1.01
        assert_eq!(c.vbus_plug_mv(4_993), 5_050);
        assert_eq!(c.vbus_in_mv(3), 0, "never below 0 V");
        // offset 30 mA at 5 V, -60 mA at 20 V, -15 mA half way
        assert_eq!(c.current_ma(30, 5_000), 0);
        assert_eq!(c.current_ma(-60, 20_000), 0);
        assert_eq!(c.current_ma(-15, 12_500), 0);
        assert_eq!(c.current_ma(1_030, 5_000), 1_020);
        assert_eq!(c.current_ma(-970, 5_000), -1_020);
    }

    #[test]
    fn the_offset_stays_at_its_ends_outside_5_to_20_v() {
        let c = example();
        assert_eq!(c.current_ma(500, 0), c.current_ma(500, 5_000));
        assert_eq!(c.current_ma(500, u16::MAX), c.current_ma(500, 20_000));
    }

    #[test]
    fn extreme_readings_do_not_overflow() {
        for sign in [-1, 1] {
            let c = Calibration::new(at_the_limits(sign)).unwrap();
            for mv in [0, u16::MAX] {
                c.vbus_in_mv(mv);
                c.vbus_plug_mv(mv);
                for ma in [i16::MIN, i16::MAX] {
                    c.current_ma(ma, mv);
                }
            }
        }
    }

    /// The table in the module docs: on a board without errors, where the nominal reading is the true value, the guard
    /// trips there whatever the constants.
    #[test]
    fn the_worst_constants_move_a_trip_point_only_so_far() {
        for (offset, gain) in [(-1, -1), (-1, 1), (1, -1), (1, 1)] {
            let c = Calibration::new(Constants {
                vbus_in_offset_mv: offset * VBUS_OFFSET_MAX_MV,
                vbus_in_gain_ppm: gain * VBUS_GAIN_MAX_PPM,
                vbus_plug_offset_mv: offset * VBUS_OFFSET_MAX_MV,
                vbus_plug_gain_ppm: gain * VBUS_GAIN_MAX_PPM,
                current_offset_ma: offset * CURRENT_OFFSET_MAX_MA,
                current_offset_20v_ma: offset * CURRENT_OFFSET_MAX_MA,
                current_gain_ppm: gain * CURRENT_GAIN_MAX_PPM,
            })
            .unwrap();
            assert!(c.vbus_in_mv(21_752) > 21_000, "{c:?}");
            assert!(c.vbus_plug_mv(21_752) > 21_000, "{c:?}");
            for vbus in [5_000, 20_000] {
                assert!(c.current_ma(3_780, vbus) > 3_300, "{c:?}");
                assert!(c.current_ma(-3_780, vbus) < -3_300, "{c:?}");
            }
        }
    }

    #[test]
    fn a_constant_over_its_limit_is_refused() {
        for sign in [-1, 1] {
            let limits = at_the_limits(sign);
            assert!(Calibration::new(limits).is_some());
            let over: [fn(&mut Constants) -> &mut i32; 7] = [
                |c| &mut c.vbus_in_offset_mv,
                |c| &mut c.vbus_in_gain_ppm,
                |c| &mut c.vbus_plug_offset_mv,
                |c| &mut c.vbus_plug_gain_ppm,
                |c| &mut c.current_offset_ma,
                |c| &mut c.current_offset_20v_ma,
                |c| &mut c.current_gain_ppm,
            ];
            for (n, field) in over.iter().enumerate() {
                let mut c = limits;
                *field(&mut c) += sign;
                assert_eq!(Calibration::new(c), None, "constant {n}, sign {sign}");
            }
        }
    }

    #[test]
    fn a_record_reads_back() {
        let limits = [-1, 1].map(|sign| Calibration::new(at_the_limits(sign)).unwrap());
        for c in [Calibration::NOMINAL, example(), limits[0], limits[1]] {
            assert_eq!(Calibration::decode(&c.encode()), Some(c));
        }
    }

    #[test]
    fn a_record_that_is_off_is_no_calibration() {
        let good = example().encode();
        assert_eq!(Calibration::decode(&[]), None);
        assert_eq!(Calibration::decode(&good[..RECORD_LEN - 1]), None);
        let mut longer = [0; RECORD_LEN + 1];
        longer[..RECORD_LEN].copy_from_slice(&good);
        assert_eq!(Calibration::decode(&longer), None);
        let mut format = good;
        format[0] = FORMAT + 1;
        assert_eq!(Calibration::decode(&format), None);
        let mut gain = good;
        gain[3..7].copy_from_slice(&(VBUS_GAIN_MAX_PPM + 1).to_le_bytes());
        assert_eq!(Calibration::decode(&gain), None);
        assert_eq!(Calibration::decode(&[0; RECORD_LEN]), None);
        assert_eq!(Calibration::decode(&[0xff; RECORD_LEN]), None);
    }

    #[test]
    fn the_api_value_converts_both_ways() {
        let api = Calibration::to_api(Some(example()));
        assert!(api.calibrated);
        assert_eq!(Calibration::from_api(&api), Some(example()));
        let nominal = Calibration::to_api(None);
        assert!(!nominal.calibrated);
        assert_eq!(Calibration::from_api(&nominal), Some(Calibration::NOMINAL));
    }

    #[test]
    fn a_stored_calibration_is_replaced_only_when_asked() {
        let api = Calibration::to_api(Some(example()));
        assert_eq!(to_store(false, &api, false), Ok(example()));
        assert_eq!(
            to_store(true, &api, false),
            Err(MeterError::AlreadyCalibrated)
        );
        assert_eq!(to_store(true, &api, true), Ok(example()));
    }

    #[test]
    fn the_limits_hold_for_a_replacement() {
        let mut api = Calibration::to_api(Some(example()));
        api.current_offset = Ampere::milli(CURRENT_OFFSET_MAX_MA + 1);
        for (has_record, replace) in [(false, false), (true, true)] {
            assert_eq!(
                to_store(has_record, &api, replace),
                Err(MeterError::CalibrationRange)
            );
        }
    }
}
