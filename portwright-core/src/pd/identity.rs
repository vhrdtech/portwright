//! The answer to Discover Identity: ID Header, Cert Stat, Product, and the objects of the product type (USB PD R3.2
//! V1.1 Tables 6.33 to 6.44).
//!
//! USB PD 3.2 no longer has the layouts of structured VDM version 1.0 (USB PD R2.0): the cable object and the
//! Alternate Mode Adapter object follow the Linux kernel's `include/linux/usb/pd_vdo.h`.

use std::fmt;

use serde::Serialize;

use super::bits::{Bits, Id, Milli, Notes, Parts, coded};
use super::header::Sop;
use super::vdm::VdmVersion;

coded! {
    /// What a product is as a USB device (Table 6.34), on SOP.
    UfpProduct {
        NotUfp = 0, "none", "no device side";
        Hub = 1, "hub", "hub";
        Peripheral = 2, "peripheral", "peripheral";
        PowerSink = 3, "psd", "power sinking device";
    }
}

coded! {
    /// What a product is as a USB device in structured VDM version 1.0, on SOP.
    LegacyProduct {
        Undefined = 0, "none", "undefined";
        Hub = 1, "hub", "hub";
        Peripheral = 2, "peripheral", "peripheral";
        AlternateModeAdapter = 5, "ama", "Alternate Mode Adapter";
    }
}

coded! {
    /// What a cable plug belongs to (Table 6.35), on SOP'.
    CableProduct {
        Undefined = 0, "none", "undefined";
        Passive = 3, "passive_cable", "passive cable";
        Active = 4, "active_cable", "active cable";
        VconnPowered = 6, "vpd", "VCONN-powered USB device";
    }
}

coded! {
    /// What a product is as a USB host (Table 6.36).
    DfpProduct {
        NotDfp = 0, "none", "no host side";
        Hub = 1, "hub", "hub";
        Host = 2, "host", "host";
        PowerBrick = 3, "power_brick", "power brick";
    }
}

coded! {
    /// Connector of the product (Table 6.33).
    Connector {
        NotGiven = 0, "not_given", "connector not given";
        Receptacle = 2, "receptacle", "receptacle";
        Plug = 3, "plug", "plug";
    }
}

/// The product type fields, which mean something else per start of packet and structured VDM version.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum Product {
    /// A port, structured VDM version 2.x.
    Port {
        /// As a USB device.
        device_product: UfpProduct,
        /// As a USB host.
        host_product: DfpProduct,
        /// Its connector.
        connector: Connector,
    },
    /// A port, structured VDM version 1.0.
    LegacyPort {
        /// As a USB device.
        device_product: LegacyProduct,
    },
    /// A cable plug.
    Cable {
        /// The kind of cable.
        cable_product: CableProduct,
    },
}

/// The ID Header VDO (Table 6.33).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct IdHeader {
    /// USB vendor id.
    pub vendor_id: Id,
    /// It has a USB host.
    pub usb_host: bool,
    /// It has a USB device.
    pub usb_device: bool,
    /// It has alternate modes.
    pub alternate_modes: bool,
    /// What it is.
    #[serde(flatten)]
    pub product: Product,
}

impl IdHeader {
    pub(super) fn decode(raw: u32, sop: Sop, version: VdmVersion, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        let ufp = b.small(29, 27);
        let (product, reserved) = match (sop.is_cable(), version == VdmVersion::V1_0) {
            (false, false) => (
                Product::Port {
                    device_product: UfpProduct::from_code(ufp),
                    host_product: DfpProduct::from_code(b.small(25, 23)),
                    connector: Connector::from_code(b.small(22, 21)),
                },
                0x1F << 16,
            ),
            (false, true) => (
                Product::LegacyPort {
                    device_product: LegacyProduct::from_code(ufp),
                },
                0x3FF << 16,
            ),
            // the connector field is there for a cable too, and says plug: the kind of cable tells more
            (true, false) => (
                Product::Cable {
                    cable_product: CableProduct::from_code(ufp),
                },
                (0b111 << 23) | (0x1F << 16),
            ),
            (true, true) => (
                Product::Cable {
                    cable_product: CableProduct::from_code(ufp),
                },
                0x3FF << 16,
            ),
        };
        notes.reserved("ID Header", raw, reserved);
        IdHeader {
            vendor_id: Id(b.half(15, 0)),
            usb_host: b.flag(31),
            usb_device: b.flag(30),
            alternate_modes: b.flag(26),
            product,
        }
    }
}

