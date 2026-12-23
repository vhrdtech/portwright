//! What a charger on the plug offers (`plug.pd.caps`, API-24): the answer of the dongle with its Power Data Objects
//! decoded.

use portwright_api::{PdCapsEnd, PdCapsOwned, RpCurrent};
use serde::{Serialize, Serializer};

use super::Side;
use super::bits::{Milli, Notes};
use super::power::PowerObject;
use crate::names;

/// One supply a charger offers.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChargerOffer {
    /// Its number in the charger's list, from 1, as a request names it.
    pub position: usize,
    /// The supply.
    #[serde(flatten)]
    pub object: PowerObject,
    /// The most power it gives, mW: voltage times current at the best point. `None` for a supply that is not known.
    pub max_power_mw: Option<u32>,
}

/// A charger, as [`crate::levels::Plug::pd_caps`] found it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Charger {
    /// The current its Rp announces, for a device without PD.
    #[serde(serialize_with = "rp_name")]
    pub rp: RpCurrent,
    /// The same, mA: 500 for the default of USB. `None` without an Rp.
    pub rp_current_ma: Option<u32>,
    /// The highest plug VBUS while it was connected, V.
    pub vbus_v: f64,
    /// The major revision of USB PD it speaks. `None` without PD.
    pub revision: Option<u8>,
    /// It has offers above 20 V too, in Extended Power Range (EPR) mode. They are not in `offers`.
    pub epr_capable: bool,
    /// How the exchange ended.
    #[serde(serialize_with = "end_name")]
    pub end: PdCapsEnd,
    /// What it offers. Empty without PD.
    pub offers: Vec<ChargerOffer>,
}

fn rp_name<S: Serializer>(rp: &RpCurrent, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(names::rp_current(*rp))
}

fn end_name<S: Serializer>(end: &PdCapsEnd, s: S) -> Result<S::Ok, S::Error> {
    s.serialize_str(names::pd_caps_end(end))
}

impl From<PdCapsOwned> for Charger {
    fn from(caps: PdCapsOwned) -> Self {
        let offers: Vec<ChargerOffer> = caps
            .objects
            .iter()
            .enumerate()
            .map(|(index, raw)| {
                let position = index + 1;
                // the notes on reserved bits are for the log of messages
                let object =
                    PowerObject::decode(*raw, Side::Source, position, &mut Notes::default());
                ChargerOffer {
                    position,
                    object,
                    max_power_mw: object.max_power_mw(),
                }
            })
            .collect();
        Charger {
            rp: caps.rp,
            rp_current_ma: match caps.rp {
                RpCurrent::DefaultUsb => Some(500),
                RpCurrent::A1_5 => Some(1_500),
                RpCurrent::A3_0 => Some(3_000),
                _ => None,
            },
            vbus_v: caps.vbus.to_f64(),
            revision: caps.revision,
            epr_capable: offers.iter().any(|offer| {
                matches!(
                    offer.object,
                    PowerObject::FixedSource {
                        epr_capable: true,
                        ..
                    }
                )
            }),
            end: caps.end,
            offers,
        }
    }
}

