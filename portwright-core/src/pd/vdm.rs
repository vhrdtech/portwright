//! Vendor Defined Messages: the header, and the objects of the structured commands (USB PD R3.2 V1.1 6.4.4).

use std::fmt;

use serde::Serialize;

use super::Undecoded;
use super::bits::{Bits, Id, Notes, RawObject, coded};
use super::header::Sop;
use super::identity::{
    ActiveCable1, ActiveCable2, AlternateModeAdapter, CableProduct, DfpProduct, DfpVdo, IdHeader,
    LegacyCable, LegacyProduct, PassiveCable, Product, UfpProduct, UfpVdo, VconnPoweredDevice,
    cable_version,
};
use super::modes::{
    DISPLAYPORT_SID, DpCapabilities, DpConfig, DpStatus, THUNDERBOLT_VID, TbtCable, TbtDevice,
    TbtEnter,
};

/// The standard id of USB PD itself (Table 6.31).
const PD_SID: u16 = 0xFF00;

coded! {
    /// Version of a structured VDM (Table 6.29): major and minor field together.
    VdmVersion {
        V1_0 = 0b0000, "1.0", "1.0";
        V2_0 = 0b0100, "2.0", "2.0";
        V2_1 = 0b0101, "2.1", "2.1";
    }
}

coded! {
    /// Whether a structured VDM asks or answers (Table 6.29).
    CommandType {
        Request = 0, "req", "REQ";
        Ack = 1, "ack", "ACK";
        Nak = 2, "nak", "NAK";
        Busy = 3, "busy", "BUSY";
    }
}

coded! {
    /// The commands that every SVID has (Table 6.29).
    StandardCommand {
        DiscoverIdentity = 1, "discover_identity", "Discover Identity";
        DiscoverSvids = 2, "discover_svids", "Discover SVIDs";
        DiscoverModes = 3, "discover_modes", "Discover Modes";
        EnterMode = 4, "enter_mode", "Enter Mode";
        ExitMode = 5, "exit_mode", "Exit Mode";
        Attention = 6, "attention", "Attention";
    }
}

/// The command of a structured VDM.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// One that every SVID has.
    Standard(StandardCommand),
    /// Command 16 of DisplayPort.
    DpStatusUpdate,
    /// Command 17 of DisplayPort.
    DpConfigure,
    /// Another one of 16 to 31, whose meaning the SVID's owner defines.
    SvidSpecific(u8),
}

impl Command {
    fn from_code(code: u8, svid: u16) -> Self {
        match (code, svid) {
            (16, DISPLAYPORT_SID) => Command::DpStatusUpdate,
            (17, DISPLAYPORT_SID) => Command::DpConfigure,
            (16.., _) => Command::SvidSpecific(code),
            _ => Command::Standard(StandardCommand::from_code(code)),
        }
    }
}

impl fmt::Display for Command {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Command::Standard(StandardCommand::Reserved(code)) => {
                write!(f, "reserved command {code}")
            }
            Command::Standard(command) => write!(f, "{command}"),
            Command::DpStatusUpdate => f.write_str("DisplayPort Status Update"),
            Command::DpConfigure => f.write_str("DisplayPort Configure"),
            Command::SvidSpecific(code) => write!(f, "SVID specific command {code}"),
        }
    }
}

impl Serialize for Command {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        match self {
            Command::Standard(command) => command.serialize(s),
            Command::DpStatusUpdate => s.serialize_str("dp_status_update"),
            Command::DpConfigure => s.serialize_str("dp_configure"),
            Command::SvidSpecific(code) => s.collect_str(&format_args!("svid_specific_{code}")),
        }
    }
}

/// A Vendor Defined Message.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "vdm", rename_all = "snake_case")]
pub enum Vdm {
    /// One in the owner's own format.
    Unstructured {
        /// The owner: a vendor id or a standard id.
        svid: Id,
        /// Bits 14 to 0 of the header, the owner's.
        vendor_bits: u16,
        /// The objects.
        objects: Vec<RawObject>,
    },
    /// One in the format of the specification.
    Structured {
        /// Whose command it is.
        svid: Id,
        /// Version of the structured VDM.
        version: VdmVersion,
        /// The command.
        command: Command,
        /// Whether it asks or answers.
        command_type: CommandType,
        /// The mode that Enter Mode, Exit Mode and Attention are about, from 1; 7 in Exit Mode is all modes.
        object_position: u8,
        /// The objects.
        objects: Vec<Vdo>,
    },
}

