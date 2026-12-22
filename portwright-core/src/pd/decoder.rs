//! The decoder: a message from its bytes, with the state that some messages need (the source's capabilities for a
//! request, the chunks before for a chunk).

use std::collections::HashMap;

use serde::Serialize;

use super::bits::{Bits, HexBytes, Id, Notes};
use super::data::{
    Alert, BatteryStatus, BistMode, EnterUsb, EprMode, SourceInfo, SpecVersion, country_object,
};
use super::extended::{
    BatteryCapabilities, CableStatus, CountryInfo, ExtendedControlType, ManufacturerInfo,
    ManufacturerTarget, PortStatus, PpsStatus, SinkCapabilitiesExtended,
    SourceCapabilitiesExtended, block, country_codes,
};
use super::header::{
    ControlType, DataType, ExtendedHeader, ExtendedType, Header, MessageType, Revision, Sop,
};
use super::power::{PowerObject, PowerRequest, Side, requested_position};
use super::vdm::{Vdm, unstructured_header};

/// Longest data block of an extended message (MaxExtendedMsgLen, Table 6.84).
const BLOCK_BYTES_MAX: usize = 260;
/// Data bytes of one chunk (MaxExtendedMsgChunkLen, Table 6.84).
const CHUNK_BYTES: usize = 26;
/// Objects of an EPR capabilities message (6.5.15).
const EPR_OBJECTS_MAX: usize = 11;
/// Objects of SPR capabilities, whose positions an EPR capabilities message fills up with zeros (6.5.15.1).
const SPR_OBJECTS_MAX: usize = 7;

/// Why a message, or the part of it after its header, is not decoded.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum Undecoded {
    /// The specification has no use for the start of packet, or this version doesn't know it.
    #[error("the use of this start of packet is not defined")]
    UndefinedSop,
    /// The bytes don't fit what the header says.
    #[error("{have} bytes, the header says {need}")]
    Length {
        /// Bytes of the message.
        have: usize,
        /// Bytes by its header.
        need: usize,
    },
    /// The specification revision field has the reserved code.
    #[error("reserved specification revision")]
    ReservedRevision,
    /// The message type is reserved, or from a newer revision.
    #[error("reserved message type {code:#04x}")]
    ReservedType {
        /// Its code.
        code: u8,
    },
    /// The message type has another number of data objects.
    #[error("{have} data objects, this message has {need}")]
    ObjectCount {
        /// Data objects of the message.
        have: usize,
        /// Data objects by the specification.
        need: usize,
    },
    /// The data block is too short for its message type.
    #[error("a data block of {have} bytes, this message has {need}")]
    BlockTooShort {
        /// Bytes of the data block.
        have: usize,
        /// Bytes by the specification.
        need: usize,
    },
    /// The data block is no list of 1 to 11 objects.
    #[error("a data block of {have} bytes is no list of 1 to 11 objects")]
    ObjectList {
        /// Bytes of the data block.
        have: usize,
    },
    /// A field that says how to read the rest has a reserved value.
    #[error("reserved {field} {value:#x}")]
    ReservedValue {
        /// The field.
        field: &'static str,
        /// Its value.
        value: u32,
    },
    /// A chunk without the ones before it, or past the end of its data block.
    #[error("chunk {number} does not follow the chunks before it")]
    UnexpectedChunk {
        /// Its number.
        number: u8,
    },
    /// The kind of supply says how to read a request, and the source's capabilities were not logged.
    #[error("the source's capabilities are not in the log, so the kind of supply is unknown")]
    NoCapabilities,
    /// The request names a position with no supply.
    #[error("no supply at position {position}")]
    NoSuchSupply {
        /// The position.
        position: u8,
    },
}

impl Serialize for Undecoded {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// Which way a message went, seen from the port that logged it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Direction {
    /// Received.
    Rx,
    /// Sent.
    Tx,
}

impl Direction {
    fn opposite(self) -> Self {
        match self {
            Direction::Rx => Direction::Tx,
            Direction::Tx => Direction::Rx,
        }
    }
}

/// One message as a port logged it.
#[derive(Clone, Copy, Debug)]
pub struct Packet<'a> {
    /// Which way it went.
    pub direction: Direction,
    /// Who it is for.
    pub sop: Sop,
    /// It got through: one that didn't is decoded, but later messages don't build on it.
    pub delivered: bool,
    /// Header and data, without CRC, as on the wire.
    pub bytes: &'a [u8],
}

