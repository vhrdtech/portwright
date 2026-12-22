//! Mode objects of the alternate modes DisplayPort and Thunderbolt 3. Their specifications are not public: the
//! layouts follow the Linux kernel's `include/linux/usb/typec_dp.h` and `typec_tbt.h`, and bits that those don't name
//! are noted as reserved ones.

use std::fmt;

use serde::Serialize;

use super::bits::{Bits, Notes, Parts, coded};

/// The standard id of DisplayPort (USB PD R3.2 V1.1 Table 6.31).
pub(super) const DISPLAYPORT_SID: u16 = 0xFF01;
/// The vendor id that Thunderbolt 3 uses.
pub(super) const THUNDERBOLT_VID: u16 = 0x8087;

coded! {
    /// Which side of DisplayPort a port has.
    DpRole {
        None = 0, "none", "none";
        Sink = 1, "ufp_d", "sink (UFP_D)";
        Source = 2, "dfp_d", "source (DFP_D)";
        Both = 3, "both", "sink and source";
    }
}

coded! {
    /// The fastest DisplayPort signalling.
    DpSignalling {
        NotGiven = 0, "not_given", "signalling not given";
        Hbr3 = 1, "hbr3", "HBR3";
        Uhbr10 = 2, "uhbr10", "UHBR10";
        Uhbr20 = 3, "uhbr20", "UHBR20";
    }
}

coded! {
    /// The cable's electronics.
    CableElectronics {
        Passive = 0, "passive", "passive";
        Retimer = 1, "re_timer", "re-timer";
        Redriver = 2, "re_driver", "re-driver";
        Optical = 3, "optical", "optical";
    }
}

/// Pin assignments A to F of a bit field.
fn pins(field: u32) -> String {
    ('A'..='F')
        .enumerate()
        .filter(|(bit, _)| (field >> bit) & 1 == 1)
        .map(|(_, letter)| letter)
        .collect()
}

/// Bits of the DisplayPort capabilities and configuration objects that the header doesn't name: 25 to 24, 27, 31.
const DP_UNNAMED: u32 = (0b11 << 24) | (1 << 27) | (1 << 31);

/// The DisplayPort capabilities, a mode of Discover Modes.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DpCapabilities {
    /// What the port can be.
    pub role: DpRole,
    /// Fastest signalling.
    pub signalling: DpSignalling,
    /// UHBR13.5 too.
    pub uhbr13_5: bool,
    /// It has a receptacle, not a plug.
    pub receptacle: bool,
    /// The bit named `DP_CAP_USB`: USB 2.0 signalling is not used.
    pub usb2_not_used: bool,
    /// Pin assignments in bits 15 to 8, those of a source on a receptacle and of a sink on a plug, as letters.
    pub pins_low: String,
    /// Pin assignments in bits 23 to 16, those of a sink on a receptacle and of a source on a plug, as letters.
    pub pins_high: String,
    /// Its cable.
    pub cable: CableElectronics,
    /// The bit named `DP_CAP_DPAM_VERSION`: the version of DisplayPort Alt Mode, 0 or 1.
    pub dpam_version: u8,
}

impl DpCapabilities {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved(
            "DisplayPort capabilities",
            raw,
            DP_UNNAMED | (0b11 << 14) | (0b11 << 22),
        );
        DpCapabilities {
            role: DpRole::from_code(b.small(1, 0)),
            signalling: DpSignalling::from_code(b.small(5, 2)),
            uhbr13_5: b.flag(26),
            receptacle: b.flag(6),
            usb2_not_used: b.flag(7),
            pins_low: pins(b.field(15, 8)),
            pins_high: pins(b.field(23, 16)),
            cable: CableElectronics::from_code(b.small(29, 28)),
            dpam_version: b.small(30, 30),
        }
    }
}