impl fmt::Display for IdHeader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(format!("vendor {}", self.vendor_id));
        match self.product {
            Product::Port {
                device_product,
                host_product,
                connector,
            } => {
                parts.add(format!("device: {device_product}"));
                parts.add(format!("host: {host_product}"));
                parts.add(connector.to_string());
            }
            Product::LegacyPort { device_product } => {
                parts.add(format!("device: {device_product}"));
            }
            Product::Cable { cable_product } => parts.add(cable_product.to_string()),
        }
        parts.flag(self.usb_host, "USB host data");
        parts.flag(self.usb_device, "USB device data");
        parts.flag(self.alternate_modes, "alternate modes");
        write!(f, "{parts}")
    }
}

coded! {
    /// The fastest USB signalling.
    UsbSpeed {
        Usb2 = 0, "usb2", "USB 2.0 only";
        Gen1 = 1, "usb3_gen1", "USB 3.2 Gen1";
        Gen2 = 2, "usb3_usb4_gen2", "USB 3.2/USB4 Gen2";
        Gen3 = 3, "usb4_gen3", "USB4 Gen3";
        Gen4 = 4, "usb4_gen4", "USB4 Gen4";
    }
}

coded! {
    /// VCONN power an adapter needs (Table 6.39).
    VconnPower {
        W1 = 0, "1_w", "1 W";
        W1_5 = 1, "1.5_w", "1.5 W";
        W2 = 2, "2_w", "2 W";
        W3 = 3, "3_w", "3 W";
        W4 = 4, "4_w", "4 W";
        W5 = 5, "5_w", "5 W";
        W6 = 6, "6_w", "6 W";
    }
}

/// The UFP VDO, version 1.3 (Table 6.39).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct UfpVdo {
    /// USB 2.0 device.
    pub usb2: bool,
    /// USB 2.0 device, Billboard only.
    pub usb2_billboard: bool,
    /// USB 3.2 device.
    pub usb3: bool,
    /// USB4 device.
    pub usb4: bool,
    /// VCONN power it needs, when it needs VCONN.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vconn_power: Option<VconnPower>,
    /// Its alternate modes work without VBUS.
    pub works_without_vbus: bool,
    /// It has the Thunderbolt 3 alternate mode.
    pub thunderbolt3: bool,
    /// It has alternate modes that reconfigure the connector's signals, other than Thunderbolt 3.
    pub reconfiguring_modes: bool,
    /// It has alternate modes that leave the connector's signals.
    pub other_modes: bool,
    /// Fastest USB signalling.
    pub speed: UsbSpeed,
}

impl UfpVdo {
    /// The code of the version whose layout this is.
    pub(super) const VERSION: u32 = 0b011;

    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved("UFP VDO", raw, (1 << 28) | (0x7FF << 11));
        UfpVdo {
            usb2: b.flag(24),
            usb2_billboard: b.flag(25),
            usb3: b.flag(26),
            usb4: b.flag(27),
            vconn_power: b.flag(7).then(|| VconnPower::from_code(b.small(10, 8))),
            works_without_vbus: b.flag(6),
            thunderbolt3: b.flag(3),
            reconfiguring_modes: b.flag(4),
            other_modes: b.flag(5),
            speed: UsbSpeed::from_code(b.small(2, 0)),
        }
    }
}

impl fmt::Display for UfpVdo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(self.speed.to_string());
        parts.flag(self.usb2, "USB 2.0 device");
        parts.flag(self.usb2_billboard, "USB 2.0 Billboard device");
        parts.flag(self.usb3, "USB 3.2 device");
        parts.flag(self.usb4, "USB4 device");
        parts.flag(self.thunderbolt3, "Thunderbolt 3");
        parts.flag(self.reconfiguring_modes, "reconfiguring alternate modes");
        parts.flag(self.other_modes, "non-reconfiguring alternate modes");
        if let Some(power) = self.vconn_power {
            parts.add(format!("needs VCONN {power}"));
        }
        parts.flag(self.works_without_vbus, "works without VBUS");
        write!(f, "{parts}")
    }
}