/// What a message carries after its headers.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum Body {
    /// Source_Capabilities, Sink_Capabilities, EPR_Source_Capabilities, EPR_Sink_Capabilities.
    Capabilities {
        /// The supplies, the first at position 1.
        objects: Vec<PowerObject>,
    },
    /// Request, EPR_Request.
    Request(PowerRequest),
    /// BIST.
    Bist {
        /// The test.
        bist: BistMode,
    },
    /// Battery_Status.
    BatteryStatus(BatteryStatus),
    /// Alert.
    Alert(Alert),
    /// Get_Country_Info.
    Country {
        /// The country asked about.
        country: String,
    },
    /// Enter_USB.
    EnterUsb(EnterUsb),
    /// EPR_Mode.
    EprMode(EprMode),
    /// Source_Info.
    SourceInfo(SourceInfo),
    /// Revision.
    Revision(SpecVersion),
    /// Vendor_Defined.
    Vdm(Vdm),
    /// Source_Capabilities_Extended.
    SourceCapabilitiesExtended(SourceCapabilitiesExtended),
    /// Sink_Capabilities_Extended.
    SinkCapabilitiesExtended(SinkCapabilitiesExtended),
    /// Status of a port.
    Status(PortStatus),
    /// Status of a cable plug.
    CableStatus(CableStatus),
    /// Get_Battery_Cap, Get_Battery_Status.
    BatteryReference {
        /// Which battery: 0 to 3 are fixed ones, 4 to 7 hot-swappable ones.
        battery: u8,
    },
    /// Battery_Capabilities.
    BatteryCapabilities(BatteryCapabilities),
    /// Get_Manufacturer_Info.
    GetManufacturerInfo {
        /// Whose.
        target: ManufacturerTarget,
        /// Which battery, when `target` is one.
        reference: u8,
    },
    /// Manufacturer_Info.
    ManufacturerInfo(ManufacturerInfo),
    /// PPS_Status.
    PpsStatus(PpsStatus),
    /// Country_Info.
    CountryInfo(CountryInfo),
    /// Country_Codes.
    CountryCodes {
        /// The countries.
        countries: Vec<String>,
    },
    /// Extended_Control.
    ExtendedControl {
        /// The message.
        control: ExtendedControlType,
        /// Its data byte, 0 when not used.
        data: u8,
    },
    /// Vendor_Defined_Extended.
    VendorDefinedExtended {
        /// The owner: a vendor id or a standard id.
        svid: Id,
        /// Bits 14 to 0 of the header, the owner's.
        vendor_bits: u16,
        /// The data after the header.
        data: HexBytes,
    },
    /// Security and firmware update messages, whose data other specifications define.
    Opaque {
        /// The data block.
        data: HexBytes,
    },
    /// A chunk with more to come.
    Chunk {
        /// Bytes of the data block so far.
        received_bytes: usize,
        /// Bytes of the whole data block.
        total_bytes: usize,
    },
    /// A request for a chunk.
    ChunkRequest {
        /// Its number.
        requested_chunk: u8,
    },
}

impl Body {
    /// The text, a line per object.
    pub fn lines(&self) -> Vec<String> {
        match self {
            Body::Capabilities { objects } => (1..)
                .zip(objects)
                .map(|(position, object): (usize, _)| format!("{position}: {object}"))
                .collect(),
            Body::Request(v) => vec![v.to_string()],
            Body::Bist { bist } => vec![bist.to_string()],
            Body::BatteryStatus(v) => vec![v.to_string()],
            Body::Alert(v) => vec![v.to_string()],
            Body::Country { country } => vec![format!("country {country}")],
            Body::EnterUsb(v) => vec![v.to_string()],
            Body::EprMode(v) => vec![v.to_string()],
            Body::SourceInfo(v) => vec![v.to_string()],
            Body::Revision(v) => vec![v.to_string()],
            Body::Vdm(v) => v.lines(),
            Body::SourceCapabilitiesExtended(v) => v.lines(),
            Body::SinkCapabilitiesExtended(v) => v.lines(),
            Body::Status(v) => vec![v.to_string()],
            Body::CableStatus(v) => vec![v.to_string()],
            Body::BatteryReference { battery } => vec![format!("battery {battery}")],
            Body::BatteryCapabilities(v) => vec![v.to_string()],
            Body::GetManufacturerInfo {
                target: ManufacturerTarget::Battery,
                reference,
            } => vec![format!("of battery {reference}")],
            Body::GetManufacturerInfo { target, .. } => vec![format!("of {target}")],
            Body::ManufacturerInfo(v) => vec![v.to_string()],
            Body::PpsStatus(v) => vec![v.to_string()],
            Body::CountryInfo(v) => vec![format!("country {}, data {}", v.country, v.data)],
            Body::CountryCodes { countries } => vec![format!("countries {}", countries.join(" "))],
            Body::ExtendedControl { control, data: 0 } => vec![control.to_string()],
            Body::ExtendedControl { control, data } => {
                vec![format!("{control}, data {data:#04x}")]
            }
            Body::VendorDefinedExtended {
                svid,
                vendor_bits,
                data,
            } => vec![format!(
                "SVID {svid}, vendor bits {vendor_bits:#06x}, data {data}"
            )],
            Body::Opaque { data } => vec![format!("{} bytes: {data}", data.0.len())],
            Body::Chunk {
                received_bytes,
                total_bytes,
            } => vec![format!("{received_bytes} of {total_bytes} bytes so far")],
            Body::ChunkRequest { requested_chunk } => {
                vec![format!("asks for chunk {requested_chunk}")]
            }
        }
    }
}

