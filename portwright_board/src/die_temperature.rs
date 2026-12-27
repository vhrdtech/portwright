//! The die temperature from the STM32G0's sensor and its two factory points (FW-106).
//!
//! ST measures the sensor at 30 °C (TS_CAL1) and at 130 °C (TS_CAL2), both within ±5 °C and with the ADC's reference at
//! 3.0 V (DS13560 rev 6, table 5). The line through them takes this chip's own slope (RM0444 rev 6, temperature sensor
//! calculation). A part without a usable TS_CAL2 gets the typical slope through TS_CAL1.

use core::num::NonZeroU16;

/// Reference voltage of both factory readings, mV.
pub const CAL_VREF_MV: u32 = 3_000;

/// Full scale of the 12 bit ADC.
const FULL_SCALE: i32 = 4_095;
/// Temperature of TS_CAL1, 0.01 °C.
const CAL1_CDEG: i32 = 3_000;
/// From TS_CAL1 to TS_CAL2, 0.01 °C.
const SPAN_CDEG: i32 = 10_000;
/// The span at the typical slope of 2.5 mV/°C (DS13560 rev 6, table 70), in 1/16 of a code at [`CAL_VREF_MV`]:
/// 250 mV.
const TYPICAL_SPAN_X16: NonZeroU16 =
    NonZeroU16::new((250 * FULL_SCALE as u32 * 16 / CAL_VREF_MV) as u16)
        .expect("a sensor has a slope");
/// The spans in codes a chip can have. The slope is 2.3 to 2.7 mV/°C (table 70), and each of the two temperatures is up
/// to 5 °C off, so 90 °C to 110 °C lie between the readings: 282.6 to 405.4 codes.
const SPAN_CODES: core::ops::RangeInclusive<u16> = 282..=406;

/// The line from sensor readings to temperature of one chip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Line {
    cal1_x16: i32,
    span_x16: NonZeroU16,
    two_points: bool,
}

impl Line {
    /// The line through the factory readings `ts_cal1` and `ts_cal2`. A TS_CAL2 that is blank or gives a slope the
    /// sensor can't have is left out.
    pub fn new(ts_cal1: u16, ts_cal2: u16) -> Self {
        let span_x16 = ts_cal2
            .checked_sub(ts_cal1)
            .filter(|span| i32::from(ts_cal2) <= FULL_SCALE && SPAN_CODES.contains(span))
            .and_then(|span| NonZeroU16::new(span * 16));
        Self {
            cal1_x16: i32::from(ts_cal1).min(FULL_SCALE) * 16,
            span_x16: span_x16.unwrap_or(TYPICAL_SPAN_X16),
            two_points: span_x16.is_some(),
        }
    }

    /// Whether the line goes through both factory points; else its slope is the typical one.
    pub fn is_two_points(&self) -> bool {
        self.two_points
    }

    /// The temperature in 0.01 °C of a sensor reading `code_x16`, in 1/16 of a 12 bit code, at the reference voltage
    /// `vdda_mv` (up to 5 V).
    pub fn cdeg(&self, code_x16: u16, vdda_mv: u32) -> i16 {
        // what the ADC would read at the reference of the factory points: at most 65 535 x 5 / 3
        let at_cal_x16 = (u32::from(code_x16) * vdda_mv / CAL_VREF_MV) as i32;
        // at most 109 225 x 10 000: fits i32
        let cdeg =
            CAL1_CDEG + (at_cal_x16 - self.cal1_x16) * SPAN_CDEG / i32::from(self.span_x16.get());
        cdeg.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 0.76 V at 30 °C, and 2.5 mV/°C from there.
    const CAL1: u16 = 1_037;
    const CAL2: u16 = 1_378;

    #[test]
    fn the_factory_readings_give_their_temperatures() {
        for (cal1, cal2) in [(CAL1, CAL2), (1_013, 1_300), (1_072, 1_470)] {
            let line = Line::new(cal1, cal2);
            assert!(line.is_two_points(), "{cal1} {cal2}");
            assert_eq!(line.cdeg(cal1 * 16, CAL_VREF_MV), 3_000);
            assert_eq!(line.cdeg(cal2 * 16, CAL_VREF_MV), 13_000);
            assert_eq!(line.cdeg((cal1 + cal2) * 8, CAL_VREF_MV), 8_000);
        }
    }

    #[test]
    fn the_supply_does_not_move_it() {
        let line = Line::new(CAL1, CAL2);
        // the same sensor voltage at 3.3 V reads fewer codes
        let code_x16 = (u32::from(CAL1) * 16 * CAL_VREF_MV / 3_300) as u16;
        assert!((line.cdeg(code_x16, 3_300) - 3_000).abs() <= 4);
    }

    #[test]
    fn without_a_second_point_the_slope_is_typical() {
        // blank flash, zeros, equal points, a slope no sensor has, above full scale
        for cal2 in [0xffff, 0, CAL1, CAL1 + 281, CAL1 + 407, 4_096] {
            let line = Line::new(CAL1, cal2);
            assert!(!line.is_two_points(), "{cal2}");
            assert_eq!(line.cdeg(CAL1 * 16, CAL_VREF_MV), 3_000);
            // 100 mV above: 40 °C
            let code_x16 = CAL1 * 16 + (100 * 4_095 * 16 / 3_000) as u16;
            assert!((line.cdeg(code_x16, CAL_VREF_MV) - 7_000).abs() <= 2);
        }
    }

    #[test]
    fn no_reading_overflows() {
        for (cal1, cal2) in [(CAL1, CAL2), (0, 0), (0xffff, 0xffff), (0, 282)] {
            let line = Line::new(cal1, cal2);
            for code in [0, u16::MAX] {
                for vdda in [0, 5_000] {
                    line.cdeg(code, vdda);
                }
            }
        }
    }
}
