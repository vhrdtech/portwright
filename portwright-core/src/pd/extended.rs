//! Data blocks of extended messages (USB PD R3.2 V1.1 Tables 6.54 to 6.67).

use std::fmt;

use serde::Serialize;

use super::Undecoded;
use super::bits::{Bits, HexBytes, Id, Milli, Notes, Parts, RawObject, coded};
use super::data::{Capacity, battery_list, country, known_capacity};

/// The first `N` bytes of a block of a fixed size. A longer block is fine, its rest is noted: the specification says
/// to take the known fields and ignore more (6.2.1.2.4).
pub(super) fn block<const N: usize>(
    data: &[u8],
    notes: &mut Notes,
) -> Result<[u8; N], Undecoded> {
    let Some((block, rest)) = data.split_first_chunk::<N>() else {
        return Err(Undecoded::BlockTooShort {
            have: data.len(),
            need: N,
        });
    };
    if !rest.is_empty() {
        notes.0.push(format!(
            "{} bytes after the {N} known ones: {}",
            rest.len(),
            HexBytes(rest.to_vec())
        ));
    }
    Ok(*block)
}

/// Vendor and product of a block's first eight bytes, with its XID, and the two version bytes after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Identity {
    /// USB vendor id, 0xffff without one.
    pub vendor_id: Id,
    /// USB product id.
    pub product_id: Id,
    /// The id that USB-IF gave the product, 0 without one.
    pub xid: RawObject,
    /// Firmware version, of the vendor.
    pub firmware_version: u8,
    /// Hardware version, of the vendor.
    pub hardware_version: u8,
}

impl Identity {
    fn decode(b: [u8; 10]) -> Self {
        Identity {
            vendor_id: Id(u16::from_le_bytes([b[0], b[1]])),
            product_id: Id(u16::from_le_bytes([b[2], b[3]])),
            xid: RawObject(u32::from_le_bytes([b[4], b[5], b[6], b[7]])),
            firmware_version: b[8],
            hardware_version: b[9],
        }
    }
}

impl fmt::Display for Identity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "vendor {}, product {}, XID {}, firmware {}, hardware {}",
            self.vendor_id,
            self.product_id,
            self.xid,
            self.firmware_version,
            self.hardware_version
        )
    }
}

coded! {
    /// How fast the load may change (Tables 6.54 and 6.65).
    LoadStep {
        Ma150 = 0, "150_ma_per_us", "load step 150 mA/us";
        Ma500 = 1, "500_ma_per_us", "load step 500 mA/us";
    }
}

/// An overload that a source stands or a sink takes (Tables 6.54 and 6.65).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Overload {
    /// Overload, %, at most 250.
    pub overload_percent: u16,
    /// Period, ms.
    pub period_ms: u16,
    /// Duty cycle, %.
    pub duty_percent: u8,
    /// VBUS may droop.
    pub voltage_droop: bool,
}

impl Overload {
    /// `None` when all bits are 0.
    fn decode(low: u8, high: u8) -> Option<Self> {
        let raw = u16::from_le_bytes([low, high]);
        let b = Bits(u32::from(raw));
        (raw != 0).then(|| Overload {
            overload_percent: b.half(4, 0).min(25) * 10,
            period_ms: b.half(10, 5) * 20,
            duty_percent: b.small(14, 11) * 5,
            voltage_droop: b.flag(15),
        })
    }
}

impl fmt::Display for Overload {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "overload {} % for {} ms at {} % duty",
            self.overload_percent, self.period_ms, self.duty_percent
        )?;
        if self.voltage_droop {
            f.write_str(" with VBUS droop")?;
        }
        Ok(())
    }
}

/// Numbers of battery slots in one byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct BatterySlots {
    /// Batteries built in.
    pub fixed: u8,
    /// Slots for hot-swappable batteries.
    pub hot_swappable: u8,
}

impl BatterySlots {
    fn decode(byte: u8) -> Self {
        BatterySlots {
            fixed: byte & 0xF,
            hot_swappable: byte >> 4,
        }
    }
}

impl fmt::Display for BatterySlots {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "batteries: {} fixed, {} hot-swappable slots",
            self.fixed, self.hot_swappable
        )
    }
}

