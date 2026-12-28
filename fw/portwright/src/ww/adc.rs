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
use portwright_board::adc::{CHANNELS, Channel};
use portwright_board::pins::{Denied, Holder};
use portwright_board::vio::sequence::READING_MS;
use wire_weaver::CommonError;
use wire_weaver::prelude::*;
use ww_adc::{AdcCapabilities, AdcError, Reading};
use ww_si::Second;
use ww_si::ww_numeric::NumericValue;

/// How long a read of an extended channel waits for the set switch.
const SWITCH_WAIT: Duration = Duration::from_millis(250);

/// The set that samples `channel`.
const fn set_of(channel: Channel) -> ChannelSet {
    match channel {
        Channel::VbusIn
        | Channel::VbusPlug
        | Channel::Current
        | Channel::Vdda
        | Channel::Temperature
        | Channel::Button => ChannelSet::Base,
        Channel::H0 => ChannelSet::Extended,
        Channel::Sbu1 | Channel::Sbu2 => ChannelSet::Full,
    }
}

/// `Some((value in the prefix, raw code))`, `None` for a channel the running set doesn't sample.
fn value_of(ch: Channel, r: &Readings) -> Option<(i32, u16)> {
    Some(match ch {
        Channel::VbusIn => (r.input_voltage_mv as i32, r.raw.input_voltage),
        Channel::Current => (r.input_current_ma as i32, r.raw.input_current),
        Channel::Vdda => (r.vdda_mv as i32, r.raw.vref),
        Channel::Temperature => (r.temp_cdeg as i32 * 10 + 273_150, r.raw.temp),
        Channel::Button => (r.button_switch_mv as i32, r.raw.button_switch),
        Channel::H0 => (r.h0_mv? as i32, r.raw.h0),
        Channel::Sbu1 => (r.sbu1_mv? as i32, r.raw.sbu1),
        Channel::Sbu2 => (r.sbu2_mv? as i32, r.raw.sbu2),
        Channel::VbusPlug => (r.vbus_plug_mv as i32, r.raw.vbus_plug),
    })
}

/// Makes the pin of `ch` analog, or says which function has it. SBU needs VIO, the supply of the LSF0102 between the
/// plug and the pins, and the LSF0102 open.
fn sense(ch: Channel) -> Result<(), CommonError<'static, Cause>> {
    if matches!(ch, Channel::Sbu1 | Channel::Sbu2) {
        crate::vio::check_on().inspect_err(|_| {
            cnt::cnt!(adc_sbu_no_vio: u32);
        })?;
    }
    let sensed = match ch {
        Channel::H0 => crate::pins::sense_h0(),
        Channel::Sbu1 | Channel::Sbu2 => crate::pins::sense_sbu(),
        _ => Ok(()),
    };
    sensed.map_err(|by: Holder| {
        cnt::cnt!(adc_pin_in_use: u32);
        super::debug::common_error(Denied::InUse(by))
    })?;
    if matches!(ch, Channel::Sbu1 | Channel::Sbu2) {
        crate::expander::sense_sbu(true);
    }
    Ok(())
}

/// Whether `r` has `ch`. SBU counts once the whole average is from after the LSF0102 opened.
fn has(ch: Channel, r: &Readings) -> bool {
    let connected = !matches!(ch, Channel::Sbu1 | Channel::Sbu2)
        || crate::expander::sbu_open_ms()
            .is_some_and(|open| r.t_ms.wrapping_sub(open) as i32 >= READING_MS as i32);
    connected && value_of(ch, r).is_some()
}

/// Waits until the ADC task samples `ch`; `None` after [`SWITCH_WAIT`].
async fn sampled(ch: Channel) -> Option<Readings> {
    adc::set_channels(set_of(ch));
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
        let Some(&ch) = CHANNELS.get(channel.get() as usize) else {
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
    ) -> RpcResult<Encoded<AdcCapabilities<'static>>> {
        Ready(if adc::calibration().is_some() {
            portwright_answers::ADC_CALIBRATED
        } else {
            portwright_answers::ADC
        })
    }
}
