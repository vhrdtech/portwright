//! What the guard takes from the VBUS readings of one ADC update: the highest voltage of each side, and how long one was
//! above [`RATING_MV`] or the plug's above the receptacle's.
//!
//! The ADC measures against its own supply, so a VBUS code is a voltage only together with the supply at that moment,
//! which the VREFINT code of the same time gives. An average over the meter's window does not: charging a device of
//! 110 uF pulls VBUS under what the board's 3.3 V converter needs, the supply falls to 2.2 V for a few sequences, and a
//! constant 4.75 V then reads as 7 V.
//!
//! # Which supply a reading had
//!
//! VREFINT is converted once per sequence, after both VBUS: 0.1 to 0.2 ms before them lies the VREFINT of the sequence
//! before, 0.5 to 0.6 ms after them their own. The supply was between the two while it fell or rose, and the lower one is
//! taken: the supply alone, moving one way at any speed, never gives a trip. The cost is that a VBUS above a limit by less
//! than the supply moved between the two reads too low in that sequence. The next sequence with a steady supply shows
//! it, and the supply cannot go on moving: 3.6 V to 1.6 V, where the MCU resets, is all there is. With a steady supply
//! nothing is later than it was.
//!
//! Not covered is a dip that begins and ends between two VREFINT readings, within 0.7 ms: it trips, as no reading tells
//! it from a rise of VBUS. The converter of the board starts again with a ramp of about 1 ms, so its dips are longer.
//!
//! The times are those of rev B's base sequence. Rev A has no plug VBUS (its code is 0) and converts VREFINT last too: the
//! one before PA3 lies 0 to 0.3 ms ahead, its own 0.36 ms after, and the gap between two is 0.45 ms (base set) to 0.73 ms
//! (with H0 and the SBU pins, after an `adc` read of those). In that last set a dip of 1.15 ms can still trip.
//!
//! # Noise of one VREFINT reading
//!
//! The SNR of at least 60 dB (DS13560 rev 6, table 65) is 1.5 LSB rms per conversion, 0.26 LSB after the 32 of the
//! hardware oversampling, when it is white. Four times that is 1 LSB of about 1500: 4 mV at 5.5 V and 15 mV at 22 V, less
//! than one LSB of the VBUS reading itself (6 mV). So single readings need no filter.
//!
//! Below 3 V the offset can be off by 31 LSB on some chips (ES0548 rev 4, 2.6.6). VBUS and VREFINT shift together then: at
//! 4.75 V and 2.2 V about 1 % is left.
//!
//! # Readings that can't be trusted
//!
//! The guard judges every sequence, with the highest VBUS the codes allow:
//! - A VREFINT code that no supply of a running chip gives is left out and the other neighbour counts. With none left the
//!   supply is taken as 3.6 V, the most it may be. A deep dip is not such a case: the MCU resets first.
//! - A VBUS code at full scale says only that VBUS is at least that high. It counts as above 22 V, and reads as 23.7 V or
//!   more, which is over every limit a mode can have.

use core::num::NonZeroU32;

use crate::power::{
    HoldWatch, RATING_MV, Side, VBUS_BOTTOM_OHM, VBUS_TOP_OHM, divider_code_x16, divider_input_mv,
};

/// The supply at which the factory read VREFINT_CAL, mV.
const CAL_MV: u32 = 3_000;
/// VREFINT_CAL of a chip within the datasheet: 1.182 to 1.232 V at 3.0 V +-10 mV, and the ADC's error.
const CAL_CODES: core::ops::RangeInclusive<u16> = 1_595..=1_700;
/// For a chip whose VREFINT_CAL is blank: 1.212 V.
const CAL_TYPICAL: u16 = 1_654;

/// The highest supply the chip survives, mV (DS13560 rev 6, table 21).
const SUPPLY_MAX_MV: u32 = 4_000;
/// The highest supply in operation, mV.
const SUPPLY_OPERATING_MAX_MV: u32 = 3_600;
/// The supply in normal operation, mV.
const SUPPLY_NOMINAL_MV: u32 = 3_300;
/// Under this the chip is in reset, mV (power-down reset, DS13560 rev 6, table 26).
const SUPPLY_MIN_MV: u32 = 1_600;