/// Limited power source standards that a port meets or needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PowerClasses {
    /// LPS.
    pub lps: bool,
    /// PS1.
    pub ps1: bool,
    /// PS2.
    pub ps2: bool,
}

impl PowerClasses {
    fn decode(byte: u8) -> Self {
        let b = Bits(u32::from(byte));
        PowerClasses {
            lps: b.flag(0),
            ps1: b.flag(1),
            ps2: b.flag(2),
        }
    }

    fn describe(self, verb: &str, parts: &mut Parts) {
        let names = [(self.lps, "LPS"), (self.ps1, "PS1"), (self.ps2, "PS2")];
        for (set, name) in names {
            if set {
                parts.add(format!("{verb} {name}"));
            }
        }
    }
}

coded! {
    /// Touch temperature standard of a source (Table 6.54).
    SourceTouch {
        Iec60950 = 0, "iec_60950_1", "IEC 60950-1";
        Iec62368Ts1 = 1, "iec_62368_1_ts1", "IEC 62368-1 TS1";
        Iec62368Ts2 = 2, "iec_62368_1_ts2", "IEC 62368-1 TS2";
    }
}

coded! {
    /// Touch temperature standard of a sink (Table 6.65).
    SinkTouch {
        NotApplicable = 0, "not_applicable", "not applicable";
        Iec60950 = 1, "iec_60950_1", "IEC 60950-1";
        Iec62368Ts1 = 2, "iec_62368_1_ts1", "IEC 62368-1 TS1";
        Iec62368Ts2 = 3, "iec_62368_1_ts2", "IEC 62368-1 TS2";
    }
}

/// The Source Capabilities Extended Data Block (Table 6.54).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SourceCapabilitiesExtended {
    /// Whose source it is.
    #[serde(flatten)]
    pub identity: Identity,
    /// How fast the load may change.
    pub load_step: LoadStep,
    /// How far the load may change, % of the contract's current.
    pub load_step_percent: u8,
    /// How long the output stays up without AC, ms; `None` when the source doesn't say.
    pub holdup_ms: Option<u8>,
    /// Standards it meets.
    pub compliance: PowerClasses,
    /// Low touch current.
    pub low_touch_current: bool,
    /// It has a ground pin.
    pub ground_pin: bool,
    /// The ground pin is for protective earth.
    pub protective_earth: bool,
    /// Overloads it stands.
    pub overloads: Vec<Overload>,
    /// Touch temperature standard.
    pub touch_temperature: SourceTouch,
    /// It has an external supply.
    pub external_supply: bool,
    /// The external supply is unconstrained.
    pub external_unconstrained: bool,
    /// It has an internal battery.
    pub internal_battery: bool,
    /// Its batteries.
    pub batteries: BatterySlots,
    /// Rated power in SPR mode, W.
    pub spr_pdp_w: u8,
    /// Rated power in EPR mode, W; 0 without EPR.
    pub epr_pdp_w: u8,
}

impl SourceCapabilitiesExtended {
    pub(super) fn decode(data: &[u8], notes: &mut Notes) -> Result<Self, Undecoded> {
        let [
            i0,
            i1,
            i2,
            i3,
            i4,
            i5,
            i6,
            i7,
            i8,
            i9,
            regulation,
            holdup,
            compliance,
            touch_current,
            peak1_low,
            peak1_high,
            peak2_low,
            peak2_high,
            peak3_low,
            peak3_high,
            touch_temperature,
            inputs,
            batteries,
            spr_pdp,
            epr_pdp_w,
        ] = block::<25>(data, notes)?;
        let input = Bits(u32::from(inputs));
        let touch = Bits(u32::from(touch_current));
        for (what, byte, mask) in [
            ("voltage regulation", regulation, 0xF8),
            ("compliance", compliance, 0xF8),
            ("touch current", touch_current, 0xF8),
            ("source inputs", inputs, 0xF8),
            ("SPR PDP", spr_pdp, 0x80),
        ] {
            notes.reserved(what, u32::from(byte), mask);
        }
        Ok(SourceCapabilitiesExtended {
            identity: Identity::decode([i0, i1, i2, i3, i4, i5, i6, i7, i8, i9]),
            load_step: LoadStep::from_code(regulation & 0b11),
            load_step_percent: if regulation & 0b100 == 0 { 25 } else { 90 },
            holdup_ms: (holdup != 0).then_some(holdup),
            compliance: PowerClasses::decode(compliance),
            low_touch_current: touch.flag(0),
            ground_pin: touch.flag(1),
            protective_earth: touch.flag(2),
            overloads: [
                Overload::decode(peak1_low, peak1_high),
                Overload::decode(peak2_low, peak2_high),
                Overload::decode(peak3_low, peak3_high),
            ]
            .into_iter()
            .flatten()
            .collect(),
            touch_temperature: SourceTouch::from_code(touch_temperature),
            external_supply: input.flag(0),
            external_unconstrained: input.flag(1),
            internal_battery: input.flag(2),
            batteries: BatterySlots::decode(batteries),
            spr_pdp_w: spr_pdp & 0x7F,
            epr_pdp_w,
        })
    }

