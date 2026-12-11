//! VIO (FW-81): the signal level of the plug SBU lines and the header lines H1..H3, the levels a board takes and the
//! check of a level a host asks for (`vio.level`).
//!
//! Rev B makes VIO with the MCU's DAC (PA4) and an op-amp follower, 1.2 to 3.3 V (B153B notes N13). Rev A has a fixed
//! 3.3 V on the header and selects V_SBU with PD3, which its firmware holds at 3.3 V.

use crate::power::{milli, volt};
use portwright_api::{VioError, VioRange};
use ww_si::Volt;

/// The level of a fixed supply, and the level VIO starts at.
pub const FIXED_MV: u16 = 3300;
/// The lowest level of rev B's DAC supply.
pub const DAC_MIN_MV: u16 = 1200;
/// The highest level of rev B's DAC supply; the firmware clamps the DAC code here, below its 3.57 V full scale.
pub const DAC_MAX_MV: u16 = 3300;

/// How a board makes VIO.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Supply {
    /// One level, [`FIXED_MV`]: rev A, and a rev B firmware that does not drive the DAC yet.
    Fixed,
    /// Rev B's DAC and follower, [`DAC_MIN_MV`] to [`DAC_MAX_MV`].
    Dac,
}

impl Supply {
    /// The lowest and highest level in mV.
    pub const fn range_mv(self) -> (u16, u16) {
        match self {
            Supply::Fixed => (FIXED_MV, FIXED_MV),
            Supply::Dac => (DAC_MIN_MV, DAC_MAX_MV),
        }
    }

    /// `vio.range`.
    pub fn range(self) -> VioRange {
        let (min, max) = self.range_mv();
        VioRange {
            min: volt(min.into()),
            max: volt(max.into()),
        }
    }

    /// The level in mV that `level` sets, or why it is refused: [`VioError::Fixed`] for any other level on a fixed
    /// supply, [`VioError::Range`] outside the DAC's range or for a value that is no whole number of mV we can read.
    pub fn check(self, level: &Volt) -> Result<u16, VioError> {
        let mv = milli(level.prefix, &level.value).and_then(|mv| u16::try_from(mv).ok());
        let (min, max) = self.range_mv();
        match (self, mv) {
            (Supply::Fixed, Some(mv)) if mv == FIXED_MV => Ok(mv),
            (Supply::Fixed, _) => Err(VioError::Fixed {
                level: volt(FIXED_MV.into()),
            }),
            (Supply::Dac, Some(mv)) if (min..=max).contains(&mv) => Ok(mv),
            (Supply::Dac, _) => Err(Self::Dac.range_error()),
        }
    }

    /// [`VioError::Range`] with this supply's range.
    fn range_error(self) -> VioError {
        let VioRange { min, max } = self.range();
        VioError::Range { min, max }
    }
}

/// The level in mV of a line that is at VIO, or at the MCU's 3.3 V otherwise (`on_vio` false).
pub const fn line_mv(on_vio: bool, vio_mv: u16) -> u16 {
    if on_vio { vio_mv } else { FIXED_MV }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ww_si::Prefix;
    use ww_si::ww_numeric::NumericValue;

    fn v(prefix: Prefix, value: NumericValue) -> Volt {
        Volt::new(prefix, value)
    }

    #[test]
    fn fixed_takes_only_its_level() {
        assert_eq!(Supply::Fixed.check(&volt(3300)), Ok(3300));
        assert_eq!(
            Supply::Fixed.check(&v(Prefix::Deci, NumericValue::U16(33))),
            Ok(3300)
        );
        assert_eq!(
            Supply::Fixed.check(&volt(1800)),
            Err(VioError::Fixed { level: volt(3300) })
        );
        assert_eq!(
            Supply::Fixed.range(),
            VioRange {
                min: volt(3300),
                max: volt(3300)
            }
        );
    }

    #[test]
    fn dac_takes_its_range() {
        assert_eq!(Supply::Dac.check(&volt(1200)), Ok(1200));
        assert_eq!(Supply::Dac.check(&volt(1800)), Ok(1800));
        assert_eq!(Supply::Dac.check(&volt(3300)), Ok(3300));
        let range = Err(VioError::Range {
            min: volt(1200),
            max: volt(3300),
        });
        assert_eq!(Supply::Dac.check(&volt(1199)), range);
        assert_eq!(Supply::Dac.check(&volt(3301)), range);
        assert_eq!(Supply::Dac.check(&volt(-1800)), range);
        assert_eq!(
            Supply::Dac.check(&v(Prefix::Mega, NumericValue::U8(1))),
            range
        );
    }
}
