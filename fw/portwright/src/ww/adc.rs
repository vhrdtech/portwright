//! `adc`: ADC1 channels by index with names (`ww_adc::Adc`, API-12), from the same sequence as the meter
//! (`src/adc.rs`). Calibrated values are integers in the channel's prefix (mV, mA, m°C).
//!
//! `h0` (the header's H0), `vbus_plug` (the plug's VBUS) and `sbu1` / `sbu2` (the plug's SBU lines, FW-99) are not
//! sampled while the base set runs: a read of one switches the ADC task to a larger set (a few ms gap in
//! `meter.reading`), and it stays there. While a function has the pin, a read answers `InUse` with its name.
//! The SBU lines reach the converter through a level shifter on VIO: without VIO a read answers `NoPower`.

use super::meter::readings;
use super::{Context, ServerState};
use crate::adc::{self, ChannelSet, Readings};
use embassy_time::{Duration, Instant, Timer};
use portwright_api::Cause;
use portwright_board::pins::{Denied, Holder};
use portwright_board::vio::sequence::READING_MS;
use wire_weaver::CommonError;
use wire_weaver::prelude::*;
use ww_adc::{AdcCapabilities, AdcError, ChannelInfo, Reading};
use ww_si::ww_numeric::NumericValue;
use ww_si::{Prefix, SIExpr, Second, units};

/// How long a read of an extended channel waits for the set switch.
const SWITCH_WAIT: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ch {
    VbusIn,
    Current,
    Vdda,
    Temperature,
    Button,
    H0,
    Sbu1,
    Sbu2,
    VbusPlug,
}

impl Ch {
    /// The set that samples the channel.
    const fn set(self) -> ChannelSet {
        match self {
            Ch::VbusIn | Ch::VbusPlug | Ch::Current | Ch::Vdda | Ch::Temperature | Ch::Button => {
                ChannelSet::Base
            }
            Ch::H0 => ChannelSet::Extended,
            Ch::Sbu1 | Ch::Sbu2 => ChannelSet::Full,
        }
    }
}

/// In API order: `adc.read(n)` is `CHANNELS[n]`.
const CHANNELS: [(Ch, &str, Unit); 9] = [
    (Ch::VbusIn, "vbus_in", Unit::Volt),
    (Ch::Current, "current", Unit::Ampere),
    (Ch::Vdda, "vdda", Unit::Volt),
    (Ch::Temperature, "temperature", Unit::Kelvin),
    (Ch::Button, "button", Unit::Volt),
    (Ch::H0, "h0", Unit::Volt),
    (Ch::Sbu1, "sbu1", Unit::Volt),
    (Ch::Sbu2, "sbu2", Unit::Volt),
    (Ch::VbusPlug, "vbus_plug", Unit::Volt),
];

#[derive(Clone, Copy)]
enum Unit {
    Volt,
    Ampere,
    Kelvin,
}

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

/// `Some((value in the prefix, raw code))`, `None` for a channel the running set doesn't sample.
fn value_of(ch: Ch, r: &Readings) -> Option<(i32, u16)> {
    Some(match ch {
        Ch::VbusIn => (r.input_voltage_mv as i32, r.raw.input_voltage),
        Ch::Current => (r.input_current_ma as i32, r.raw.input_current),
        Ch::Vdda => (r.vdda_mv as i32, r.raw.vref),
        Ch::Temperature => (r.temp_cdeg as i32 * 10 + 273_150, r.raw.temp),
        Ch::Button => (r.button_switch_mv as i32, r.raw.button_switch),
        Ch::H0 => (r.h0_mv? as i32, r.raw.h0),
        Ch::Sbu1 => (r.sbu1_mv? as i32, r.raw.sbu1),
        Ch::Sbu2 => (r.sbu2_mv? as i32, r.raw.sbu2),
        Ch::VbusPlug => (r.vbus_plug_mv as i32, r.raw.vbus_plug),
    })
}

/// 12 bit converter, values in milli units: V (VDDA up to 3.6 V, VBUS through the 10K / 1K62 divider up to 25.8 V),
/// A (+-7.2 A), m°C.
///
/// On a board with a calibration (`meter.calibration`) the channels of the meter are `calibrated`.
const fn info(index: usize, board_calibrated: bool) -> ChannelInfo<'static> {
    let (ch, name, unit) = CHANNELS[index];
    let (min, max) = match unit {
        Unit::Volt if matches!(ch, Ch::VbusIn | Ch::VbusPlug) => (0, 25_800),
        Unit::Volt => (0, 3_600),
        Unit::Ampere => (-7_200, 7_200),
        Unit::Kelvin => (233_150, 398_150),
    };
    ChannelInfo {
        name: MaxLen::new_unchecked(name),
        unit: unit.expr(),
        prefix: Prefix::Milli,
        min: NumericValue::I32(min),
        max: NumericValue::I32(max),
        bits: ww_si::Fixed::new(12),
        calibrated: board_calibrated && matches!(ch, Ch::VbusIn | Ch::Current | Ch::VbusPlug),
        // streams and captures don't exist yet (AdcStream, later)
        raw_to_value: None,
    }
}