    pub(super) fn lines(&self) -> Vec<String> {
        let mut power = Parts::default();
        power.add(format!("SPR {} W", self.spr_pdp_w));
        power.flag(self.epr_pdp_w == 0, "no EPR");
        if self.epr_pdp_w != 0 {
            power.add(format!("EPR {} W", self.epr_pdp_w));
        }
        power.add(format!(
            "{} of {} %",
            self.load_step,
            self.load_step_percent,
        ));
        if let Some(ms) = self.holdup_ms {
            power.add(format!("holdup {ms} ms"));
        }
        for overload in &self.overloads {
            power.add(overload.to_string());
        }
        let mut supply = Parts::default();
        supply.flag(self.external_supply, "external supply");
        supply.flag(self.external_unconstrained, "unconstrained");
        supply.flag(self.internal_battery, "internal battery");
        supply.add(self.batteries.to_string());
        let mut safety = Parts::default();
        self.compliance.describe("meets", &mut safety);
        safety.flag(self.low_touch_current, "low touch current");
        safety.flag(self.ground_pin, "ground pin");
        safety.flag(self.protective_earth, "protective earth");
        safety.add(format!("touch temperature {}", self.touch_temperature));
        vec![
            self.identity.to_string(),
            power.to_string(),
            supply.to_string(),
            safety.to_string(),
        ]
    }
}

/// The Sink Capabilities Extended Data Block (Table 6.65), version 1.0.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct SinkCapabilitiesExtended {
    /// Whose sink it is.
    #[serde(flatten)]
    pub identity: Identity,
    /// How fast its load changes.
    pub load_step: LoadStep,
    /// The overload it takes.
    pub load: Option<Overload>,
    /// Standards its source has to meet.
    pub requires: PowerClasses,
    /// Touch temperature standard.
    pub touch_temperature: SinkTouch,
    /// Its batteries.
    pub batteries: BatterySlots,
    /// It charges from PPS.
    pub pps_charging: bool,
    /// It runs from VBUS.
    pub vbus_powered: bool,
    /// It runs from AC.
    pub ac_powered: bool,
    /// It runs from its battery.
    pub battery_powered: bool,
    /// Its battery lasts as good as forever.
    pub battery_unlimited: bool,
    /// It takes AVS.
    pub avs: bool,
    /// The least source power it works from in SPR mode, W.
    pub spr_minimum_pdp_w: u8,
    /// The source power it works normally from in SPR mode, W.
    pub spr_operational_pdp_w: u8,
    /// The most source power it asks for in SPR mode, W.
    pub spr_maximum_pdp_w: u8,
    /// The least source power it works from in EPR mode, W.
    pub epr_minimum_pdp_w: u8,
    /// The source power it works normally from in EPR mode, W.
    pub epr_operational_pdp_w: u8,
    /// The most source power it asks for in EPR mode, W.
    pub epr_maximum_pdp_w: u8,
}