/// The DFP VDO, version 1.2 (Table 6.40).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct DfpVdo {
    /// USB 2.0 host.
    pub usb2: bool,
    /// USB 3.2 host.
    pub usb3: bool,
    /// USB4 host.
    pub usb4: bool,
    /// Which port of the product this is.
    pub port_number: u8,
}

impl DfpVdo {
    /// The code of the version whose layout this is.
    pub(super) const VERSION: u32 = 0b010;

    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved("DFP VDO", raw, (0b11 << 27) | (0x1FFFF << 5));
        DfpVdo {
            usb2: b.flag(24),
            usb3: b.flag(25),
            usb4: b.flag(26),
            port_number: b.small(4, 0),
        }
    }
}

impl fmt::Display for DfpVdo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(format!("port {}", self.port_number));
        parts.flag(self.usb2, "USB 2.0 host");
        parts.flag(self.usb3, "USB 3.2 host");
        parts.flag(self.usb4, "USB4 host");
        write!(f, "{parts}")
    }
}

coded! {
    /// The far end of a cable.
    CableEnd {
        TypeC = 2, "type_c", "USB-C to USB-C";
        Captive = 3, "captive", "captive";
    }
}

coded! {
    /// The far end of a cable, structured VDM version 1.0.
    LegacyCableEnd {
        TypeA = 0, "type_a", "USB-C to USB-A";
        TypeB = 1, "type_b", "USB-C to USB-B";
        TypeC = 2, "type_c", "USB-C to USB-C";
        Captive = 3, "captive", "captive";
    }
}

coded! {
    /// VBUS current a cable carries.
    CableCurrent {
        A3 = 1, "3_a", "3 A";
        A5 = 2, "5_a", "5 A";
    }
}

coded! {
    /// Latency of a passive cable (Table 6.41).
    PassiveLatency {
        Ns10 = 1, "under_10_ns", "under 10 ns (~1 m)";
        Ns20 = 2, "10_to_20_ns", "10 to 20 ns (~2 m)";
        Ns30 = 3, "20_to_30_ns", "20 to 30 ns (~3 m)";
        Ns40 = 4, "30_to_40_ns", "30 to 40 ns (~4 m)";
        Ns50 = 5, "40_to_50_ns", "40 to 50 ns (~5 m)";
        Ns60 = 6, "50_to_60_ns", "50 to 60 ns (~6 m)";
        Ns70 = 7, "60_to_70_ns", "60 to 70 ns (~7 m)";
        Longer = 8, "over_70_ns", "over 70 ns (over ~7 m)";
    }
}

coded! {
    /// Latency of an active cable (Table 6.42).
    ActiveLatency {
        Ns10 = 1, "under_10_ns", "under 10 ns (~1 m)";
        Ns20 = 2, "10_to_20_ns", "10 to 20 ns (~2 m)";
        Ns30 = 3, "20_to_30_ns", "20 to 30 ns (~3 m)";
        Ns40 = 4, "30_to_40_ns", "30 to 40 ns (~4 m)";
        Ns50 = 5, "40_to_50_ns", "40 to 50 ns (~5 m)";
        Ns60 = 6, "50_to_60_ns", "50 to 60 ns (~6 m)";
        Ns70 = 7, "60_to_70_ns", "60 to 70 ns (~7 m)";
        Us1 = 8, "1000_ns", "1000 ns (~100 m)";
        Us2 = 9, "2000_ns", "2000 ns (~200 m)";
        Us3 = 10, "3000_ns", "3000 ns (~300 m)";
    }
}

coded! {
    /// VCONN of a passive cable (Table 6.41).
    PassiveTermination {
        VconnNotRequired = 0, "vconn_not_required", "VCONN not required";
        VconnRequired = 1, "vconn_required", "VCONN required";
    }
}

