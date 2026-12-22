//! Power Data Objects and Request Data Objects (USB PD R3.2 V1.1 Tables 6.7 to 6.26).

use std::fmt;

use serde::Serialize;

use super::Undecoded;
use super::bits::{Bits, Milli, Notes, Parts, RawObject, coded};

coded! {
    /// How far a source may be overloaded for a short time (Tables 6.10 and 6.16). The levels name the overload the
    /// source stands for 1 ms, 2 ms and 10 ms.
    PeakCurrent {
        None = 0, "none", "no overload";
        Overload150 = 1, "overload_150_125_110", "overload 150/125/110 %";
        Overload200 = 2, "overload_200_150_125", "overload 200/150/125 %";
        Overload200High = 3, "overload_200_175_150", "overload 200/175/150 %";
    }
}

coded! {
    /// The current a sink needs right after a Fast Role Swap (Table 6.17).
    FastRoleSwap {
        NotSupported = 0, "not_supported", "no Fast Role Swap";
        DefaultUsb = 1, "default_usb", "Fast Role Swap at default USB power";
        A1_5 = 2, "1.5_a", "Fast Role Swap at 1.5 A";
        A3 = 3, "3_a", "Fast Role Swap at 3 A";
    }
}

/// Whose capabilities a list of Power Data Objects is: some bits mean something else in each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Side {
    Source,
    Sink,
}

/// What a port says about itself in its 5 V object, the first of a list. Later fixed objects have these bits at 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PortFlags {
    /// It can be source and sink.
    pub dual_role_power: bool,
    /// It has an external supply that covers all it needs.
    pub unconstrained_power: bool,
    /// It has USB data.
    pub usb_communications: bool,
    /// It can be USB host and device.
    pub dual_role_data: bool,
}

impl PortFlags {
    fn decode(b: Bits) -> Self {
        PortFlags {
            dual_role_power: b.flag(29),
            unconstrained_power: b.flag(27),
            usb_communications: b.flag(26),
            dual_role_data: b.flag(25),
        }
    }

    fn describe(self, parts: &mut Parts) {
        parts.flag(self.dual_role_power, "dual-role power");
        parts.flag(self.unconstrained_power, "unconstrained power");
        parts.flag(self.usb_communications, "USB data");
        parts.flag(self.dual_role_data, "dual-role data");
    }
}

/// A Power Data Object (Table 6.7): one supply a source offers, or a sink needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PowerObject {
    /// A fixed voltage of a source (Table 6.9).
    FixedSource {
        /// Voltage, mV.
        voltage_mv: u32,
        /// The most it gives, mA.
        max_current_ma: u32,
        /// Overload.
        peak_current: PeakCurrent,
        /// What the port says about itself.
        #[serde(flatten)]
        port: PortFlags,
        /// The sink has to follow the rules of USB suspend.
        usb_suspend: bool,
        /// It takes extended messages of over 26 bytes in one piece.
        unchunked_extended: bool,
        /// It can enter EPR mode.
        epr_capable: bool,
    },
    /// A fixed voltage a sink works from (Table 6.17).
    FixedSink {
        /// Voltage, mV.
        voltage_mv: u32,
        /// The current it needs, mA.
        operational_current_ma: u32,
        /// What the port says about itself.
        #[serde(flatten)]
        port: PortFlags,
        /// It needs more than 5 V for all it does.
        higher_capability: bool,
        /// What it needs after a Fast Role Swap.
        fast_role_swap: FastRoleSwap,
    },
    /// A supply that is not regulated (Tables 6.11 and 6.18).
    Variable {
        /// The lowest voltage, mV.
        min_voltage_mv: u32,
        /// The highest voltage, mV.
        max_voltage_mv: u32,
        /// The most a source gives, or what a sink needs, mA.
        current_ma: u32,
    },
    /// A battery straight on VBUS (Tables 6.12 and 6.19).
    Battery {
        /// The lowest voltage, mV.
        min_voltage_mv: u32,
        /// The highest voltage, mV.
        max_voltage_mv: u32,
        /// The most a source gives, or what a sink needs, mW.
        power_mw: u32,
    },
    /// A Programmable Power Supply (Tables 6.13 and 6.20).
    SprPps {
        /// The lowest voltage, mV.
        min_voltage_mv: u32,
        /// The highest voltage, mV.
        max_voltage_mv: u32,
        /// The most it gives or takes, mA.
        max_current_ma: u32,
        /// Above its rated power the source needn't give all of `max_current_ma`.
        power_limited: bool,
    },
    /// An Adjustable Voltage Supply up to 20 V (Tables 6.14 and 6.21).
    SprAvs {
        /// The most from 9 V to 15 V, mA.
        max_current_15v_ma: u32,
        /// The most above 15 V to 20 V, mA; 0 when it ends at 15 V.
        max_current_20v_ma: u32,
        /// Overload, of a source.
        #[serde(skip_serializing_if = "Option::is_none")]
        peak_current: Option<PeakCurrent>,
    },
    /// An Adjustable Voltage Supply of EPR mode (Tables 6.15 and 6.22).
    EprAvs {
        /// The lowest voltage, mV.
        min_voltage_mv: u32,
        /// The highest voltage, mV.
        max_voltage_mv: u32,
        /// Rated power, W.
        pdp_w: u8,
        /// Overload, of a source.
        #[serde(skip_serializing_if = "Option::is_none")]
        peak_current: Option<PeakCurrent>,
    },
    /// A position with nothing in it: EPR capabilities fill positions up to 7 with zeros (6.5.15.1).
    Unused,
    /// The augmented supply type 3, which the specification reserves.
    Reserved {
        /// The object as sent.
        raw: RawObject,
    },
}