impl SinkCapabilitiesExtended {
    pub(super) fn decode(data: &[u8], notes: &mut Notes) -> Result<Self, Undecoded> {
        let [
            i0,
            i1,
            i2,
            i3,
            i4,
            i5,
            i6,
            i7,
            i8,
            i9,
            version,
            load_step,
            load_low,
            load_high,
            compliance,
            touch_temperature,
            batteries,
            modes,
            spr_minimum,
            spr_operational,
            spr_maximum,
            epr_minimum_pdp_w,
            epr_operational_pdp_w,
            epr_maximum_pdp_w,
        ] = block::<24>(data, notes)?;
        if version != 1 {
            return Err(Undecoded::ReservedValue {
                field: "SKEDB version",
                value: u32::from(version),
            });
        }
        let mode = Bits(u32::from(modes));
        for (what, byte, mask) in [
            ("load step", load_step, 0xFC),
            ("compliance", compliance, 0xF8),
            ("sink modes", modes, 0xC0),
            ("SPR minimum PDP", spr_minimum, 0x80),
            ("SPR operational PDP", spr_operational, 0x80),
            ("SPR maximum PDP", spr_maximum, 0x80),
        ] {
            notes.reserved(what, u32::from(byte), mask);
        }
        Ok(SinkCapabilitiesExtended {
            identity: Identity::decode([i0, i1, i2, i3, i4, i5, i6, i7, i8, i9]),
            load_step: LoadStep::from_code(load_step & 0b11),
            load: Overload::decode(load_low, load_high),
            requires: PowerClasses::decode(compliance),
            touch_temperature: SinkTouch::from_code(touch_temperature),
            batteries: BatterySlots::decode(batteries),
            pps_charging: mode.flag(0),
            vbus_powered: mode.flag(1),
            ac_powered: mode.flag(2),
            battery_powered: mode.flag(3),
            battery_unlimited: mode.flag(4),
            avs: mode.flag(5),
            spr_minimum_pdp_w: spr_minimum & 0x7F,
            spr_operational_pdp_w: spr_operational & 0x7F,
            spr_maximum_pdp_w: spr_maximum & 0x7F,
            epr_minimum_pdp_w,
            epr_operational_pdp_w,
            epr_maximum_pdp_w,
        })
    }

    pub(super) fn lines(&self) -> Vec<String> {
        let mut supply = Parts::default();
        supply.flag(self.vbus_powered, "runs from VBUS");
        supply.flag(self.ac_powered, "runs from AC");
        supply.flag(self.battery_powered, "runs from battery");
        supply.flag(self.battery_unlimited, "battery essentially unlimited");
        supply.flag(self.pps_charging, "PPS charging");
        supply.flag(self.avs, "AVS");
        supply.add(self.batteries.to_string());
        let mut limits = Parts::default();
        limits.add(self.load_step.to_string());
        if let Some(load) = &self.load {
            limits.add(load.to_string());
        }
        self.requires.describe("requires", &mut limits);
        limits.add(format!("touch temperature {}", self.touch_temperature));
        vec![
            self.identity.to_string(),
            format!(
                "SPR min {} W, operational {} W, max {} W",
                self.spr_minimum_pdp_w, self.spr_operational_pdp_w, self.spr_maximum_pdp_w
            ),
            format!(
                "EPR min {} W, operational {} W, max {} W",
                self.epr_minimum_pdp_w, self.epr_operational_pdp_w, self.epr_maximum_pdp_w
            ),
            supply.to_string(),
            limits.to_string(),
        ]
    }
}

/// A temperature byte as text: 0 says that there is none, 1 stands for all below 2 °C.
fn temperature(byte: u8) -> String {
    match byte {
        0 => "temperature not given".into(),
        1 => "under 2 °C".into(),
        c => format!("{c} °C"),
    }
}

coded! {
    /// Temperature against the port's limits (Tables 6.55 and 6.62).
    TemperatureStatus {
        NotSupported = 0, "not_supported", "temperature status not given";
        Normal = 1, "normal", "temperature normal";
        Warning = 2, "warning", "temperature warning";
        Over = 3, "over_temperature", "over-temperature";
    }
}

coded! {
    /// ACPI-like power state of a port (Table 6.55).
    PowerState {
        NotSupported = 0, "not_supported", "power state not given";
        S0 = 1, "s0", "power state S0";
        ModernStandby = 2, "modern_standby", "power state Modern Standby";
        S3 = 3, "s3", "power state S3";
        S4 = 4, "s4", "power state S4";
        S5 = 5, "s5", "power state S5";
        G3 = 6, "g3", "power state G3";
    }
}