impl PowerObject {
    /// The word for its kind of supply.
    pub fn kind(&self) -> &'static str {
        match self {
            PowerObject::FixedSource { .. } | PowerObject::FixedSink { .. } => "fixed",
            PowerObject::Variable { .. } => "variable",
            PowerObject::Battery { .. } => "battery",
            PowerObject::SprPps { .. } => "PPS",
            PowerObject::SprAvs { .. } => "AVS",
            PowerObject::EprAvs { .. } => "EPR AVS",
            PowerObject::Unused => "unused",
            PowerObject::Reserved { .. } => "unknown",
        }
    }

    /// The lowest and the highest voltage, mV; twice the same for a fixed one.
    pub fn voltage_range_mv(&self) -> Option<(u32, u32)> {
        match *self {
            PowerObject::FixedSource { voltage_mv, .. }
            | PowerObject::FixedSink { voltage_mv, .. } => Some((voltage_mv, voltage_mv)),
            PowerObject::Variable {
                min_voltage_mv,
                max_voltage_mv,
                ..
            }
            | PowerObject::Battery {
                min_voltage_mv,
                max_voltage_mv,
                ..
            }
            | PowerObject::SprPps {
                min_voltage_mv,
                max_voltage_mv,
                ..
            }
            | PowerObject::EprAvs {
                min_voltage_mv,
                max_voltage_mv,
                ..
            } => Some((min_voltage_mv, max_voltage_mv)),
            PowerObject::SprAvs {
                max_current_20v_ma, ..
            } => Some((
                AVS_MIN_MV,
                if max_current_20v_ma == 0 {
                    AVS_LOW_MAX_MV
                } else {
                    AVS_MAX_MV
                },
            )),
            PowerObject::Unused | PowerObject::Reserved { .. } => None,
        }
    }

    /// The most current it gives, mA. A battery and an EPR AVS are limited by their power instead.
    pub fn max_current_ma(&self) -> Option<u32> {
        match *self {
            PowerObject::FixedSource { max_current_ma, .. }
            | PowerObject::SprPps { max_current_ma, .. } => Some(max_current_ma),
            PowerObject::FixedSink {
                operational_current_ma,
                ..
            } => Some(operational_current_ma),
            PowerObject::Variable { current_ma, .. } => Some(current_ma),
            PowerObject::SprAvs {
                max_current_15v_ma,
                max_current_20v_ma,
                ..
            } => Some(max_current_15v_ma.max(max_current_20v_ma)),
            _ => None,
        }
    }

    /// The most power it gives, mW.
    pub fn max_power_mw(&self) -> Option<u32> {
        // the fields of an object are at most 51.1 V and 10.23 A
        let mw = |mv: u32, ma: u32| mv * ma / 1_000;
        match *self {
            PowerObject::Battery { power_mw, .. } => Some(power_mw),
            PowerObject::EprAvs { pdp_w, .. } => Some(u32::from(pdp_w) * 1_000),
            PowerObject::SprAvs {
                max_current_15v_ma,
                max_current_20v_ma,
                ..
            } => {
                Some(mw(AVS_LOW_MAX_MV, max_current_15v_ma).max(mw(AVS_MAX_MV, max_current_20v_ma)))
            }
            _ => {
                let (_, max_mv) = self.voltage_range_mv()?;
                Some(mw(max_mv, self.max_current_ma()?))
            }
        }
    }
}

impl ChargerOffer {
    /// Its voltage, or the range of it, as text: `5 V`, `3.3 to 21 V`.
    pub fn voltage_text(&self) -> String {
        match self.object.voltage_range_mv() {
            None => "-".to_owned(),
            Some((min, max)) if min == max => Milli(min, "V").to_string(),
            Some((min, max)) => {
                let min = Milli(min, "V").to_string();
                format!("{} to {}", min.trim_end_matches(" V"), Milli(max, "V"))
            }
        }
    }

    /// The most current it gives, as text; an AVS has one for each half of its range.
    pub fn current_text(&self) -> String {
        match self.object {
            PowerObject::SprAvs {
                max_current_15v_ma,
                max_current_20v_ma,
                ..
            } if max_current_20v_ma != 0 && max_current_20v_ma != max_current_15v_ma => format!(
                "{} to 15 V, {} to 20 V",
                Milli(max_current_15v_ma, "A"),
                Milli(max_current_20v_ma, "A")
            ),
            object => object
                .max_current_ma()
                .map_or_else(|| "-".to_owned(), |ma| Milli(ma, "A").to_string()),
        }
    }

    /// The most power it gives, as text.
    pub fn power_text(&self) -> String {
        self.max_power_mw
            .map_or_else(|| "-".to_owned(), |mw| Milli(mw, "W").to_string())
    }
}