/// One object of a structured VDM.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "vdo", rename_all = "snake_case")]
pub enum Vdo {
    /// ID Header.
    IdHeader(IdHeader),
    /// Cert Stat: the id that USB-IF gave the product before certification, 0 without one.
    CertStat {
        /// The id.
        xid: RawObject,
    },
    /// Product.
    Product {
        /// USB product id.
        product_id: Id,
        /// `bcdDevice`, the product's version.
        device_version: Id,
    },
    /// UFP: the device side.
    Ufp(UfpVdo),
    /// The zero object between UFP and DFP.
    Padding,
    /// DFP: the host side.
    Dfp(DfpVdo),
    /// Passive cable.
    PassiveCable(PassiveCable),
    /// Active cable, the first object.
    ActiveCable1(ActiveCable1),
    /// Active cable, the second object.
    ActiveCable2(ActiveCable2),
    /// Cable, of structured VDM version 1.0.
    LegacyCable(LegacyCable),
    /// Alternate Mode Adapter, of structured VDM version 1.0.
    AlternateModeAdapter(AlternateModeAdapter),
    /// VCONN-powered USB device.
    VconnPoweredDevice(VconnPoweredDevice),
    /// Two SVIDs of Discover SVIDs; 0x0000 ends the list.
    Svids {
        /// The SVIDs.
        svids: [Id; 2],
    },
    /// A DisplayPort mode.
    DpCapabilities(DpCapabilities),
    /// The DisplayPort status.
    DpStatus(DpStatus),
    /// The DisplayPort configuration.
    DpConfig(DpConfig),
    /// A Thunderbolt 3 mode of a device.
    TbtDevice(TbtDevice),
    /// A Thunderbolt 3 mode of a cable plug.
    TbtCable(TbtCable),
    /// What a host enters Thunderbolt 3 with.
    TbtEnter(TbtEnter),
    /// One that is not decoded.
    Raw {
        /// The object as sent.
        raw: RawObject,
        /// Why it is not decoded.
        reason: String,
    },
}

impl fmt::Display for Vdo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Vdo::IdHeader(v) => write!(f, "ID Header: {v}"),
            Vdo::CertStat { xid } => write!(f, "Cert Stat: XID {xid}"),
            Vdo::Product {
                product_id,
                device_version,
            } => write!(f, "Product: {product_id}, version {device_version}"),
            Vdo::Ufp(v) => write!(f, "UFP: {v}"),
            Vdo::Padding => f.write_str("padding"),
            Vdo::Dfp(v) => write!(f, "DFP: {v}"),
            Vdo::PassiveCable(v) => write!(f, "Passive Cable: {v}"),
            Vdo::ActiveCable1(v) => write!(f, "Active Cable 1: {v}"),
            Vdo::ActiveCable2(v) => write!(f, "Active Cable 2: {v}"),
            Vdo::LegacyCable(v) => write!(f, "Cable: {v}"),
            Vdo::AlternateModeAdapter(v) => write!(f, "Alternate Mode Adapter: {v}"),
            Vdo::VconnPoweredDevice(v) => write!(f, "VPD: {v}"),
            Vdo::Svids { svids: [a, b] } => write!(f, "SVIDs: {a}, {b}"),
            Vdo::DpCapabilities(v) => write!(f, "DisplayPort: {v}"),
            Vdo::DpStatus(v) => write!(f, "DisplayPort status: {v}"),
            Vdo::DpConfig(v) => write!(f, "DisplayPort configuration: {v}"),
            Vdo::TbtDevice(v) => write!(f, "Thunderbolt 3: {v}"),
            Vdo::TbtCable(v) => write!(f, "Thunderbolt 3 cable: {v}"),
            Vdo::TbtEnter(v) => write!(f, "Thunderbolt 3: {v}"),
            Vdo::Raw { raw, reason } => write!(f, "{raw}: {reason}"),
        }
    }
}

fn raw(object: u32, reason: impl Into<String>) -> Vdo {
    Vdo::Raw {
        raw: RawObject(object),
        reason: reason.into(),
    }
}

/// The bits of an unstructured VDM header that are the owner's, with the owner.
pub(super) fn unstructured_header(header: u32) -> (Id, u16) {
    let b = Bits(header);
    (Id(b.half(31, 16)), b.half(14, 0))
}