coded! {
    /// What a port's light shows of its power state (Table 6.55).
    StateIndicator {
        Off = 0, "off", "LED off";
        On = 1, "on", "LED on";
        Blinking = 2, "blinking", "LED blinking";
        Breathing = 3, "breathing", "LED breathing";
    }
}

/// The Status Data Block of a port (Table 6.55).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct PortStatus {
    /// Internal temperature, °C; 0 when the port doesn't say, 1 for all below 2 °C.
    pub temperature_c: u8,
    /// An external supply powers it.
    pub external_power: bool,
    /// The external supply is AC, not DC.
    pub external_ac: bool,
    /// Its battery powers it.
    pub battery_power: bool,
    /// Another internal supply powers it.
    pub other_internal_power: bool,
    /// Numbers of the batteries that power it: 0 to 3 are fixed ones, 4 to 7 hot-swappable ones.
    pub batteries: Vec<u8>,
    /// Over-current protection.
    pub over_current: bool,
    /// Over-temperature protection.
    pub over_temperature: bool,
    /// Over-voltage protection.
    pub over_voltage: bool,
    /// Current limit, in PPS mode.
    pub current_limit: bool,
    /// Temperature against the limits.
    pub temperature_status: TemperatureStatus,
    /// Its power is limited by the cable's current.
    pub limited_by_cable: bool,
    /// Its power is limited by other ports.
    pub limited_by_other_ports: bool,
    /// Its power is limited by the external supply.
    pub limited_by_external_power: bool,
    /// Its power is limited by one of the events.
    pub limited_by_event: bool,
    /// Its power is limited by temperature.
    pub limited_by_temperature: bool,
    /// The power state it went to.
    pub power_state: PowerState,
    /// What its light shows.
    pub indicator: StateIndicator,
}

impl PortStatus {
    pub(super) fn decode(data: &[u8], notes: &mut Notes) -> Result<Self, Undecoded> {
        let [
            temperature_c,
            input,
            batteries,
            events,
            temperature,
            power,
            state,
        ] = block::<7>(data, notes)?;
        for (what, byte, mask) in [
            ("present input", input, 0xE1),
            ("event flags", events, 0xE1),
            ("temperature status", temperature, 0xF9),
            ("power status", power, 0xC1),
            ("power state change", state, 0xC0),
        ] {
            notes.reserved(what, u32::from(byte), mask);
        }
        let [input, events, temperature, power, state] =
            [input, events, temperature, power, state].map(|byte| Bits(u32::from(byte)));
        Ok(PortStatus {
            temperature_c,
            external_power: input.flag(1),
            external_ac: input.flag(2),
            battery_power: input.flag(3),
            other_internal_power: input.flag(4),
            batteries: (0u8..8)
                .filter(|battery| (batteries >> battery) & 1 == 1)
                .collect(),
            over_current: events.flag(1),
            over_temperature: events.flag(2),
            over_voltage: events.flag(3),
            current_limit: events.flag(4),
            temperature_status: TemperatureStatus::from_code(temperature.small(2, 1)),
            limited_by_cable: power.flag(1),
            limited_by_other_ports: power.flag(2),
            limited_by_external_power: power.flag(3),
            limited_by_event: power.flag(4),
            limited_by_temperature: power.flag(5),
            power_state: PowerState::from_code(state.small(2, 0)),
            indicator: StateIndicator::from_code(state.small(5, 3)),
        })
    }
}

impl fmt::Display for PortStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(temperature(self.temperature_c));
        parts.add(self.temperature_status.to_string());
        if self.external_power {
            parts.add(if self.external_ac {
                "external AC power"
            } else {
                "external DC power"
            });
        }
        parts.flag(self.battery_power, "battery power");
        parts.flag(self.other_internal_power, "other internal power");
        if !self.batteries.is_empty() {
            parts.add(format!("batteries {}", battery_list(&self.batteries)));
        }
        parts.flag(self.over_current, "over-current");
        parts.flag(self.over_temperature, "over-temperature event");
        parts.flag(self.over_voltage, "over-voltage");
        parts.flag(self.current_limit, "current limit");
        for (set, what) in [
            (self.limited_by_cable, "the cable"),
            (self.limited_by_other_ports, "other ports"),
            (self.limited_by_external_power, "the external supply"),
            (self.limited_by_event, "an event"),
            (self.limited_by_temperature, "temperature"),
        ] {
            if set {
                parts.add(format!("power limited by {what}"));
            }
        }
        parts.add(self.power_state.to_string());
        parts.add(self.indicator.to_string());
        write!(f, "{parts}")
    }
}