/// A decoded message. What is not decoded has its reason in `undecoded`.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Message {
    /// The header; `None` when there is none to read.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub header: Option<Header>,
    /// The second header of an extended message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extended_header: Option<ExtendedHeader>,
    /// The rest; a control message has none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub body: Option<Body>,
    /// Why the message is not decoded, or only up to its headers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub undecoded: Option<Undecoded>,
    /// What is odd about it, such as reserved bits that are set.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
}

impl Message {
    /// The message's name in the specification.
    pub fn name(&self) -> String {
        match &self.header {
            Some(header) => header.message_type.to_string(),
            None => "undecoded".into(),
        }
    }

    /// The text below the name: the body's lines, why it is not decoded, what is odd.
    pub fn lines(&self) -> Vec<String> {
        let mut lines = self.body.as_ref().map(Body::lines).unwrap_or_default();
        lines.extend(
            self.undecoded
                .iter()
                .map(|reason| format!("not decoded: {reason}")),
        );
        lines.extend(self.notes.iter().map(|note| format!("note: {note}")));
        lines
    }
}

/// The part of a chunked data block that has come.
#[derive(Clone, Debug)]
struct Chunks {
    kind: ExtendedType,
    total: usize,
    /// Number of the chunk that comes next.
    next: u8,
    data: Vec<u8>,
}

/// Decodes the messages of one port, in the order of its log.
#[derive(Clone, Debug, Default)]
pub struct Decoder {
    /// The last Source_Capabilities of each side: what a request of the other side is about.
    source_capabilities: HashMap<Direction, Vec<PowerObject>>,
    chunks: HashMap<(Direction, Sop), Chunks>,
}

impl Decoder {
    /// A decoder that has seen no message.
    pub fn new() -> Self {
        Self::default()
    }

    /// Forgets the messages before: on an attach, a detach and a hard reset.
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Decodes one message. Never fails: what can't be decoded is said in [`Message::undecoded`].
    pub fn decode(&mut self, packet: &Packet<'_>) -> Message {
        let mut message = Message::default();
        let mut notes = Notes::default();
        match self.read(packet, &mut message, &mut notes) {
            Ok(body) => message.body = body,
            Err(reason) => message.undecoded = Some(reason),
        }
        message.notes = notes.0;
        message
    }