impl Vdm {
    /// The message of `header` and `objects`, received or sent with `sop`.
    pub(super) fn decode(
        header: u32,
        objects: &[u32],
        sop: Sop,
        notes: &mut Notes,
    ) -> Result<Self, Undecoded> {
        let b = Bits(header);
        let (svid, vendor_bits) = unstructured_header(header);
        if !b.flag(15) {
            return Ok(Vdm::Unstructured {
                svid,
                vendor_bits,
                objects: objects.iter().copied().map(RawObject).collect(),
            });
        }
        let version = VdmVersion::from_code(b.small(14, 11));
        if let VdmVersion::Reserved(code) = version {
            return Err(Undecoded::ReservedValue {
                field: "structured VDM version",
                value: u32::from(code),
            });
        }
        notes.reserved("VDM header", header, 1 << 5);
        let command = Command::from_code(b.small(4, 0), svid.0);
        let command_type = CommandType::from_code(b.small(7, 6));
        let context = Context {
            svid: svid.0,
            version,
            sop,
        };
        Ok(Vdm::Structured {
            svid,
            version,
            command,
            command_type,
            object_position: b.small(10, 8),
            objects: context.objects(command, command_type, objects, notes),
        })
    }

    /// The text: the header on the first line, an object on each other one.
    pub(super) fn lines(&self) -> Vec<String> {
        match self {
            Vdm::Unstructured {
                svid,
                vendor_bits,
                objects,
            } => {
                let first = format!("unstructured, SVID {svid}, vendor bits {vendor_bits:#06x}");
                std::iter::once(first)
                    .chain(objects.iter().map(ToString::to_string))
                    .collect()
            }
            Vdm::Structured {
                svid,
                version,
                command,
                command_type,
                object_position,
                objects,
            } => {
                let mut first = format!("{command} {command_type}, SVID {svid}, version {version}");
                if *object_position != 0 {
                    first.push_str(&format!(", mode {object_position}"));
                }
                std::iter::once(first)
                    .chain(objects.iter().map(ToString::to_string))
                    .collect()
            }
        }
    }
}

/// What the meaning of a structured VDM's objects depends on, beside the command.
struct Context {
    svid: u16,
    version: VdmVersion,
    sop: Sop,
}

impl Context {
    fn objects(
        &self,
        command: Command,
        command_type: CommandType,
        objects: &[u32],
        notes: &mut Notes,
    ) -> Vec<Vdo> {
        use Command::Standard;
        use CommandType::{Ack, Request};
        use StandardCommand::{
            Attention, DiscoverIdentity, DiscoverModes, DiscoverSvids, EnterMode,
        };

        let mut each = |decode: fn(&Self, u32, &mut Notes) -> Vdo| -> Vec<Vdo> {
            objects.iter().map(|o| decode(self, *o, notes)).collect()
        };
        match (command, command_type, self.svid) {
            (Standard(DiscoverIdentity), Ack, PD_SID) => self.identity(objects, notes),
            (Standard(DiscoverSvids), Ack, PD_SID) => each(|_, o, _| {
                let b = Bits(o);
                Vdo::Svids {
                    svids: [Id(b.half(31, 16)), Id(b.half(15, 0))],
                }
            }),
            (Standard(DiscoverModes), Ack, _) => each(Self::mode),
            (Standard(EnterMode), Request, THUNDERBOLT_VID) => {
                first_only(objects, |o| Vdo::TbtEnter(TbtEnter::decode(o, notes)))
            }
            (Standard(Attention), Request, DISPLAYPORT_SID)
            | (Command::DpStatusUpdate, Request | Ack, _) => {
                first_only(objects, |o| Vdo::DpStatus(DpStatus::decode(o, notes)))
            }
            (Command::DpConfigure, Request, _) => {
                first_only(objects, |o| Vdo::DpConfig(DpConfig::decode(o, notes)))
            }
            (Standard(EnterMode | Attention) | Command::SvidSpecific(_), ..) => {
                each(|c, o, _| raw(o, format!("defined by the owner of SVID {}", Id(c.svid))))
            }
            _ => each(|_, o, _| raw(o, "this command has no object here")),
        }
    }

    /// One mode of Discover Modes.
    fn mode(&self, object: u32, notes: &mut Notes) -> Vdo {
        match (self.svid, self.sop.is_cable()) {
            (DISPLAYPORT_SID, _) => Vdo::DpCapabilities(DpCapabilities::decode(object, notes)),
            (THUNDERBOLT_VID, true) => Vdo::TbtCable(TbtCable::decode(object, notes)),
            (THUNDERBOLT_VID, false) => Vdo::TbtDevice(TbtDevice::decode(object, notes)),
            (svid, _) => raw(object, format!("a mode of SVID {}", Id(svid))),
        }
    }

    /// The objects of a Discover Identity answer: three that are always there, then those of the product type.
    fn identity(&self, objects: &[u32], notes: &mut Notes) -> Vec<Vdo> {
        let Some((&id, rest)) = objects.split_first() else {
            return Vec::new();
        };
        let id = IdHeader::decode(id, self.sop, self.version, notes);
        let kinds = self.product_objects(id.product);
        let mut decoded = vec![Vdo::IdHeader(id)];
        for (index, &object) in rest.iter().enumerate() {
            decoded.push(match index {
                0 => Vdo::CertStat {
                    xid: RawObject(object),
                },
                1 => {
                    let b = Bits(object);
                    Vdo::Product {
                        product_id: Id(b.half(31, 16)),
                        device_version: Id(b.half(15, 0)),
                    }
                }
                _ => match kinds.get(index - 2) {
                    Some(kind) => kind.decode(object, notes),
                    None => raw(object, "the product type has no such object"),
                },
            });
        }
        decoded
    }