/// From here a VBUS code is at full scale, 1/16 LSB: one code less than all 32 conversions at 4095.
const CLIPPED_X16: u32 = 4_094 * 16;

/// [`RATING_MV`] as a code at the supply [`CAL_MV`]. Past full scale, as it is only compared.
const RATING_AT_CAL_X16: u32 = at_cal_x16(RATING_MV as u32);

// the products compared below fit 32 bits: a code and VREFINT_CAL, the rating and the highest VREFINT code, two codes
const _: () = {
    let cal_x16 = *CAL_CODES.end() as u64 * 16;
    let vref_max_x16 = cal_x16 * CAL_MV as u64 / SUPPLY_MIN_MV as u64;
    assert!(u16::MAX as u64 * cal_x16 <= u32::MAX as u64);
    assert!(RATING_AT_CAL_X16 as u64 * vref_max_x16 <= u32::MAX as u64);
    assert!(u16::MAX as u64 * vref_max_x16 <= u32::MAX as u64);
};

/// A VBUS as a code at the supply [`CAL_MV`].
const fn at_cal_x16(mv: u32) -> u32 {
    divider_code_x16(mv, CAL_MV, VBUS_TOP_OHM, VBUS_BOTTOM_OHM)
}

/// The codes of one ADC sequence, in 1/16 of a 12 bit code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Round {
    /// Receptacle VBUS, PA3.
    pub receptacle_x16: u32,
    /// Plug VBUS, PA5.
    pub plug_x16: u32,
    /// VREFINT, converted after both.
    pub vref_x16: u32,
}

/// A VBUS code and the VREFINT code that stands for its supply.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    code_x16: u32,
    vref_x16: NonZeroU32,
}

impl Reading {
    const ZERO: Self = Reading {
        code_x16: 0,
        vref_x16: NonZeroU32::MIN,
    };

    /// The one of the higher voltage, without a division.
    fn max(self, other: Self) -> Self {
        if other.code_x16 * self.vref_x16.get() > self.code_x16 * other.vref_x16.get() {
            other
        } else {
            self
        }
    }
}

/// Both sides of the plug's switch in the newest sequence that held plug VBUS above the receptacle's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Above {
    pub plug: Reading,
    pub receptacle: Reading,
}

/// What [`VbusGuard::update`] finds in one ADC update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Worst {
    /// The highest receptacle VBUS.
    pub receptacle: Reading,
    /// The highest plug VBUS.
    pub plug: Reading,
    /// Either VBUS stayed above [`RATING_MV`] for [`crate::power::VBUS_HOLD_US`].
    pub above_rating: bool,
    /// Plug VBUS stayed above the receptacle's by more than the margin for that time.
    pub plug_above: Option<Above>,
    /// A VREFINT code was none of a running chip.
    pub vref_implausible: bool,
}

/// The supply during one sequence, as the VREFINT codes before and after its VBUS readings.
#[derive(Clone, Copy)]
struct Supply {
    /// The higher code, the lower supply.
    low: NonZeroU32,
    /// The lower code, the higher supply.
    high: NonZeroU32,
}

/// Judges the VBUS readings of every ADC sequence, on over the updates.
#[derive(Clone, Debug)]
pub struct VbusGuard {
    /// VREFINT_CAL in 1/16 LSB, the VREFINT code at [`CAL_MV`].
    cal_x16: u32,
    /// VREFINT codes of a running chip.
    vref_min_x16: u32,
    vref_max_x16: u32,
    /// VREFINT of the sequence before, `None` when it is unknown or implausible.
    before: Option<NonZeroU32>,
    rating: HoldWatch,
    reverse: HoldWatch,
}

impl VbusGuard {
    /// For a chip with the factory reading `vrefint_cal`. One outside the datasheet is replaced by the typical one.
    pub const fn new(vrefint_cal: u16) -> Self {
        let cal = if *CAL_CODES.start() <= vrefint_cal && vrefint_cal <= *CAL_CODES.end() {
            vrefint_cal
        } else {
            CAL_TYPICAL
        };
        let cal_x16 = cal as u32 * 16;
        Self {
            cal_x16,
            vref_min_x16: cal_x16 * CAL_MV / SUPPLY_MAX_MV,
            vref_max_x16: cal_x16 * CAL_MV / SUPPLY_MIN_MV,
            before: None,
            rating: HoldWatch::new(),
            reverse: HoldWatch::new(),
        }
    }

