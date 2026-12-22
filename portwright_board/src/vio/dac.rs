//! From a VIO level to the DAC's code and back to what the ADC may read (B153B sheet 9, notes_b153b.md N13).
//!
//! `VIO_SP` (PA4) goes through a filter to a TLV9061 whose feedback gives the output [`GAIN_PERCENT`].

/// VIO over `VIO_SP`: 1 + (R907 2K2 parallel R910 4K7) / R906 10K = 1.1499.
const GAIN_PERCENT: u32 = 115;

/// Full scale of the 12 bit DAC.
const FULL_SCALE: u32 = 4095;

/// The highest level a DAC code may ask for, whatever the caller wants: 3.3 V and the 3 % of the accuracy limit
/// (`hw/b153_portwright` io_protection s27, decision 3).
pub const CLAMP_MV: u16 = 3400;

/// The VDDA readings a code is computed from: 3.3 V +-5 %. The LDO holds 3 %, so anything else is a wrong reading, and
/// one that is too low would give a level that is too high.
pub const VDDA_MIN_MV: u16 = 3135;
pub const VDDA_MAX_MV: u16 = 3465;

/// Share of the level VIO may be off by: the accuracy limit of io_protection s27, whose worst case is 1.83 %.
const TOLERANCE_PERCENT: u16 = 3;
/// What the read-back may add, mV (`hw/b153_portwright/test/verify_b153b.md` SBU-2).
const READ_BACK_MV: u16 = 20;

/// VDDA reads outside [`VDDA_MIN_MV`] to [`VDDA_MAX_MV`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VddaOutOfRange;

/// A DAC code for a level of at most [`CLAMP_MV`]. [`Code::new`] is the only way to one, so nothing drives the DAC
/// higher.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Code(u16);

impl Code {
    /// The code for `level_mv` with VDDA, the DAC's reference, at `vdda_mv`.
    pub fn new(level_mv: u16, vdda_mv: u16) -> Result<Self, VddaOutOfRange> {
        if !(VDDA_MIN_MV..=VDDA_MAX_MV).contains(&vdda_mv) {
            return Err(VddaOutOfRange);
        }
        const {
            assert!(
                CLAMP_MV as u32 * FULL_SCALE <= u32::MAX / 100,
                "the code's product must fit 32 bits"
            );
            assert!(
                CLAMP_MV as u32 * 100 < VDDA_MIN_MV as u32 * GAIN_PERCENT,
                "the clamp must be within the DAC's full scale"
            );
        }
        let level = u32::from(level_mv.min(CLAMP_MV)) * FULL_SCALE * 100;
        let step = u32::from(vdda_mv) * GAIN_PERCENT;
        Ok(Self(((level + step / 2) / step) as u16)) // below 4096 by the assertions above
    }

    /// For the DAC's 12 bit right-aligned data register.
    pub const fn bits(self) -> u16 {
        self.0
    }
}

/// Whether VIO set to `level_mv` may read `read_mv`.
pub const fn in_tolerance(level_mv: u16, read_mv: u16) -> bool {
    let limit = (level_mv as u32 * TOLERANCE_PERCENT as u32) / 100 + READ_BACK_MV as u32;
    level_mv.abs_diff(read_mv) as u32 <= limit
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vio::{DAC_MAX_MV, DAC_MIN_MV};

    /// VIO in mV with the feedback resistors off by `r_top` and `r_bottom`.
    fn vio_mv(code: Code, vdda_mv: u16, r_top: f64, r_bottom: f64) -> f64 {
        let top = 2200.0 * 4700.0 / 6900.0 * r_top;
        let sp = f64::from(code.bits()) / 4095.0 * f64::from(vdda_mv);
        sp * (1.0 + top / (10_000.0 * r_bottom))
    }

    const VDDA: [u16; 5] = [VDDA_MIN_MV, 3201, 3300, 3399, VDDA_MAX_MV];

    #[test]
    fn nominal_board_gives_the_level_over_vdda() {
        for vdda in VDDA {
            for level in [DAC_MIN_MV, 1800, 2500, DAC_MAX_MV] {
                let vio = vio_mv(Code::new(level, vdda).unwrap(), vdda, 1.0, 1.0);
                assert!((vio - f64::from(level)).abs() < 1.5, "{level} {vdda} {vio}");
            }
        }
    }

    #[test]
    fn one_percent_resistors_stay_in_tolerance() {
        for vdda in VDDA {
            for level in [DAC_MIN_MV, DAC_MAX_MV] {
                for (top, bottom) in [(1.01, 0.99), (0.99, 1.01)] {
                    let vio = vio_mv(Code::new(level, vdda).unwrap(), vdda, top, bottom);
                    assert!((vio / f64::from(level) - 1.0).abs() < 0.004, "{vio}");
                    assert!(in_tolerance(level, vio.round() as u16), "{level} {vio}");
                }
            }
        }
    }

    #[test]
    fn code_is_clamped_for_any_level() {
        for vdda in VDDA {
            let clamp = Code::new(CLAMP_MV, vdda).unwrap();
            assert_eq!(Code::new(CLAMP_MV + 1, vdda), Ok(clamp));
            assert_eq!(Code::new(u16::MAX, vdda), Ok(clamp));
            let vio = vio_mv(clamp, vdda, 1.0, 1.0);
            assert!((vio - f64::from(CLAMP_MV)).abs() < 1.5, "{vio}");
        }
    }

    /// DS13560 table 66: the buffered output reaches 0.2 V to VDDA - 0.2 V.
    #[test]
    fn range_is_within_the_buffered_output() {
        for (level, vdda) in [(DAC_MIN_MV, VDDA_MAX_MV), (DAC_MAX_MV, VDDA_MIN_MV)] {
            let code = Code::new(level, vdda).unwrap();
            let sp = f64::from(code.bits()) / 4095.0 * f64::from(vdda);
            assert!((200.0..=f64::from(vdda) - 200.0).contains(&sp), "{sp}");
        }
    }

    #[test]
    fn wrong_vdda_reading_gives_no_code() {
        for vdda in [0, VDDA_MIN_MV - 1, VDDA_MAX_MV + 1, u16::MAX] {
            assert_eq!(Code::new(1800, vdda), Err(VddaOutOfRange));
        }
    }

    #[test]
    fn tolerance_at_the_range_ends() {
        assert!(in_tolerance(1200, 1256) && in_tolerance(1200, 1144));
        assert!(!in_tolerance(1200, 1257) && !in_tolerance(1200, 1143));
        assert!(in_tolerance(3300, 3419) && !in_tolerance(3300, 3420));
        assert!(!in_tolerance(3300, 0));
    }
}