    /// The objects after Product, by product type (Figure 6.17 and Tables 6.34 to 6.36).
    fn product_objects(&self, product: Product) -> &'static [ProductObject] {
        use ProductObject as P;
        let version_1 = self.version == VdmVersion::V1_0;
        match product {
            Product::Port {
                device_product,
                host_product,
                ..
            } => {
                let device = matches!(device_product, UfpProduct::Hub | UfpProduct::Peripheral);
                let host = matches!(
                    host_product,
                    DfpProduct::Hub | DfpProduct::Host | DfpProduct::PowerBrick
                );
                match (device, host) {
                    (true, true) => &[P::Ufp, P::Padding, P::Dfp],
                    (true, false) => &[P::Ufp],
                    (false, true) => &[P::Dfp],
                    (false, false) => &[],
                }
            }
            Product::LegacyPort {
                device_product: LegacyProduct::AlternateModeAdapter,
            } => &[P::AlternateModeAdapter],
            Product::LegacyPort { .. } => &[],
            // version 1.0 has one layout for both kinds of cable
            Product::Cable { cable_product } => match (cable_product, version_1) {
                (CableProduct::Passive | CableProduct::Active, true) => &[P::LegacyCable],
                (CableProduct::Passive, false) => &[P::PassiveCable],
                (CableProduct::Active, false) => &[P::ActiveCable1, P::ActiveCable2],
                (CableProduct::VconnPowered, false) => &[P::VconnPoweredDevice],
                _ => &[],
            },
        }
    }
}

/// Decodes the one object that a command has; more are kept raw.
fn first_only(objects: &[u32], decode: impl FnOnce(u32) -> Vdo) -> Vec<Vdo> {
    let Some((&first, rest)) = objects.split_first() else {
        return Vec::new();
    };
    std::iter::once(decode(first))
        .chain(rest.iter().map(|&o| raw(o, "this command has one object")))
        .collect()
}

/// An object of a product type.
#[derive(Clone, Copy)]
enum ProductObject {
    Ufp,
    Padding,
    Dfp,
    PassiveCable,
    ActiveCable1,
    ActiveCable2,
    LegacyCable,
    AlternateModeAdapter,
    VconnPoweredDevice,
}

impl ProductObject {
    fn decode(self, object: u32, notes: &mut Notes) -> Vdo {
        let port_version = Bits(object).field(31, 29);
        // only the layout of the version in USB PD R3.2 V1.1 is known
        let other_version = match self {
            ProductObject::Ufp => (port_version != UfpVdo::VERSION).then_some(port_version),
            ProductObject::Dfp => (port_version != DfpVdo::VERSION).then_some(port_version),
            ProductObject::PassiveCable | ProductObject::VconnPoweredDevice => {
                Some(cable_version(object)).filter(|version| *version != 0)
            }
            ProductObject::ActiveCable1 => Some(cable_version(object))
                .filter(|version| !ActiveCable1::VERSIONS.contains(version)),
            _ => None,
        };
        if let Some(code) = other_version {
            return raw(object, format!("version code {code} has no known layout"));
        }
        match self {
            ProductObject::Ufp => Vdo::Ufp(UfpVdo::decode(object, notes)),
            ProductObject::Padding if object == 0 => Vdo::Padding,
            ProductObject::Padding => raw(object, "padding is not zero"),
            ProductObject::Dfp => Vdo::Dfp(DfpVdo::decode(object, notes)),
            ProductObject::PassiveCable => Vdo::PassiveCable(PassiveCable::decode(object, notes)),
            ProductObject::ActiveCable1 => Vdo::ActiveCable1(ActiveCable1::decode(object, notes)),
            ProductObject::ActiveCable2 => Vdo::ActiveCable2(ActiveCable2::decode(object, notes)),
            ProductObject::LegacyCable => Vdo::LegacyCable(LegacyCable::decode(object, notes)),
            ProductObject::AlternateModeAdapter => {
                Vdo::AlternateModeAdapter(AlternateModeAdapter::decode(object, notes))
            }
            ProductObject::VconnPoweredDevice => {
                Vdo::VconnPoweredDevice(VconnPoweredDevice::decode(object, notes))
            }
        }
    }
}