const fn channel_info(board_calibrated: bool) -> [ChannelInfo<'static>; CHANNELS.len()] {
    [
        info(0, board_calibrated),
        info(1, board_calibrated),
        info(2, board_calibrated),
        info(3, board_calibrated),
        info(4, board_calibrated),
        info(5, board_calibrated),
        info(6, board_calibrated),
        info(7, board_calibrated),
        info(8, board_calibrated),
    ]
}

static CHANNEL_INFO: [ChannelInfo<'static>; CHANNELS.len()] = channel_info(false);
static CHANNEL_INFO_CALIBRATED: [ChannelInfo<'static>; CHANNELS.len()] = channel_info(true);

/// Makes the pin of `ch` analog, or says which function has it. SBU needs VIO, the supply of the LSF0102 between the
/// plug and the pins, and the LSF0102 open.
fn sense(ch: Ch) -> Result<(), CommonError<'static, Cause>> {
    if matches!(ch, Ch::Sbu1 | Ch::Sbu2) {
        crate::vio::check_on().inspect_err(|_| {
            cnt::cnt!(adc_sbu_no_vio: u32);
        })?;
    }
    let sensed = match ch {
        Ch::H0 => crate::pins::sense_h0(),
        Ch::Sbu1 | Ch::Sbu2 => crate::pins::sense_sbu(),
        _ => Ok(()),
    };
    sensed.map_err(|by: Holder| {
        cnt::cnt!(adc_pin_in_use: u32);
        super::debug::common_error(Denied::InUse(by))
    })?;
    if matches!(ch, Ch::Sbu1 | Ch::Sbu2) {
        crate::expander::sense_sbu(true);
    }
    Ok(())
}

/// Whether `r` has `ch`. SBU counts once the whole average is from after the LSF0102 opened.
fn has(ch: Ch, r: &Readings) -> bool {
    let connected = !matches!(ch, Ch::Sbu1 | Ch::Sbu2)
        || crate::expander::sbu_open_ms()
            .is_some_and(|open| r.t_ms.wrapping_sub(open) as i32 >= READING_MS as i32);
    connected && value_of(ch, r).is_some()
}

/// Waits until the ADC task samples `ch`; `None` after [`SWITCH_WAIT`].
async fn sampled(ch: Ch) -> Option<Readings> {
    adc::set_channels(ch.set());
    let deadline = Instant::now() + SWITCH_WAIT;
    loop {
        if let Some(r) = adc::latest()
            && has(ch, &r)
        {
            return Some(r);
        }
        if Instant::now() >= deadline {
            return None;
        }
        Timer::after(Duration::from_millis(2)).await;
    }
}

impl ServerState {
    // ww_adc::Adc at adc

    pub(super) async fn adc_read(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        channel: ww_si::Index<ww_si::units::Channel, u8>,
    ) -> RpcResult<Result<Reading, wire_weaver::Error<'_, AdcError, Cause>>> {
        let Some(&(ch, _, _)) = CHANNELS.get(channel.get() as usize) else {
            return Ready(Err(AdcError::NoSuchChannel.into()));
        };
        if let Err(e) = sense(ch) {
            return Ready(Err(wire_weaver::Error::Common(e)));
        }
        let mut r = readings().await;
        if r.is_none_or(|r| !has(ch, &r)) {
            r = sampled(ch).await;
            // a debug probe's session can take SBU while this read waits: the level is its bus then
            if let Err(e) = sense(ch) {
                return Ready(Err(wire_weaver::Error::Common(e)));
            }
        }
        let Some(r) = r else {
            cnt::cnt!(adc_read_timeout: u32);
            return Ready(Err(wire_weaver::Error::Common(CommonError::Timeout)));
        };
        let Some((value, raw)) = value_of(ch, &r) else {
            return Ready(Err(wire_weaver::Error::Common(CommonError::Timeout)));
        };
        let t_ms = r.t_ms;
        Ready(Ok(Reading {
            value: NumericValue::I32(value),
            raw: raw as u32,
            t: Second::milli(t_ms as i32),
        }))
    }

    pub(super) fn adc_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<AdcCapabilities<'_>> {
        let slice: &[ChannelInfo<'_>] = if adc::calibration().is_some() {
            &CHANNEL_INFO_CALIBRATED
        } else {
            &CHANNEL_INFO
        };
        Ready(AdcCapabilities {
            channels: MaxLen::new_unchecked(RefVec::Slice { slice }),
        })
    }
}