    /// Fills in the headers of `message` as far as they can be read, and gives its body.
    fn read(
        &mut self,
        packet: &Packet<'_>,
        message: &mut Message,
        notes: &mut Notes,
    ) -> Result<Option<Body>, Undecoded> {
        if !matches!(
            packet.sop,
            Sop::Sop | Sop::SopPrime | Sop::SopDoublePrime
        ) {
            return Err(Undecoded::UndefinedSop);
        }
        let have = packet.bytes.len();
        let Some((raw, rest)) = packet.bytes.split_first_chunk::<2>() else {
            return Err(Undecoded::Length { have, need: 2 });
        };
        let header = Header::decode(u16::from_le_bytes(*raw), packet.sop, notes);
        message.header = Some(header);
        if let Revision::Reserved(_) = header.revision {
            return Err(Undecoded::ReservedRevision);
        }
        if let Some(code) = header.message_type.reserved_code() {
            return Err(Undecoded::ReservedType { code });
        }
        // the header counts the objects of all but unchunked extended messages
        let need = 2 + 4 * usize::from(header.data_objects);
        let counted = if have == need {
            Ok(())
        } else {
            Err(Undecoded::Length { have, need })
        };
        match header.message_type {
            MessageType::Control(kind) => {
                counted?;
                if kind == ControlType::SoftReset && packet.delivered {
                    self.chunks.clear();
                }
                Ok(None)
            }
            MessageType::Data(kind) => {
                counted?;
                self.data(kind, &objects(rest), packet, notes).map(Some)
            }
            MessageType::Extended(kind) => {
                let Some((raw, data)) = rest.split_first_chunk::<2>() else {
                    return Err(Undecoded::Length { have, need: 4 });
                };
                let extended = ExtendedHeader::decode(u16::from_le_bytes(*raw), notes);
                message.extended_header = Some(extended);
                if usize::from(extended.data_bytes) > BLOCK_BYTES_MAX {
                    return Err(Undecoded::ReservedValue {
                        field: "data size",
                        value: u32::from(extended.data_bytes),
                    });
                }
                if extended.chunked {
                    counted?;
                    self.chunk(kind, extended, data, packet, notes).map(Some)
                } else {
                    let data = unchunked(extended, data, notes)?;
                    extended_body(kind, data, packet.sop, notes).map(Some)
                }
            }
        }
    }

    fn data(
        &mut self,
        kind: DataType,
        objects: &[u32],
        packet: &Packet<'_>,
        notes: &mut Notes,
    ) -> Result<Body, Undecoded> {
        Ok(match kind {
            DataType::SourceCapabilities => {
                let supplies = capabilities(objects, Side::Source, notes);
                if packet.delivered {
                    self.source_capabilities
                        .insert(packet.direction, supplies.clone());
                }
                Body::Capabilities { objects: supplies }
            }
            DataType::SinkCapabilities => Body::Capabilities {
                objects: capabilities(objects, Side::Sink, notes),
            },
            DataType::Request => {
                let raw = only(objects)?;
                let supplies = self
                    .source_capabilities
                    .get(&packet.direction.opposite())
                    .ok_or(Undecoded::NoCapabilities)?;
                let position = requested_position(raw);
                let supply = usize::from(position)
                    .checked_sub(1)
                    .and_then(|index| supplies.get(index))
                    .ok_or(Undecoded::NoSuchSupply { position })?;
                Body::Request(PowerRequest::decode(raw, *supply, notes)?)
            }
            DataType::EprRequest => {
                let &[raw, supply] = objects else {
                    return Err(Undecoded::ObjectCount {
                        have: objects.len(),
                        need: 2,
                    });
                };
                // the message brings a copy of the supply it is about (6.4.9)
                let position = requested_position(raw);
                let index = usize::from(position);
                if supply == 0 || !(1..=EPR_OBJECTS_MAX).contains(&index) {
                    return Err(Undecoded::NoSuchSupply { position });
                }
                let supply = PowerObject::decode(supply, Side::Source, index, notes);
                Body::Request(PowerRequest::decode(raw, supply, notes)?)
            }
            DataType::Bist => Body::Bist {
                bist: bist(objects, notes)?,
            },
            DataType::BatteryStatus => {
                Body::BatteryStatus(BatteryStatus::decode(only(objects)?, notes))
            }
            DataType::Alert => Body::Alert(Alert::decode(only(objects)?, notes)),
            DataType::GetCountryInfo => Body::Country {
                country: country_object(only(objects)?, notes),
            },
            DataType::EnterUsb => Body::EnterUsb(EnterUsb::decode(only(objects)?, notes)),
            DataType::EprMode => {
                let mode = EprMode::decode(only(objects)?, notes);
                Body::EprMode(mode.map_err(|value| Undecoded::ReservedValue {
                    field: "EPR mode action",
                    value,
                })?)
            }
            DataType::SourceInfo => Body::SourceInfo(SourceInfo::decode(only(objects)?, notes)),
            DataType::Revision => Body::Revision(SpecVersion::decode(only(objects)?, notes)),
            DataType::VendorDefined => {
                let Some((header, objects)) = objects.split_first() else {
                    return Err(Undecoded::ObjectCount { have: 0, need: 1 });
                };
                Body::Vdm(Vdm::decode(*header, objects, packet.sop, notes)?)
            }
            DataType::Reserved(code) => return Err(Undecoded::ReservedType { code }),
        })
    }