    /// Sequences were lost: the last VREFINT is no neighbour of the next one.
    pub fn lost_rounds(&mut self) {
        self.before = None;
    }

    /// The sequences of one ADC update, oldest first, each `sequence_us` long. `margin_mv`: how far plug VBUS may be above
    /// the receptacle's, up to [`crate::power::REVERSE_MARGIN_MAX_MV`].
    pub fn update(
        &mut self,
        rounds: impl Iterator<Item = Round>,
        margin_mv: u32,
        sequence_us: u32,
    ) -> Worst {
        let margin_x16 = at_cal_x16(margin_mv);
        let mut worst = Worst {
            receptacle: Reading::ZERO,
            plug: Reading::ZERO,
            above_rating: false,
            plug_above: None,
            vref_implausible: false,
        };
        for round in rounds {
            let after = NonZeroU32::new(round.vref_x16)
                .filter(|vref| (self.vref_min_x16..=self.vref_max_x16).contains(&vref.get()));
            worst.vref_implausible |= after.is_none();
            let supply = self.supply(self.before, after);
            self.before = after;

            let receptacle = self.reading(round.receptacle_x16, supply);
            let plug = self.reading(round.plug_x16, supply);
            worst.receptacle = worst.receptacle.max(receptacle);
            worst.plug = worst.plug.max(plug);

            let highest_x16 = round.receptacle_x16.max(round.plug_x16);
            let side = if highest_x16 >= CLIPPED_X16 {
                Side::Above(())
            } else {
                self.side(highest_x16, RATING_AT_CAL_X16, supply, ())
            };
            worst.above_rating |= self.rating.see(side, sequence_us).is_some();

            // one supply for both, so their difference is judged like a voltage
            let difference_x16 = round.plug_x16.saturating_sub(round.receptacle_x16);
            let side = self.side(
                difference_x16,
                margin_x16,
                supply,
                Above { plug, receptacle },
            );
            if let Some(above) = self.reverse.see(side, sequence_us) {
                worst.plug_above = Some(above);
            }
        }
        worst
    }

    /// The nominal VBUS of `reading`, mV.
    pub fn nominal_mv(&self, reading: Reading) -> u16 {
        // the supply is at most SUPPLY_MAX_MV: every reading but the empty one has a plausible VREFINT
        let vref_x16 = reading.vref_x16;
        let vdda_mv = (CAL_MV * self.cal_x16 + vref_x16.get() / 2) / vref_x16;
        divider_input_mv(reading.code_x16, vdda_mv.min(SUPPLY_MAX_MV))
    }

    /// The supply between two VREFINT codes, either of which can be missing.
    fn supply(&self, before: Option<NonZeroU32>, after: Option<NonZeroU32>) -> Supply {
        match (before.or(after), after.or(before)) {
            (Some(before), Some(after)) => Supply {
                low: before.max(after),
                high: before.min(after),
            },
            _ => {
                let vref = self.vref_at(SUPPLY_OPERATING_MAX_MV);
                Supply {
                    low: vref,
                    high: vref,
                }
            }
        }
    }

    /// The VREFINT code at a supply of `mv`.
    fn vref_at(&self, mv: u32) -> NonZeroU32 {
        NonZeroU32::new(self.cal_x16 * CAL_MV / mv).unwrap_or(NonZeroU32::MIN)
    }

    /// A VBUS code with the supply it is converted with.
    fn reading(&self, code_x16: u32, supply: Supply) -> Reading {
        let vref_x16 = if code_x16 >= CLIPPED_X16 {
            supply.high.min(self.vref_at(SUPPLY_NOMINAL_MV))
        } else {
            supply.low
        };
        Reading { code_x16, vref_x16 }
    }

    /// Where `code_x16` is against a limit given as the code at [`CAL_MV`]: `code / vref > limit / cal`, multiplied out.
    fn side<T>(&self, code_x16: u32, limit_x16: u32, supply: Supply, sampled: T) -> Side<T> {
        let code = code_x16 * self.cal_x16;
        if code > limit_x16 * supply.low.get() {
            Side::Above(sampled)
        } else if code > limit_x16 * supply.high.get() {
            Side::Unclear
        } else {
            Side::Below
        }
    }
}

#[cfg(test)]
mod tests;