impl PowerObject {
    /// The object `raw` at `position` (from 1) of the capabilities of `side`.
    pub(super) fn decode(raw: u32, side: Side, position: usize, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        let mut reserved = |mask| notes.reserved(format_args!("object {position}"), raw, mask);
        let peak_current =
            (side == Side::Source).then(|| PeakCurrent::from_code(b.small(27, 26)));
        // on a sink the peak current bits are reserved
        let peak_mask = if side == Side::Sink { 0b11 << 26 } else { 0 };
        match (b.field(31, 30), b.field(29, 28)) {
            (0b00, _) if side == Side::Source => {
                reserved(1 << 22);
                PowerObject::FixedSource {
                    voltage_mv: b.field(19, 10) * 50,
                    max_current_ma: b.field(9, 0) * 10,
                    peak_current: PeakCurrent::from_code(b.small(21, 20)),
                    port: PortFlags::decode(b),
                    usb_suspend: b.flag(28),
                    unchunked_extended: b.flag(24),
                    epr_capable: b.flag(23),
                }
            }
            (0b00, _) => {
                reserved(0b111 << 20);
                PowerObject::FixedSink {
                    voltage_mv: b.field(19, 10) * 50,
                    operational_current_ma: b.field(9, 0) * 10,
                    port: PortFlags::decode(b),
                    higher_capability: b.flag(28),
                    fast_role_swap: FastRoleSwap::from_code(b.small(24, 23)),
                }
            }
            (0b01, _) => PowerObject::Battery {
                max_voltage_mv: b.field(29, 20) * 50,
                min_voltage_mv: b.field(19, 10) * 50,
                power_mw: b.field(9, 0) * 250,
            },
            (0b10, _) => PowerObject::Variable {
                max_voltage_mv: b.field(29, 20) * 50,
                min_voltage_mv: b.field(19, 10) * 50,
                current_ma: b.field(9, 0) * 10,
            },
            (_, 0b00) => {
                let sink_mask = if side == Side::Sink { 1 << 27 } else { 0 };
                reserved((0b11 << 25) | (1 << 16) | (1 << 7) | sink_mask);
                PowerObject::SprPps {
                    max_voltage_mv: b.field(24, 17) * 100,
                    min_voltage_mv: b.field(15, 8) * 100,
                    max_current_ma: b.field(6, 0) * 50,
                    power_limited: side == Side::Source && b.flag(27),
                }
            }
            (_, 0b01) => {
                reserved((1 << 16) | peak_mask);
                PowerObject::EprAvs {
                    max_voltage_mv: b.field(25, 17) * 100,
                    min_voltage_mv: b.field(15, 8) * 100,
                    pdp_w: b.small(7, 0),
                    peak_current,
                }
            }
            (_, 0b10) => {
                reserved((0x3F << 20) | peak_mask);
                PowerObject::SprAvs {
                    max_current_15v_ma: b.field(19, 10) * 10,
                    max_current_20v_ma: b.field(9, 0) * 10,
                    peak_current,
                }
            }
            _ => PowerObject::Reserved {
                raw: RawObject(raw),
            },
        }
    }
}