impl fmt::Display for DpCapabilities {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(self.role.to_string());
        let (connector, source, sink) = if self.receptacle {
            ("receptacle", &self.pins_low, &self.pins_high)
        } else {
            ("plug", &self.pins_high, &self.pins_low)
        };
        parts.add(connector);
        if !source.is_empty() {
            parts.add(format!("source pins {source}"));
        }
        if !sink.is_empty() {
            parts.add(format!("sink pins {sink}"));
        }
        parts.add(self.signalling.to_string());
        parts.flag(self.uhbr13_5, "UHBR13.5");
        parts.flag(self.usb2_not_used, "USB 2.0 not used");
        parts.add(format!("cable {}", self.cable));
        parts.flag(self.dpam_version != 0, "DPAM version bit set");
        write!(f, "{parts}")
    }
}

coded! {
    /// What is connected to a DisplayPort adapter.
    DpConnection {
        None = 0, "none", "not connected";
        Source = 1, "dfp_d", "source connected (DFP_D)";
        Sink = 2, "ufp_d", "sink connected (UFP_D)";
        Both = 3, "both", "source and sink connected";
    }
}

/// The DisplayPort status, of Status Update and Attention.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DpStatus {
    /// What is connected.
    pub connection: DpConnection,
    /// The adapter is in low power.
    pub power_low: bool,
    /// The adapter works.
    pub enabled: bool,
    /// It prefers pins that leave USB SuperSpeed.
    pub prefer_multi_function: bool,
    /// It asks to go to USB.
    pub switch_to_usb: bool,
    /// It asks to leave the DisplayPort mode.
    pub exit_mode: bool,
    /// Hot Plug Detect is high.
    pub hpd_high: bool,
    /// An interrupt on Hot Plug Detect since the last status.
    pub hpd_irq: bool,
}

impl DpStatus {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved("DisplayPort status", raw, 0x7F_FFFF << 9);
        DpStatus {
            connection: DpConnection::from_code(b.small(1, 0)),
            power_low: b.flag(2),
            enabled: b.flag(3),
            prefer_multi_function: b.flag(4),
            switch_to_usb: b.flag(5),
            exit_mode: b.flag(6),
            hpd_high: b.flag(7),
            hpd_irq: b.flag(8),
        }
    }
}

impl fmt::Display for DpStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(self.connection.to_string());
        parts.add(if self.hpd_high { "HPD high" } else { "HPD low" });
        parts.flag(self.hpd_irq, "HPD interrupt");
        parts.flag(self.enabled, "enabled");
        parts.flag(self.power_low, "low power");
        parts.flag(self.prefer_multi_function, "prefers multi-function");
        parts.flag(self.switch_to_usb, "asks for USB");
        parts.flag(self.exit_mode, "asks to exit the mode");
        write!(f, "{parts}")
    }
}

coded! {
    /// What Configure makes of the partner's pins.
    DpConfiguration {
        Usb = 0, "usb", "USB, no DisplayPort";
        UfpAsSource = 1, "ufp_u_as_dfp_d", "partner is source (DFP_D)";
        UfpAsSink = 2, "ufp_u_as_ufp_d", "partner is sink (UFP_D)";
    }
}

/// The DisplayPort configuration, of Configure.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct DpConfig {
    /// What the partner's pins become.
    pub configuration: DpConfiguration,
    /// The chosen pin assignment, a letter; empty for USB.
    pub pins: String,
    /// Signalling.
    pub signalling: DpSignalling,
    /// UHBR13.5 too.
    pub uhbr13_5: bool,
    /// The cable.
    pub cable: CableElectronics,
    /// The bit named `DP_CONF_DPAM_VERSION`: the version of DisplayPort Alt Mode, 0 or 1.
    pub dpam_version: u8,
}

