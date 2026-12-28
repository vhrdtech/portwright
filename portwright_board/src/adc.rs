//! The channels of `adc` (`ww_adc::Adc`, API-12): their order, names, units and ranges, and what `adc.capabilities`
//! answers. Calibrated values are integers in the channel's prefix (mV, mA, mK).

use shrink_wrap::{MaxLen, RefVec};
use ww_adc::{AdcCapabilities, ChannelInfo};
use ww_si::ww_numeric::NumericValue;
use ww_si::{Prefix, SIExpr, units};

/// What a channel measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Channel {
    /// VBUS of the host side.
    VbusIn,
    /// The current through the board.
    Current,
    /// The MCU's supply.
    Vdda,
    /// The die temperature.
    Temperature,
    /// The button and the slide switch on their resistors.
    Button,
    /// The header's H0.
    H0,
    /// The plug's SBU1.
    Sbu1,
    /// The plug's SBU2.
    Sbu2,
    /// VBUS of the plug.
    VbusPlug,
}

#[derive(Clone, Copy)]
enum Unit {
    Volt,
    Ampere,
    Kelvin,
}

/// In API order: `adc.read(n)` is `CHANNELS[n]`.
pub const CHANNELS: [Channel; 9] = [
    Channel::VbusIn,
    Channel::Current,
    Channel::Vdda,
    Channel::Temperature,
    Channel::Button,
    Channel::H0,
    Channel::Sbu1,
    Channel::Sbu2,
    Channel::VbusPlug,
];

impl Unit {
    /// The unit by its identity, which every host's table of built-in units lists: a `Def` would put each unit's
    /// full definition into flash and on the wire.
    const fn expr(self) -> SIExpr<'static> {
        let expr = match self {
            Unit::Volt => <units::Volt as ww_si::Unit>::EXPR,
            Unit::Ampere => <units::Ampere as ww_si::Unit>::EXPR,
            // °C is a point on the kelvin scale, which `AnyQuantity` doesn't carry yet (WireWeaver STD-74): the
            // channel reads kelvins
            Unit::Kelvin => <units::Kelvin as ww_si::Unit>::EXPR,
        };
        match expr.def() {
            Some(def) => SIExpr::Ref(def.id),
            None => SIExpr::named(expr),
        }
    }
}

/// 12 bit converter, values in milli units: V (VDDA up to 3.6 V, VBUS through the 10K / 1K62 divider up to 25.8 V),
/// A (+-7.2 A), mK.
///
/// On a board with a calibration (`meter.calibration`) the channels of the meter are `calibrated`.
const fn info(channel: Channel, board_calibrated: bool) -> ChannelInfo<'static> {
    let (name, unit, min, max) = match channel {
        Channel::VbusIn => ("vbus_in", Unit::Volt, 0, 25_800),
        Channel::Current => ("current", Unit::Ampere, -7_200, 7_200),
        Channel::Vdda => ("vdda", Unit::Volt, 0, 3_600),
        Channel::Temperature => ("temperature", Unit::Kelvin, 233_150, 398_150),
        Channel::Button => ("button", Unit::Volt, 0, 3_600),
        Channel::H0 => ("h0", Unit::Volt, 0, 3_600),
        Channel::Sbu1 => ("sbu1", Unit::Volt, 0, 3_600),
        Channel::Sbu2 => ("sbu2", Unit::Volt, 0, 3_600),
        Channel::VbusPlug => ("vbus_plug", Unit::Volt, 0, 25_800),
    };
    ChannelInfo {
        name: MaxLen::new_unchecked(name),
        unit: unit.expr(),
        prefix: Prefix::Milli,
        min: NumericValue::I32(min),
        max: NumericValue::I32(max),
        bits: ww_si::Fixed::new(12),
        calibrated: board_calibrated
            && matches!(
                channel,
                Channel::VbusIn | Channel::Current | Channel::VbusPlug
            ),
        // streams and captures don't exist yet (AdcStream, later)
        raw_to_value: None,
    }
}

const fn infos(board_calibrated: bool) -> [ChannelInfo<'static>; CHANNELS.len()] {
    let mut infos = [const { info(Channel::VbusIn, false) }; CHANNELS.len()];
    let mut index = 0;
    while index < CHANNELS.len() {
        infos[index] = info(CHANNELS[index], board_calibrated);
        index += 1;
    }
    infos
}

static INFOS: [ChannelInfo<'static>; CHANNELS.len()] = infos(false);
static INFOS_CALIBRATED: [ChannelInfo<'static>; CHANNELS.len()] = infos(true);

/// What `adc.capabilities` answers, on a board with or without a calibration.
pub fn capabilities(board_calibrated: bool) -> AdcCapabilities<'static> {
    AdcCapabilities {
        channels: MaxLen::new_unchecked(RefVec::Slice {
            slice: if board_calibrated {
                &INFOS_CALIBRATED
            } else {
                &INFOS
            },
        }),
    }
}