    /// A chunk, or a request for one. The last chunk gives the body of the whole message.
    fn chunk(
        &mut self,
        kind: ExtendedType,
        extended: ExtendedHeader,
        data: &[u8],
        packet: &Packet<'_>,
        notes: &mut Notes,
    ) -> Result<Body, Undecoded> {
        let number = extended.chunk_number;
        if extended.request_chunk {
            return Ok(Body::ChunkRequest {
                requested_chunk: number,
            });
        }
        let total = usize::from(extended.data_bytes);
        let start = usize::from(number) * CHUNK_BYTES;
        if number > 0 && start >= total {
            return Err(Undecoded::UnexpectedChunk { number });
        }
        let part_bytes = (total - start).min(CHUNK_BYTES);
        // both headers and the data, filled up to whole objects after the first header
        let need = 2 + (2 + part_bytes).next_multiple_of(4);
        let have = packet.bytes.len();
        let (part, padding) = data
            .split_at_checked(part_bytes)
            .filter(|_| have == need)
            .ok_or(Undecoded::Length { have, need })?;
        if padding.iter().any(|b| *b != 0) {
            notes.0.push("the padding is not zero".into());
        }

        let key = (packet.direction, packet.sop);
        let chunks = if number == 0 {
            Chunks {
                kind,
                total,
                next: 1,
                data: part.to_vec(),
            }
        } else {
            let mut chunks = self
                .chunks
                .get(&key)
                .filter(|chunks| chunks.kind == kind && chunks.total == total)
                .cloned()
                .ok_or(Undecoded::UnexpectedChunk { number })?;
            if chunks.next == number {
                chunks.next += 1;
                chunks.data.extend_from_slice(part);
            } else if chunks.data.get(start..) == Some(part) {
                notes.0.push(format!("chunk {number} again"));
            } else {
                return Err(Undecoded::UnexpectedChunk { number });
            }
            chunks
        };
        let body = if chunks.data.len() == total {
            extended_body(kind, &chunks.data, packet.sop, notes)
        } else {
            Ok(Body::Chunk {
                received_bytes: chunks.data.len(),
                total_bytes: total,
            })
        };
        if packet.delivered {
            self.chunks.insert(key, chunks);
        }
        body
    }
}

/// The data objects of `bytes`, whose length is a multiple of 4.
fn objects(bytes: &[u8]) -> Vec<u32> {
    let (objects, _) = bytes.as_chunks::<4>();
    objects.iter().map(|o| u32::from_le_bytes(*o)).collect()
}

/// The object of a message that has exactly one.
fn only(objects: &[u32]) -> Result<u32, Undecoded> {
    match objects {
        [object] => Ok(*object),
        _ => Err(Undecoded::ObjectCount {
            have: objects.len(),
            need: 1,
        }),
    }
}

fn capabilities(objects: &[u32], side: Side, notes: &mut Notes) -> Vec<PowerObject> {
    (1..)
        .zip(objects)
        .map(|(position, raw)| PowerObject::decode(*raw, side, position, notes))
        .collect()
}

/// EPR capabilities: the SPR ones, zeros up to position 7, then the EPR ones (6.5.15.1).
fn epr_capabilities(data: &[u8], side: Side, notes: &mut Notes) -> Result<Body, Undecoded> {
    let count = data.len() / 4;
    if !data.len().is_multiple_of(4) || !(1..=EPR_OBJECTS_MAX).contains(&count) {
        return Err(Undecoded::ObjectList { have: data.len() });
    }
    let objects = (1..)
        .zip(objects(data))
        .map(|(position, raw)| match raw {
            0 if position <= SPR_OBJECTS_MAX => PowerObject::Unused,
            _ => PowerObject::decode(raw, side, position, notes),
        })
        .collect();
    Ok(Body::Capabilities { objects })
}

/// A BIST message has one object, a test frame has six more (6.4.3).
fn bist(objects: &[u32], notes: &mut Notes) -> Result<BistMode, Undecoded> {
    let mode = objects
        .first()
        .map(|object| BistMode::decode(*object, notes));
    match (mode, objects.len()) {
        (Some(mode), 1) | (Some(mode @ BistMode::TestData), 7) => Ok(mode),
        (_, have) => Err(Undecoded::ObjectCount { have, need: 1 }),
    }
}