/// The Status Data Block of a cable plug (Table 6.56).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CableStatus {
    /// Internal temperature, °C; 0 when the plug doesn't say, 1 for all below 2 °C.
    pub temperature_c: u8,
    /// The plug shut down because of its temperature.
    pub thermal_shutdown: bool,
}

impl CableStatus {
    pub(super) fn decode(data: &[u8], notes: &mut Notes) -> Result<Self, Undecoded> {
        let [temperature_c, flags] = block::<2>(data, notes)?;
        notes.reserved("cable flags", u32::from(flags), 0xFE);
        Ok(CableStatus {
            temperature_c,
            thermal_shutdown: flags & 1 == 1,
        })
    }
}

impl fmt::Display for CableStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&temperature(self.temperature_c))?;
        if self.thermal_shutdown {
            f.write_str(", thermal shutdown")?;
        }
        Ok(())
    }
}

/// The Battery Capability Data Block (Table 6.59).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct BatteryCapabilities {
    /// USB vendor id, 0xffff without one.
    pub vendor_id: Id,
    /// USB product id.
    pub product_id: Id,
    /// Capacity by design, in 0.1 Wh; 0 when the battery isn't there, `None` when unknown.
    pub design_capacity_dwh: Option<u16>,
    /// Capacity at the last full charge, in 0.1 Wh; 0 when the battery isn't there, `None` when unknown.
    pub last_full_capacity_dwh: Option<u16>,
    /// The request named a battery that isn't one of the port's.
    pub invalid_reference: bool,
}

impl BatteryCapabilities {
    pub(super) fn decode(data: &[u8], notes: &mut Notes) -> Result<Self, Undecoded> {
        let [v0, v1, p0, p1, d0, d1, l0, l1, kind] = block::<9>(data, notes)?;
        notes.reserved("battery type", u32::from(kind), 0xFE);
        Ok(BatteryCapabilities {
            vendor_id: Id(u16::from_le_bytes([v0, v1])),
            product_id: Id(u16::from_le_bytes([p0, p1])),
            design_capacity_dwh: known_capacity(u16::from_le_bytes([d0, d1])),
            last_full_capacity_dwh: known_capacity(u16::from_le_bytes([l0, l1])),
            invalid_reference: kind & 1 == 1,
        })
    }
}

impl fmt::Display for BatteryCapabilities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let capacity = |capacity: Option<u16>| match capacity {
            Some(0) => "battery not present".to_string(),
            Some(c) => Capacity(c).to_string(),
            None => "unknown".to_string(),
        };
        let mut parts = Parts::default();
        parts.flag(self.invalid_reference, "no such battery");
        parts.add(format!("vendor {}", self.vendor_id));
        parts.add(format!("product {}", self.product_id));
        parts.add(format!("design {}", capacity(self.design_capacity_dwh)));
        parts.add(format!(
            "last full charge {}",
            capacity(self.last_full_capacity_dwh)
        ));
        write!(f, "{parts}")
    }
}

coded! {
    /// Whose manufacturer a request is about (Table 6.60).
    ManufacturerTarget {
        Port = 0, "port_or_cable_plug", "port or cable plug";
        Battery = 1, "battery", "battery";
    }
}

/// The Manufacturer Info Data Block (Table 6.61).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ManufacturerInfo {
    /// USB vendor id, 0xffff without one.
    pub vendor_id: Id,
    /// USB product id.
    pub product_id: Id,
    /// The manufacturer's string up to its null; bytes that aren't printable ASCII are escaped.
    pub manufacturer: String,
}

impl ManufacturerInfo {
    pub(super) fn decode(data: &[u8]) -> Result<Self, Undecoded> {
        let Some(([v0, v1, p0, p1], string)) = data.split_first_chunk::<4>() else {
            return Err(Undecoded::BlockTooShort {
                have: data.len(),
                need: 4,
            });
        };
        let end = string.iter().position(|b| *b == 0).unwrap_or(string.len());
        let (string, _) = string.split_at(end);
        Ok(ManufacturerInfo {
            vendor_id: Id(u16::from_le_bytes([*v0, *v1])),
            product_id: Id(u16::from_le_bytes([*p0, *p1])),
            manufacturer: string.escape_ascii().to_string(),
        })
    }
}