coded! {
    /// Active ends of an active cable (Table 6.42).
    ActiveTermination {
        OneEnd = 2, "one_end_active", "one end active";
        BothEnds = 3, "both_ends_active", "both ends active";
    }
}

/// The fields that passive and active cables share.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct CableBase {
    /// Hardware version, of the vendor.
    pub hardware_version: u8,
    /// Firmware version, of the vendor.
    pub firmware_version: u8,
    /// The far end.
    pub far_end: CableEnd,
    /// It can carry EPR.
    pub epr_capable: bool,
    /// The most VBUS it stands, V. The deprecated codes of 30 V and 40 V count as 20 V, as the specification says.
    pub max_vbus_v: u8,
    /// Fastest USB signalling.
    pub speed: UsbSpeed,
}

impl CableBase {
    fn decode(b: Bits) -> Self {
        CableBase {
            hardware_version: b.small(31, 28),
            firmware_version: b.small(27, 24),
            far_end: CableEnd::from_code(b.small(19, 18)),
            epr_capable: b.flag(17),
            max_vbus_v: if b.field(10, 9) == 0b11 { 50 } else { 20 },
            speed: UsbSpeed::from_code(b.small(2, 0)),
        }
    }

    fn describe(&self, parts: &mut Parts) {
        parts.add(self.far_end.to_string());
        parts.add(self.speed.to_string());
        parts.add(format!("max {} V", self.max_vbus_v));
        parts.flag(self.epr_capable, "EPR capable");
        parts.add(format!(
            "hardware {}, firmware {}",
            self.hardware_version, self.firmware_version
        ));
    }
}

/// The version field of a cable or VPD object. Passive cables and VPDs have one layout, version 1.0 with code 0;
/// active cables have [`ActiveCable1::VERSIONS`].
pub(super) fn cable_version(raw: u32) -> u32 {
    Bits(raw).field(23, 21)
}

/// The Passive Cable VDO (Table 6.41).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct PassiveCable {
    /// What active cables have too.
    #[serde(flatten)]
    pub base: CableBase,
    /// VBUS current.
    pub vbus_current: CableCurrent,
    /// Latency, which stands for its length.
    pub latency: PassiveLatency,
    /// VCONN.
    pub termination: PassiveTermination,
}

impl PassiveCable {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved(
            "Passive Cable VDO",
            raw,
            (1 << 20) | (0b11 << 7) | (0b11 << 3),
        );
        PassiveCable {
            base: CableBase::decode(b),
            vbus_current: CableCurrent::from_code(b.small(6, 5)),
            latency: PassiveLatency::from_code(b.small(16, 13)),
            termination: PassiveTermination::from_code(b.small(12, 11)),
        }
    }
}

impl fmt::Display for PassiveCable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(format!("VBUS {}", self.vbus_current));
        self.base.describe(&mut parts);
        parts.add(self.latency.to_string());
        parts.add(self.termination.to_string());
        write!(f, "{parts}")
    }
}

coded! {
    /// The SBU wires of an active cable: bits 8 and 7 of Table 6.42, where bit 7 has no meaning without the wires.
    SbuWires {
        Passive = 0, "passive", "passive SBU wires";
        Active = 1, "active", "active SBU wires";
        None = 2, "none", "no SBU wires";
        NoneActive = 3, "none", "no SBU wires";
    }
}

/// The first Active Cable VDO (Table 6.42).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ActiveCable1 {
    /// What passive cables have too.
    #[serde(flatten)]
    pub base: CableBase,
    /// VBUS current, when VBUS goes through the cable.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vbus_current: Option<CableCurrent>,
    /// Latency, electronics included.
    pub latency: ActiveLatency,
    /// Its active ends.
    pub termination: ActiveTermination,
    /// SBU wires.
    pub sbu: SbuWires,
    /// The far plug answers on SOP''.
    pub sop_double_prime: bool,
}