/// The data block of an unchunked message: its length is in the extended header alone.
fn unchunked<'a>(
    extended: ExtendedHeader,
    data: &'a [u8],
    notes: &mut Notes,
) -> Result<&'a [u8], Undecoded> {
    let total = usize::from(extended.data_bytes);
    let length = Undecoded::Length {
        have: 4 + data.len(),
        need: 4 + total,
    };
    if extended.request_chunk || extended.chunk_number != 0 {
        notes
            .0
            .push("chunk fields are set in an unchunked message".into());
    }
    match data.split_at_checked(total) {
        Some((data, [])) => Ok(data),
        // the specification has no padding here; zeros up to a whole object are no doubt some
        Some((block, rest)) if rest.len() < 4 && rest.iter().all(|b| *b == 0) => {
            notes
                .0
                .push(format!(
                    "{} bytes of padding in an unchunked message",
                    rest.len()
                ));
            Ok(block)
        }
        _ => Err(length),
    }
}

/// The body of an extended message from its whole data block.
fn extended_body(
    kind: ExtendedType,
    data: &[u8],
    sop: Sop,
    notes: &mut Notes,
) -> Result<Body, Undecoded> {
    Ok(match kind {
        ExtendedType::SourceCapabilitiesExtended => {
            Body::SourceCapabilitiesExtended(SourceCapabilitiesExtended::decode(data, notes)?)
        }
        ExtendedType::Status if sop.is_cable() => {
            Body::CableStatus(CableStatus::decode(data, notes)?)
        }
        ExtendedType::Status => Body::Status(PortStatus::decode(data, notes)?),
        ExtendedType::GetBatteryCap | ExtendedType::GetBatteryStatus => {
            let [battery] = block::<1>(data, notes)?;
            if battery > 7 {
                notes.0.push(format!("battery reference {battery} is reserved"));
            }
            Body::BatteryReference { battery }
        }
        ExtendedType::BatteryCapabilities => {
            Body::BatteryCapabilities(BatteryCapabilities::decode(data, notes)?)
        }
        ExtendedType::GetManufacturerInfo => {
            let [target, reference] = block::<2>(data, notes)?;
            Body::GetManufacturerInfo {
                target: ManufacturerTarget::from_code(target),
                reference,
            }
        }
        ExtendedType::ManufacturerInfo => Body::ManufacturerInfo(ManufacturerInfo::decode(data)?),
        ExtendedType::SecurityRequest
        | ExtendedType::SecurityResponse
        | ExtendedType::FirmwareUpdateRequest
        | ExtendedType::FirmwareUpdateResponse => Body::Opaque {
            data: HexBytes(data.to_vec()),
        },
        ExtendedType::PpsStatus => Body::PpsStatus(PpsStatus::decode(data, notes)?),
        ExtendedType::CountryInfo => Body::CountryInfo(CountryInfo::decode(data, notes)?),
        ExtendedType::CountryCodes => Body::CountryCodes {
            countries: country_codes(data, notes)?,
        },
        ExtendedType::SinkCapabilitiesExtended => {
            Body::SinkCapabilitiesExtended(SinkCapabilitiesExtended::decode(data, notes)?)
        }
        ExtendedType::ExtendedControl => {
            let [control, data] = block::<2>(data, notes)?;
            Body::ExtendedControl {
                control: ExtendedControlType::from_code(control),
                data,
            }
        }
        ExtendedType::EprSourceCapabilities => epr_capabilities(data, Side::Source, notes)?,
        ExtendedType::EprSinkCapabilities => epr_capabilities(data, Side::Sink, notes)?,
        ExtendedType::VendorDefinedExtended => {
            let Some((header, data)) = data.split_first_chunk::<4>() else {
                return Err(Undecoded::BlockTooShort {
                    have: data.len(),
                    need: 4,
                });
            };
            let header = u32::from_le_bytes(*header);
            if Bits(header).flag(15) {
                return Err(Undecoded::ReservedValue {
                    field: "VDM type, which has to be unstructured here,",
                    value: 1,
                });
            }
            let (svid, vendor_bits) = unstructured_header(header);
            Body::VendorDefinedExtended {
                svid,
                vendor_bits,
                data: HexBytes(data.to_vec()),
            }
        }
        ExtendedType::Reserved(code) => return Err(Undecoded::ReservedType { code }),
    })
}