impl fmt::Display for ManufacturerInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "vendor {}, product {}, \"{}\"",
            self.vendor_id, self.product_id, self.manufacturer
        )
    }
}

/// The PPS Status Data Block (Table 6.62).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PpsStatus {
    /// Output voltage, mV; `None` when the source doesn't measure it.
    pub voltage_mv: Option<u32>,
    /// Output current, mA; `None` when the source doesn't measure it.
    pub current_ma: Option<u32>,
    /// Temperature against the limits.
    pub temperature_status: TemperatureStatus,
    /// The source limits the current; else it holds the voltage.
    pub current_limit: bool,
}

impl PpsStatus {
    pub(super) fn decode(data: &[u8], notes: &mut Notes) -> Result<Self, Undecoded> {
        let [v0, v1, current, flags] = block::<4>(data, notes)?;
        notes.reserved("real time flags", u32::from(flags), 0xF1);
        let voltage = u16::from_le_bytes([v0, v1]);
        Ok(PpsStatus {
            voltage_mv: (voltage != 0xFFFF).then(|| u32::from(voltage) * 20),
            current_ma: (current != 0xFF).then(|| u32::from(current) * 50),
            temperature_status: TemperatureStatus::from_code((flags >> 1) & 0b11),
            current_limit: flags & 0b1000 != 0,
        })
    }
}

impl fmt::Display for PpsStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(match self.voltage_mv {
            Some(mv) => Milli(mv, "V").to_string(),
            None => "voltage not given".into(),
        });
        parts.add(match self.current_ma {
            Some(ma) => Milli(ma, "A").to_string(),
            None => "current not given".into(),
        });
        parts.add(if self.current_limit {
            "current limit"
        } else {
            "constant voltage"
        });
        parts.add(self.temperature_status.to_string());
        write!(f, "{parts}")
    }
}

/// The Country Info Data Block (Table 6.64).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CountryInfo {
    /// The country.
    pub country: String,
    /// What its authority defines.
    pub data: HexBytes,
}

impl CountryInfo {
    pub(super) fn decode(data: &[u8], notes: &mut Notes) -> Result<Self, Undecoded> {
        let Some(([first, second, r0, r1], rest)) = data.split_first_chunk::<4>() else {
            return Err(Undecoded::BlockTooShort {
                have: data.len(),
                need: 4,
            });
        };
        notes.reserved(
            "country info",
            u32::from(u16::from_le_bytes([*r0, *r1])),
            0xFFFF,
        );
        Ok(CountryInfo {
            country: country(*first, *second),
            data: HexBytes(rest.to_vec()),
        })
    }
}

/// The countries of a Country Codes Data Block (Table 6.63).
pub(super) fn country_codes(data: &[u8], notes: &mut Notes) -> Result<Vec<String>, Undecoded> {
    let Some(([count, reserved], codes)) = data.split_first_chunk::<2>() else {
        return Err(Undecoded::BlockTooShort {
            have: data.len(),
            need: 2,
        });
    };
    notes.reserved("country codes", u32::from(*reserved), 0xFF);
    let count = usize::from(*count);
    let Some((codes, _)) = codes.split_at_checked(count * 2) else {
        return Err(Undecoded::BlockTooShort {
            have: data.len(),
            need: 2 + count * 2,
        });
    };
    let (pairs, _) = codes.as_chunks::<2>();
    Ok(pairs
        .iter()
        .map(|[first, second]| country(*first, *second))
        .collect())
}

coded! {
    /// Extended control messages (Table 6.67).
    ExtendedControlType {
        EprGetSourceCap = 1, "epr_get_source_cap", "EPR_Get_Source_Cap";
        EprGetSinkCap = 2, "epr_get_sink_cap", "EPR_Get_Sink_Cap";
        EprKeepAlive = 3, "epr_keep_alive", "EPR_KeepAlive";
        EprKeepAliveAck = 4, "epr_keep_alive_ack", "EPR_KeepAlive_Ack";
    }
}