impl ActiveCable1 {
    /// The version codes that have this layout. Table 6.42 (page 179) allows only version 1.0, code 0. The example of
    /// an active cable in Table C.2 (page 1018) has version 1.2, code 2, and the Linux kernel's `pd_vdo.h` also names
    /// version 1.3, code 3; both give the fields of Table 6.42.
    pub(super) const VERSIONS: [u32; 3] = [0, 2, 3];

    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        let version = cable_version(raw);
        if version != 0 {
            notes.0.push(format!(
                "Active Cable VDO1: reserved version code {version}, read as version 1.0"
            ));
        }
        notes.reserved("Active Cable VDO1", raw, 1 << 20);
        ActiveCable1 {
            base: CableBase::decode(b),
            vbus_current: b.flag(4).then(|| CableCurrent::from_code(b.small(6, 5))),
            latency: ActiveLatency::from_code(b.small(16, 13)),
            termination: ActiveTermination::from_code(b.small(12, 11)),
            sbu: SbuWires::from_code(b.small(8, 7)),
            sop_double_prime: b.flag(3),
        }
    }
}

impl fmt::Display for ActiveCable1 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(match self.vbus_current {
            Some(current) => format!("VBUS {current}"),
            None => "no VBUS wire".into(),
        });
        self.base.describe(&mut parts);
        parts.add(self.latency.to_string());
        parts.add(self.termination.to_string());
        parts.add(self.sbu.to_string());
        parts.flag(self.sop_double_prime, "answers on SOP''");
        write!(f, "{parts}")
    }
}

coded! {
    /// Power of an active cable in U3 or CLd (Table 6.43).
    IdlePower {
        Over10mW = 0, "over_10_mw", "over 10 mW";
        To10mW = 1, "5_to_10_mw", "5 to 10 mW";
        To5mW = 2, "1_to_5_mw", "1 to 5 mW";
        To1mW = 3, "0.5_to_1_mw", "0.5 to 1 mW";
        To500uW = 4, "0.2_to_0.5_mw", "0.2 to 0.5 mW";
        To200uW = 5, "50_to_200_uw", "50 to 200 uW";
        Under50uW = 6, "under_50_uw", "under 50 uW";
    }
}

/// The second Active Cable VDO (Table 6.43).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ActiveCable2 {
    /// The highest internal temperature it works at, °C.
    pub max_operating_c: u8,
    /// The temperature it shuts down at, °C.
    pub shutdown_c: u8,
    /// Power in U3 or CLd.
    pub idle_power: IdlePower,
    /// It goes from U3 to U0 through U3S.
    pub u3_through_u3s: bool,
    /// Fibre, not copper.
    pub optical: bool,
    /// A re-timer, not a re-driver.
    pub retimer: bool,
    /// It carries USB 2.0.
    pub usb2: bool,
    /// USB 2.0 hub hops it counts for.
    pub usb2_hub_hops: u8,
    /// It carries USB 3.2 SuperSpeed.
    pub usb3: bool,
    /// It carries USB4.
    pub usb4: bool,
    /// Two lanes, not one.
    pub two_lanes: bool,
    /// Its ends are optically isolated.
    pub optically_isolated: bool,
    /// It carries USB4 with more lanes one way than the other.
    pub usb4_asymmetric: bool,
    /// USB Gen2 or faster, not Gen1.
    pub gen2_or_higher: bool,
}

impl ActiveCable2 {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved("Active Cable VDO2", raw, 1 << 15);
        ActiveCable2 {
            max_operating_c: b.small(31, 24),
            shutdown_c: b.small(23, 16),
            idle_power: IdlePower::from_code(b.small(14, 12)),
            u3_through_u3s: b.flag(11),
            optical: b.flag(10),
            retimer: b.flag(9),
            // 0 stands for "supported" in the next three
            usb4: !b.flag(8),
            usb2_hub_hops: b.small(7, 6),
            usb2: !b.flag(5),
            usb3: !b.flag(4),
            two_lanes: b.flag(3),
            optically_isolated: b.flag(2),
            usb4_asymmetric: b.flag(1),
            gen2_or_higher: b.flag(0),
        }
    }
}