impl fmt::Display for PowerObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        let range = |min, max| format!("{} to {}", Milli(min, "V"), Milli(max, "V"));
        let overload = |parts: &mut Parts, peak: &Option<PeakCurrent>| {
            if let Some(peak) = peak
                && *peak != PeakCurrent::None
            {
                parts.add(peak.to_string());
            }
        };
        match self {
            PowerObject::FixedSource {
                voltage_mv,
                max_current_ma,
                peak_current,
                port,
                usb_suspend,
                unchunked_extended,
                epr_capable,
            } => {
                parts.add(format!("fixed {}", Milli(*voltage_mv, "V")));
                parts.add(format!("max {}", Milli(*max_current_ma, "A")));
                overload(&mut parts, &Some(*peak_current));
                port.describe(&mut parts);
                parts.flag(*usb_suspend, "USB suspend");
                parts.flag(*unchunked_extended, "unchunked extended messages");
                parts.flag(*epr_capable, "EPR capable");
            }
            PowerObject::FixedSink {
                voltage_mv,
                operational_current_ma,
                port,
                higher_capability,
                fast_role_swap,
            } => {
                parts.add(format!("fixed {}", Milli(*voltage_mv, "V")));
                parts.add(Milli(*operational_current_ma, "A").to_string());
                port.describe(&mut parts);
                parts.flag(*higher_capability, "needs more than 5 V");
                if *fast_role_swap != FastRoleSwap::NotSupported {
                    parts.add(fast_role_swap.to_string());
                }
            }
            PowerObject::Variable {
                min_voltage_mv,
                max_voltage_mv,
                current_ma,
            } => {
                parts.add(format!(
                    "variable {}",
                    range(*min_voltage_mv, *max_voltage_mv),
                ));
                parts.add(Milli(*current_ma, "A").to_string());
            }
            PowerObject::Battery {
                min_voltage_mv,
                max_voltage_mv,
                power_mw,
            } => {
                parts.add(format!(
                    "battery {}",
                    range(*min_voltage_mv, *max_voltage_mv),
                ));
                parts.add(Milli(*power_mw, "W").to_string());
            }
            PowerObject::SprPps {
                min_voltage_mv,
                max_voltage_mv,
                max_current_ma,
                power_limited,
            } => {
                parts.add(format!("PPS {}", range(*min_voltage_mv, *max_voltage_mv)));
                parts.add(format!("max {}", Milli(*max_current_ma, "A")));
                parts.flag(*power_limited, "power limited");
            }
            PowerObject::SprAvs {
                max_current_15v_ma,
                max_current_20v_ma,
                peak_current,
            } => {
                parts.add(format!(
                    "SPR AVS max {} up to 15 V",
                    Milli(*max_current_15v_ma, "A"),
                ));
                if *max_current_20v_ma != 0 {
                    parts.add(format!(
                        "max {} up to 20 V",
                        Milli(*max_current_20v_ma, "A"),
                    ));
                }
                overload(&mut parts, peak_current);
            }
            PowerObject::EprAvs {
                min_voltage_mv,
                max_voltage_mv,
                pdp_w,
                peak_current,
            } => {
                parts.add(format!(
                    "EPR AVS {}",
                    range(*min_voltage_mv, *max_voltage_mv),
                ));
                parts.add(format!("{pdp_w} W"));
                overload(&mut parts, peak_current);
            }
            PowerObject::Unused => parts.add("unused"),
            PowerObject::Reserved { raw } => parts.add(format!("reserved supply type, {raw}")),
        }
        write!(f, "{parts}")
    }
}

/// What a sink asks of the supply, in the terms of the object it asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Demand {
    /// Of a fixed or variable supply (Table 6.23).
    Current {
        /// The current it needs, mA.
        operating_current_ma: u32,
        /// The most it may take, mA; with GiveBack, the least it can go down to.
        max_current_ma: u32,
        /// The sink gives power back on GotoMin (deprecated).
        give_back: bool,
    },
    /// Of a battery (Table 6.24).
    Power {
        /// The power it needs, mW.
        operating_power_mw: u32,
        /// The most it may take, mW; with GiveBack, the least it can go down to.
        max_power_mw: u32,
        /// The sink gives power back on GotoMin (deprecated).
        give_back: bool,
    },
    /// Of a programmable or adjustable supply (Tables 6.25 and 6.26).
    Voltage {
        /// The voltage it wants, mV.
        voltage_mv: u32,
        /// The current it needs, mA.
        operating_current_ma: u32,
    },
}

