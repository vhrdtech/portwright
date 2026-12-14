//! `adc`: the named analog channels (API-12) as values with a unit and the raw code, for `pw adc read` and the GUI.
//!
//! The firmware answers calibrated integers in the channel's prefix (mV, mA, mK); this module turns them into the
//! unit itself and names the channel. The die temperature is shown in °C: the wire carries kelvins.

use crate::nets::Revision;
use crate::{Dongle, Result};
use ww_si::AnyQuantityOwned;

/// One channel of the dongle's `adc`, from its capabilities.
#[derive(Debug, Clone, PartialEq)]
pub struct Channel {
    /// The index `adc.read` takes.
    pub index: u8,
    /// Name for the user: `vbus_in`, `current`, `h0`, ...
    pub name: String,
    /// Symbol of the unit a [Sample] of this channel is in: `V`, `A`, `°C`.
    pub unit: String,
    /// Converter resolution in bits.
    pub bits: u8,
    /// Calibrated per device, or nominal only.
    pub calibrated: bool,
    /// Prefix of the value the firmware answers.
    prefix: ww_si::Prefix,
}

/// One reading of a [Channel].
#[derive(Debug, Clone, PartialEq)]
pub struct Sample {
    pub channel: Channel,
    /// In the channel's unit itself (volts, amperes, °C), not in milli units.
    pub value: f64,
    /// The converter's raw code.
    pub raw: u32,
    /// When the firmware took the sample, milliseconds since its boot.
    pub t_ms: i64,
}

impl Sample {
    /// `3.300 V`: the value with its unit, to three decimals (one for °C).
    pub fn text(&self) -> String {
        let decimals = if self.channel.unit == "°C" { 1 } else { 3 };
        format!("{:.decimals$} {}", self.value, self.channel.unit)
    }
}

/// The unit symbol of a quantity of `unit`, shown by `ww_si`.
fn unit_symbol(info: &ww_adc::ChannelInfoOwned) -> String {
    let zero = AnyQuantityOwned {
        prefix: info.prefix,
        value: ww_adc::NumericValue::I32(0),
        unit: info.unit.clone(),
    };
    let text = format!("{zero:#}");
    match text.split_once(' ') {
        Some((_, "K")) => "°C".to_owned(),
        Some((_, unit)) => unit.to_owned(),
        None => String::new(),
    }
}

/// Every channel the dongle's `adc` has, in index order.
pub async fn channels(dongle: &Dongle) -> Result<Vec<Channel>> {
    let caps = dongle.adc().capabilities().await?;
    Ok(caps
        .channels
        .iter()
        .enumerate()
        .map(|(i, info)| Channel {
            index: i as u8,
            name: info.name.to_string(),
            unit: unit_symbol(info),
            bits: info.bits.value,
            calibrated: info.calibrated,
            prefix: info.prefix,
        })
        .collect())
}

/// Why the dongle has no channel `name` although this host knows it: rev A does not sense the plug's VBUS. `None` for
/// a name no board has, or one this board should have.
pub async fn not_on_board(dongle: &Dongle, name: &str) -> Result<Option<&'static str>> {
    if !name.eq_ignore_ascii_case("vbus_plug") {
        return Ok(None);
    }
    Ok(match dongle.device().revision().await? {
        Revision::A => Some(
            "this board (B153 rev A) does not measure the plug's VBUS: `vbus_plug` needs rev B; `vbus_in` is the \
             computer's VBUS, which the plug gets while its switch is on",
        ),
        Revision::B => None,
    })
}

/// One reading of `channel`.
pub async fn read(dongle: &Dongle, channel: &Channel) -> Result<Sample> {
    let reading = dongle.adc().read(channel.index).await?;
    let mut value = channel.prefix.scale_f64(reading.value.to_f64());
    if channel.unit == "°C" {
        value -= 273.15;
    }
    Ok(Sample {
        channel: channel.clone(),
        value,
        raw: reading.raw,
        t_ms: (reading.t.to_f64() * 1e3).round() as i64,
    })
}