impl fmt::Display for ActiveCable2 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let either = |set, yes: &'static str, no: &'static str| if set { yes } else { no };
        let mut parts = Parts::default();
        parts.add(either(self.optical, "optical", "copper"));
        parts.add(either(self.retimer, "re-timer", "re-driver"));
        parts.add(either(self.two_lanes, "two lanes", "one lane"));
        parts.add(either(self.gen2_or_higher, "Gen2 or higher", "Gen1"));
        if self.usb2 {
            parts.add(format!("USB 2.0 ({} hub hops)", self.usb2_hub_hops));
        }
        parts.flag(self.usb3, "USB 3.2");
        parts.flag(self.usb4, "USB4");
        parts.flag(self.usb4_asymmetric, "USB4 asymmetric");
        parts.flag(self.optically_isolated, "optically isolated");
        parts.add(format!(
            "works to {} °C, shuts down at {} °C",
            self.max_operating_c, self.shutdown_c
        ));
        parts.add(format!("idle {}", self.idle_power));
        parts.flag(self.u3_through_u3s, "U3 to U0 through U3S");
        write!(f, "{parts}")
    }
}

coded! {
    /// Fastest USB signalling of a cable, structured VDM version 1.0.
    LegacyCableSpeed {
        Usb2 = 0, "usb2", "USB 2.0 only";
        Gen1 = 1, "usb3_gen1", "USB 3.1 Gen1";
        Gen2 = 2, "usb3_gen2", "USB 3.1 Gen1 and Gen2";
    }
}

coded! {
    /// Fastest USB signalling of an adapter, structured VDM version 1.0.
    LegacyAdapterSpeed {
        Usb2 = 0, "usb2", "USB 2.0 only";
        Gen1 = 1, "usb3_gen1", "USB 3.1 Gen1";
        Gen2 = 2, "usb3_gen2", "USB 3.1 Gen1 and Gen2";
        Billboard = 3, "usb2_billboard", "USB 2.0 Billboard only";
    }
}

coded! {
    /// VCONN and active ends of a cable, structured VDM version 1.0.
    LegacyTermination {
        VconnNotRequired = 0, "vconn_not_required", "VCONN not required";
        VconnRequired = 1, "vconn_required", "VCONN required";
        OneEnd = 2, "one_end_active", "one end active";
        BothEnds = 3, "both_ends_active", "both ends active";
    }
}

coded! {
    /// Latency of a cable, structured VDM version 1.0: the codes that passive and active cables share.
    LegacyLatency {
        Ns10 = 1, "under_10_ns", "under 10 ns (~1 m)";
        Ns20 = 2, "10_to_20_ns", "10 to 20 ns (~2 m)";
        Ns30 = 3, "20_to_30_ns", "20 to 30 ns (~3 m)";
        Ns40 = 4, "30_to_40_ns", "30 to 40 ns (~4 m)";
        Ns50 = 5, "40_to_50_ns", "40 to 50 ns (~5 m)";
        Ns60 = 6, "50_to_60_ns", "50 to 60 ns (~6 m)";
        Ns70 = 7, "60_to_70_ns", "60 to 70 ns (~7 m)";
    }
}

/// The cable object of structured VDM version 1.0, for passive and active cables. Bits 10 to 7, whether each
/// SuperSpeed pair can change its direction, are not decoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct LegacyCable {
    /// Hardware version, of the vendor.
    pub hardware_version: u8,
    /// Firmware version, of the vendor.
    pub firmware_version: u8,
    /// The far end.
    pub far_end: LegacyCableEnd,
    /// Latency, which stands for its length.
    pub latency: LegacyLatency,
    /// VCONN and active ends.
    pub termination: LegacyTermination,
    /// VBUS current, when the cable gives one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vbus_current: Option<CableCurrent>,
    /// VBUS goes through the cable.
    pub vbus_through: bool,
    /// The far plug answers on SOP''.
    pub sop_double_prime: bool,
    /// Fastest USB signalling.
    pub speed: LegacyCableSpeed,
}

impl LegacyCable {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved("Cable VDO", raw, (0xF << 20) | (1 << 17));
        LegacyCable {
            hardware_version: b.small(31, 28),
            firmware_version: b.small(27, 24),
            far_end: LegacyCableEnd::from_code(b.small(19, 18)),
            latency: LegacyLatency::from_code(b.small(16, 13)),
            termination: LegacyTermination::from_code(b.small(12, 11)),
            vbus_current: (b.field(6, 5) != 0).then(|| CableCurrent::from_code(b.small(6, 5))),
            vbus_through: b.flag(4),
            sop_double_prime: b.flag(3),
            speed: LegacyCableSpeed::from_code(b.small(2, 0)),
        }
    }
}