/// A Request Data Object with the supply it asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PowerRequest {
    /// Position of the supply in the source's capabilities, from 1.
    pub object_position: u8,
    /// The supply at that position.
    pub supply: PowerObject,
    /// What it asks of it.
    pub demand: Demand,
    /// The source offers less than the sink needs.
    pub capability_mismatch: bool,
    /// The sink has USB data.
    pub usb_communications: bool,
    /// The sink asks to go on drawing power in USB suspend.
    pub no_usb_suspend: bool,
    /// It takes extended messages of over 26 bytes in one piece.
    pub unchunked_extended: bool,
    /// It can enter EPR mode.
    pub epr_capable: bool,
}

/// The position a request names, before its supply is known.
pub(super) fn requested_position(raw: u32) -> u8 {
    Bits(raw).small(31, 28)
}

impl PowerRequest {
    /// The request `raw` for `supply`, whose kind says how to read it.
    pub(super) fn decode(
        raw: u32,
        supply: PowerObject,
        notes: &mut Notes,
    ) -> Result<Self, Undecoded> {
        let b = Bits(raw);
        let object_position = requested_position(raw);
        let demand = match supply {
            PowerObject::FixedSource { .. } | PowerObject::Variable { .. } => {
                notes.reserved("request", raw, 0b11 << 20);
                Demand::Current {
                    operating_current_ma: b.field(19, 10) * 10,
                    max_current_ma: b.field(9, 0) * 10,
                    give_back: b.flag(27),
                }
            }
            PowerObject::Battery { .. } => {
                notes.reserved("request", raw, 0b11 << 20);
                Demand::Power {
                    operating_power_mw: b.field(19, 10) * 250,
                    max_power_mw: b.field(9, 0) * 250,
                    give_back: b.flag(27),
                }
            }
            PowerObject::SprPps { .. } => {
                notes.reserved("request", raw, (1 << 27) | (1 << 21) | (0b11 << 7));
                Demand::Voltage {
                    voltage_mv: b.field(20, 9) * 20,
                    operating_current_ma: b.field(6, 0) * 50,
                }
            }
            PowerObject::SprAvs { .. } | PowerObject::EprAvs { .. } => {
                notes.reserved("request", raw, (1 << 27) | (1 << 21) | (0b11 << 7));
                Demand::Voltage {
                    voltage_mv: b.field(20, 9) * 25,
                    operating_current_ma: b.field(6, 0) * 50,
                }
            }
            // a request is for a source's supply: the sink's kind of a fixed one never gets here
            PowerObject::FixedSink { .. } | PowerObject::Unused | PowerObject::Reserved { .. } => {
                return Err(Undecoded::NoSuchSupply {
                    position: object_position,
                });
            }
        };
        Ok(PowerRequest {
            object_position,
            supply,
            demand,
            capability_mismatch: b.flag(26),
            usb_communications: b.flag(25),
            no_usb_suspend: b.flag(24),
            unchunked_extended: b.flag(23),
            epr_capable: b.flag(22),
        })
    }
}

impl fmt::Display for PowerRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        let limit = |give_back| if give_back { "min" } else { "max" };
        parts.add(match self.demand {
            Demand::Current {
                operating_current_ma,
                max_current_ma,
                give_back,
            } => format!(
                "{}, {} {}",
                Milli(operating_current_ma, "A"),
                limit(give_back),
                Milli(max_current_ma, "A")
            ),
            Demand::Power {
                operating_power_mw,
                max_power_mw,
                give_back,
            } => format!(
                "{}, {} {}",
                Milli(operating_power_mw, "W"),
                limit(give_back),
                Milli(max_power_mw, "W")
            ),
            Demand::Voltage {
                voltage_mv,
                operating_current_ma,
            } => format!(
                "{}, {}",
                Milli(voltage_mv, "V"),
                Milli(operating_current_ma, "A")
            ),
        });
        parts.flag(self.capability_mismatch, "capability mismatch");
        parts.flag(self.usb_communications, "USB data");
        parts.flag(self.no_usb_suspend, "no USB suspend");
        parts.flag(self.unchunked_extended, "unchunked extended messages");
        parts.flag(self.epr_capable, "EPR capable");
        write!(
            f,
            "object {} ({}): {parts}",
            self.object_position, self.supply
        )
    }
}