/// An AVS of the Standard Power Range starts at 9 V, and ends at 15 V or 20 V (Table 6.14).
const AVS_MIN_MV: u32 = 9_000;
const AVS_LOW_MAX_MV: u32 = 15_000;
const AVS_MAX_MV: u32 = 20_000;

#[cfg(test)]
mod tests {
    use super::*;
    use wire_weaver::shrink_wrap::MaxLen;
    use ww_si::Volt;

    fn charger(objects: &[u32]) -> Charger {
        PdCapsOwned {
            rp: RpCurrent::A3_0,
            vbus: Volt::new(ww_si::Prefix::Milli, 5_120i32),
            revision: Some(3),
            objects: MaxLen::new(objects.to_vec()).expect("at most 7 objects"),
            end: PdCapsEnd::Contract,
        }
        .into()
    }

    #[test]
    fn every_kind_of_offer_has_its_power() {
        let charger = charger(&[
            (100 << 10) | 300,                               // fixed 5 V 3 A
            (0b01 << 30) | (420 << 20) | (100 << 10) | 80,   // battery 5 to 21 V 20 W
            (0b10 << 30) | (400 << 20) | (180 << 10) | 200,  // variable 9 to 20 V 2 A
            (0b1100 << 28) | (110 << 17) | (33 << 8) | 60,   // PPS 3.3 to 11 V 3 A
            (0b1110 << 28) | (300 << 10) | 225,              // AVS 3 A to 15 V, 2.25 A to 20 V
            (0b1101 << 28) | (280 << 17) | (150 << 8) | 140, // EPR AVS 15 to 28 V 140 W
            0b1111 << 28,                                    // reserved
        ]);
        let got: Vec<_> = charger
            .offers
            .iter()
            .map(|o| (o.position, o.object.kind(), o.max_power_mw))
            .collect();
        assert_eq!(
            got,
            [
                (1, "fixed", Some(15_000)),
                (2, "battery", Some(20_000)),
                (3, "variable", Some(40_000)),
                (4, "PPS", Some(33_000)),
                (5, "AVS", Some(45_000)),
                (6, "EPR AVS", Some(140_000)),
                (7, "unknown", None),
            ]
        );
        assert_eq!(
            charger.offers[4].object.voltage_range_mv(),
            Some((9_000, 20_000))
        );
        assert!(!charger.epr_capable);
        let pps = &charger.offers[3];
        assert_eq!(
            (pps.voltage_text(), pps.current_text(), pps.power_text()),
            ("3.3 to 11 V".into(), "3 A".into(), "33 W".into())
        );
        let avs = &charger.offers[4];
        assert_eq!(avs.current_text(), "3 A to 15 V, 2.25 A to 20 V");
        let unknown = &charger.offers[6];
        assert_eq!(
            (unknown.voltage_text(), unknown.power_text()),
            ("-".into(), "-".into())
        );
    }

    /// A charger is untrusted: no object makes the arithmetic overflow.
    #[test]
    fn the_largest_fields_are_taken() {
        for kind in 0..16u32 {
            let charger = charger(&[(kind << 28) | 0x0FFF_FFFF]);
            assert_eq!(charger.offers.len(), 1, "{kind:#x}");
        }
    }

    #[test]
    fn json_has_names_and_units() {
        let json = serde_json::to_value(charger(&[(1 << 23) | (100 << 10) | 300])).unwrap();
        assert_eq!(json["rp"], "3A");
        assert_eq!(json["rp_current_ma"], 3_000);
        assert_eq!(json["end"], "contract");
        assert_eq!(json["epr_capable"], true);
        assert_eq!(json["offers"][0]["kind"], "fixed_source");
        assert_eq!(json["offers"][0]["position"], 1);
        assert_eq!(json["offers"][0]["max_power_mw"], 15_000);
    }
}