impl fmt::Display for LegacyCable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        if let Some(current) = self.vbus_current {
            parts.add(format!("VBUS {current}"));
        }
        parts.add(self.far_end.to_string());
        parts.add(self.speed.to_string());
        parts.add(self.latency.to_string());
        parts.add(self.termination.to_string());
        parts.flag(self.vbus_through, "VBUS through the cable");
        parts.flag(self.sop_double_prime, "answers on SOP''");
        parts.add(format!(
            "hardware {}, firmware {}",
            self.hardware_version, self.firmware_version
        ));
        write!(f, "{parts}")
    }
}

/// The Alternate Mode Adapter object of structured VDM version 1.0.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct AlternateModeAdapter {
    /// Hardware version, of the vendor.
    pub hardware_version: u8,
    /// Firmware version, of the vendor.
    pub firmware_version: u8,
    /// VCONN power it needs, when it needs VCONN.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vconn_power: Option<VconnPower>,
    /// It needs VBUS.
    pub needs_vbus: bool,
    /// Fastest USB signalling.
    pub speed: LegacyAdapterSpeed,
}

impl AlternateModeAdapter {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved("AMA VDO", raw, 0xFFF << 12);
        AlternateModeAdapter {
            hardware_version: b.small(31, 28),
            firmware_version: b.small(27, 24),
            vconn_power: b.flag(4).then(|| VconnPower::from_code(b.small(7, 5))),
            needs_vbus: b.flag(3),
            speed: LegacyAdapterSpeed::from_code(b.small(2, 0)),
        }
    }
}

impl fmt::Display for AlternateModeAdapter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(self.speed.to_string());
        if let Some(power) = self.vconn_power {
            parts.add(format!("needs VCONN {power}"));
        }
        parts.flag(self.needs_vbus, "needs VBUS");
        parts.add(format!(
            "hardware {}, firmware {}",
            self.hardware_version, self.firmware_version
        ));
        write!(f, "{parts}")
    }
}

/// Charge-through of a VCONN-powered USB device.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ChargeThrough {
    /// The current it carries, A.
    pub max_current_a: u8,
    /// VBUS impedance, mΩ.
    pub vbus_impedance_mohm: u8,
    /// Ground impedance, mΩ.
    pub ground_impedance_mohm: u8,
}

/// The VPD VDO (Table 6.44). Its VBUS is 20 V at most: the codes of more are deprecated and count as 20 V.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct VconnPoweredDevice {
    /// Hardware version, of the vendor.
    pub hardware_version: u8,
    /// Firmware version, of the vendor.
    pub firmware_version: u8,
    /// Charge-through, when it has it.
    pub charge_through: Option<ChargeThrough>,
}

impl VconnPoweredDevice {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        let through = b.flag(0);
        // without charge-through its current and impedances are reserved
        let unused = if through { 0 } else { (1 << 14) | (0xFFF << 1) };
        notes.reserved("VPD VDO", raw, (0xF << 17) | (1 << 13) | unused);
        VconnPoweredDevice {
            hardware_version: b.small(31, 28),
            firmware_version: b.small(27, 24),
            charge_through: through.then(|| ChargeThrough {
                max_current_a: if b.flag(14) { 5 } else { 3 },
                vbus_impedance_mohm: b.small(12, 7) * 2,
                ground_impedance_mohm: b.small(6, 1),
            }),
        }
    }
}

impl fmt::Display for VconnPoweredDevice {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        match self.charge_through {
            Some(c) => parts.add(format!(
                "charge-through {}, VBUS {} mΩ, ground {} mΩ",
                Milli(u32::from(c.max_current_a) * 1000, "A"),
                c.vbus_impedance_mohm,
                c.ground_impedance_mohm
            )),
            None => parts.add("no charge-through"),
        }
        parts.add(format!(
            "hardware {}, firmware {}",
            self.hardware_version, self.firmware_version
        ));
        write!(f, "{parts}")
    }
}