impl DpConfig {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved(
            "DisplayPort configuration",
            raw,
            DP_UNNAMED | (0b11 << 6) | (0x3FF << 14),
        );
        DpConfig {
            configuration: DpConfiguration::from_code(b.small(1, 0)),
            pins: pins(b.field(15, 8)),
            signalling: DpSignalling::from_code(b.small(5, 2)),
            uhbr13_5: b.flag(26),
            cable: CableElectronics::from_code(b.small(29, 28)),
            dpam_version: b.small(30, 30),
        }
    }
}

impl fmt::Display for DpConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(self.configuration.to_string());
        if !self.pins.is_empty() {
            parts.add(format!("pins {}", self.pins));
        }
        parts.add(self.signalling.to_string());
        parts.flag(self.uhbr13_5, "UHBR13.5");
        parts.add(format!("cable {}", self.cable));
        parts.flag(self.dpam_version != 0, "DPAM version bit set");
        write!(f, "{parts}")
    }
}

/// The Thunderbolt 3 mode of a device, on SOP.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TbtDevice {
    /// Bit 0, which tells the Thunderbolt mode from the vendor's others.
    pub thunderbolt: bool,
    /// A Thunderbolt 3 adapter, not a legacy one.
    pub tbt3_adapter: bool,
    /// The bit named `TBT_INTEL_SPECIFIC_B0`.
    pub intel_b0: bool,
    /// The bit named `TBT_VENDOR_SPECIFIC_B0`.
    pub vendor_b0: bool,
    /// The bit named `TBT_VENDOR_SPECIFIC_B1`.
    pub vendor_b1: bool,
}

impl TbtDevice {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        let named = 1 | (1 << 16) | (1 << 26) | (0b11 << 30);
        notes.reserved("Thunderbolt 3 device mode", raw, !named);
        TbtDevice {
            thunderbolt: b.flag(0),
            tbt3_adapter: b.flag(16),
            intel_b0: b.flag(26),
            vendor_b0: b.flag(30),
            vendor_b1: b.flag(31),
        }
    }
}

impl fmt::Display for TbtDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(if self.tbt3_adapter {
            "Thunderbolt 3 adapter"
        } else {
            "legacy adapter"
        });
        parts.flag(!self.thunderbolt, "Thunderbolt mode bit is 0");
        parts.flag(self.intel_b0, "Intel specific B0");
        parts.flag(self.vendor_b0, "vendor specific B0");
        parts.flag(self.vendor_b1, "vendor specific B1");
        write!(f, "{parts}")
    }
}

coded! {
    /// Speed of a Thunderbolt 3 cable.
    TbtSpeed {
        Usb3Gen1 = 1, "usb3_gen1", "USB 3 Gen1";
        Gbps10 = 2, "10_gbps", "10 Gbps";
        Gbps20 = 3, "10_and_20_gbps", "10 and 20 Gbps";
    }
}

coded! {
    /// Thunderbolt generations of a cable.
    TbtGeneration {
        Gen3 = 0, "gen3", "generation 3";
        Gen3Gen4 = 1, "gen3_gen4", "generations 3 and 4";
    }
}

/// The Thunderbolt 3 mode of a cable plug, on SOP' and SOP''.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TbtCable {
    /// Bit 0, which tells the Thunderbolt mode from the vendor's others.
    pub thunderbolt: bool,
    /// Speed.
    pub speed: TbtSpeed,
    /// Generations.
    pub generation: TbtGeneration,
    /// Fibre, not copper.
    pub optical: bool,
    /// It has a re-timer.
    pub retimer: bool,
    /// Its link training is unidirectional.
    pub link_training: bool,
    /// It is active.
    pub active: bool,
}

impl TbtCable {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        let named = 1 | (0xFF << 16) | (1 << 25);
        notes.reserved("Thunderbolt 3 cable mode", raw, !named);
        TbtCable {
            thunderbolt: b.flag(0),
            speed: TbtSpeed::from_code(b.small(18, 16)),
            generation: TbtGeneration::from_code(b.small(20, 19)),
            optical: b.flag(21),
            retimer: b.flag(22),
            link_training: b.flag(23),
            active: b.flag(25),
        }
    }
}

impl fmt::Display for TbtCable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(if self.active { "active" } else { "passive" });
        parts.add(self.speed.to_string());
        parts.add(self.generation.to_string());
        parts.flag(!self.thunderbolt, "Thunderbolt mode bit is 0");
        parts.flag(self.optical, "optical");
        parts.flag(self.retimer, "re-timer");
        parts.flag(self.link_training, "link training");
        write!(f, "{parts}")
    }
}

/// The object of Enter Mode for Thunderbolt 3: what the host found out about the cable.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct TbtEnter {
    /// Speed of the cable.
    pub speed: TbtSpeed,
    /// Generations of the cable.
    pub generation: TbtGeneration,
    /// The low speed receive line is unidirectional.
    pub unidirectional_lsrx: bool,
    /// The cable is active.
    pub active_cable: bool,
}

impl TbtEnter {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        // bit 0 is the mode bit, sent along by hosts
        let named = 1 | (0x1F << 16) | (0b11 << 23);
        notes.reserved("Thunderbolt 3 Enter Mode", raw, !named);
        TbtEnter {
            speed: TbtSpeed::from_code(b.small(18, 16)),
            generation: TbtGeneration::from_code(b.small(20, 19)),
            unidirectional_lsrx: b.flag(23),
            active_cable: b.flag(24),
        }
    }
}

impl fmt::Display for TbtEnter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(if self.active_cable {
            "active cable"
        } else {
            "passive cable"
        });
        parts.add(self.speed.to_string());
        parts.add(self.generation.to_string());
        parts.flag(self.unidirectional_lsrx, "unidirectional LSRX");
        write!(f, "{parts}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dock's DisplayPort mode: sink, receptacle, pins C, D and E in the sink's field.
    #[test]
    fn displayport_pins_follow_the_connector() {
        let mut notes = Notes::default();
        let caps = DpCapabilities::decode(0x001C_0045, &mut notes);
        assert_eq!(caps.role, DpRole::Sink);
        assert_eq!(caps.signalling, DpSignalling::Hbr3);
        assert_eq!(
            caps.to_string(),
            "sink (UFP_D), receptacle, sink pins CDE, HBR3, cable passive"
        );
        let plug = DpCapabilities::decode(0x0000_0C05, &mut notes);
        assert_eq!(
            plug.to_string(),
            "sink (UFP_D), plug, sink pins CD, HBR3, cable passive"
        );
        assert!(notes.0.is_empty(), "{:?}", notes.0);
    }

    #[test]
    fn displayport_status_and_configuration() {
        let mut notes = Notes::default();
        assert_eq!(
            DpStatus::decode(0x0000_019A, &mut notes).to_string(),
            "sink connected (UFP_D), HPD high, HPD interrupt, enabled, prefers multi-function"
        );
        assert_eq!(
            DpConfig::decode(0x0000_0406, &mut notes).to_string(),
            "partner is sink (UFP_D), pins C, HBR3, cable passive"
        );
        assert_eq!(
            DpConfig::decode(0, &mut notes).to_string(),
            "USB, no DisplayPort, signalling not given, cable passive"
        );
        assert!(notes.0.is_empty(), "{:?}", notes.0);
    }

    #[test]
    fn thunderbolt_objects() {
        let mut notes = Notes::default();
        assert_eq!(
            TbtDevice::decode(0x0001_0001, &mut notes).to_string(),
            "Thunderbolt 3 adapter"
        );
        assert_eq!(
            TbtCable::decode(0x000B_0001, &mut notes).to_string(),
            "passive, 10 and 20 Gbps, generations 3 and 4"
        );
        assert_eq!(
            TbtEnter::decode(0x0103_0001, &mut notes).to_string(),
            "active cable, 10 and 20 Gbps, generation 3"
        );
        assert!(notes.0.is_empty(), "{:?}", notes.0);
    }
}
