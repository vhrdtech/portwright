//! The message header and the extended message header of USB PD (USB PD R3.2 V1.1 Tables 6.1, 6.3, 6.5, 6.6, 6.53).

use std::fmt;

use serde::Serialize;

use super::bits::{Bits, Notes, coded};

/// Which start of packet a message came with: who it is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
pub enum Sop {
    /// SOP: between the two ports.
    #[serde(rename = "sop")]
    Sop,
    /// SOP': the cable plug at the near end, or the only one.
    #[serde(rename = "sop1")]
    SopPrime,
    /// SOP'': the cable plug at the far end.
    #[serde(rename = "sop2")]
    SopDoublePrime,
    /// SOP'_Debug.
    #[serde(rename = "sop1_debug")]
    SopPrimeDebug,
    /// SOP''_Debug.
    #[serde(rename = "sop2_debug")]
    SopDoublePrimeDebug,
    /// One that this version doesn't know, from a newer firmware.
    #[serde(rename = "unknown")]
    Unknown,
}

impl Sop {
    /// A cable plug or VPD is at one end of the conversation.
    pub(super) fn is_cable(self) -> bool {
        matches!(self, Sop::SopPrime | Sop::SopDoublePrime)
    }
}

impl fmt::Display for Sop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Sop::Sop => "SOP",
            Sop::SopPrime => "SOP'",
            Sop::SopDoublePrime => "SOP''",
            Sop::SopPrimeDebug => "SOP'_Debug",
            Sop::SopDoublePrimeDebug => "SOP''_Debug",
            Sop::Unknown => "SOP?",
        })
    }
}

coded! {
    /// Control messages (Table 6.5).
    ControlType {
        GoodCrc = 0x01, "good_crc", "GoodCRC";
        GotoMin = 0x02, "goto_min", "GotoMin";
        Accept = 0x03, "accept", "Accept";
        Reject = 0x04, "reject", "Reject";
        Ping = 0x05, "ping", "Ping";
        PsRdy = 0x06, "ps_rdy", "PS_RDY";
        GetSourceCap = 0x07, "get_source_cap", "Get_Source_Cap";
        GetSinkCap = 0x08, "get_sink_cap", "Get_Sink_Cap";
        DrSwap = 0x09, "dr_swap", "DR_Swap";
        PrSwap = 0x0A, "pr_swap", "PR_Swap";
        VconnSwap = 0x0B, "vconn_swap", "VCONN_Swap";
        Wait = 0x0C, "wait", "Wait";
        SoftReset = 0x0D, "soft_reset", "Soft_Reset";
        DataReset = 0x0E, "data_reset", "Data_Reset";
        DataResetComplete = 0x0F, "data_reset_complete", "Data_Reset_Complete";
        NotSupported = 0x10, "not_supported", "Not_Supported";
        GetSourceCapExtended = 0x11, "get_source_cap_extended", "Get_Source_Cap_Extended";
        GetStatus = 0x12, "get_status", "Get_Status";
        FrSwap = 0x13, "fr_swap", "FR_Swap";
        GetPpsStatus = 0x14, "get_pps_status", "Get_PPS_Status";
        GetCountryCodes = 0x15, "get_country_codes", "Get_Country_Codes";
        GetSinkCapExtended = 0x16, "get_sink_cap_extended", "Get_Sink_Cap_Extended";
        GetSourceInfo = 0x17, "get_source_info", "Get_Source_Info";
        GetRevision = 0x18, "get_revision", "Get_Revision";
    }
}

coded! {
    /// Data messages (Table 6.6).
    DataType {
        SourceCapabilities = 0x01, "source_capabilities", "Source_Capabilities";
        Request = 0x02, "request", "Request";
        Bist = 0x03, "bist", "BIST";
        SinkCapabilities = 0x04, "sink_capabilities", "Sink_Capabilities";
        BatteryStatus = 0x05, "battery_status", "Battery_Status";
        Alert = 0x06, "alert", "Alert";
        GetCountryInfo = 0x07, "get_country_info", "Get_Country_Info";
        EnterUsb = 0x08, "enter_usb", "Enter_USB";
        EprRequest = 0x09, "epr_request", "EPR_Request";
        EprMode = 0x0A, "epr_mode", "EPR_Mode";
        SourceInfo = 0x0B, "source_info", "Source_Info";
        Revision = 0x0C, "revision", "Revision";
        VendorDefined = 0x0F, "vendor_defined", "Vendor_Defined";
    }
}

coded! {
    /// Extended messages (Table 6.53).
    ExtendedType {
        SourceCapabilitiesExtended = 0x01, "source_capabilities_extended", "Source_Capabilities_Extended";
        Status = 0x02, "status", "Status";
        GetBatteryCap = 0x03, "get_battery_cap", "Get_Battery_Cap";
        GetBatteryStatus = 0x04, "get_battery_status", "Get_Battery_Status";
        BatteryCapabilities = 0x05, "battery_capabilities", "Battery_Capabilities";
        GetManufacturerInfo = 0x06, "get_manufacturer_info", "Get_Manufacturer_Info";
        ManufacturerInfo = 0x07, "manufacturer_info", "Manufacturer_Info";
        SecurityRequest = 0x08, "security_request", "Security_Request";
        SecurityResponse = 0x09, "security_response", "Security_Response";
        FirmwareUpdateRequest = 0x0A, "firmware_update_request", "Firmware_Update_Request";
        FirmwareUpdateResponse = 0x0B, "firmware_update_response", "Firmware_Update_Response";
        PpsStatus = 0x0C, "pps_status", "PPS_Status";
        CountryInfo = 0x0D, "country_info", "Country_Info";
        CountryCodes = 0x0E, "country_codes", "Country_Codes";
        SinkCapabilitiesExtended = 0x0F, "sink_capabilities_extended", "Sink_Capabilities_Extended";
        ExtendedControl = 0x10, "extended_control", "Extended_Control";
        EprSourceCapabilities = 0x11, "epr_source_capabilities", "EPR_Source_Capabilities";
        EprSinkCapabilities = 0x12, "epr_sink_capabilities", "EPR_Sink_Capabilities";
        VendorDefinedExtended = 0x1E, "vendor_defined_extended", "Vendor_Defined_Extended";
    }
}

/// What a message is, from the header alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum MessageType {
    /// No data objects.
    Control(ControlType),
    /// 1 to 7 data objects.
    Data(DataType),
    /// An extended header, then up to 260 bytes.
    Extended(ExtendedType),
}

impl MessageType {
    /// The code of a type that the specification reserves.
    pub(super) fn reserved_code(self) -> Option<u8> {
        match self {
            MessageType::Control(ControlType::Reserved(code))
            | MessageType::Data(DataType::Reserved(code))
            | MessageType::Extended(ExtendedType::Reserved(code)) => Some(code),
            _ => None,
        }
    }
}

impl fmt::Display for MessageType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MessageType::Control(ControlType::Reserved(code)) => {
                write!(f, "reserved control message {code:#04x}")
            }
            MessageType::Data(DataType::Reserved(code)) => {
                write!(f, "reserved data message {code:#04x}")
            }
            MessageType::Extended(ExtendedType::Reserved(code)) => {
                write!(f, "reserved extended message {code:#04x}")
            }
            MessageType::Control(t) => write!(f, "{t}"),
            MessageType::Data(t) => write!(f, "{t}"),
            MessageType::Extended(t) => write!(f, "{t}"),
        }
    }
}

coded! {
    /// The specification revision of the sender (Table 6.1).
    Revision {
        R1 = 0, "1.0", "PD 1.0";
        R2 = 1, "2.0", "PD 2.0";
        R3 = 2, "3.x", "PD 3.x";
    }
}

/// Who sent a message, as its header says.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Sender {
    /// A port that supplies VBUS, and is the USB host side.
    SourceDfp,
    /// A port that supplies VBUS, and is the USB device side.
    SourceUfp,
    /// A port that takes VBUS, and is the USB host side.
    SinkDfp,
    /// A port that takes VBUS, and is the USB device side.
    SinkUfp,
    /// A port, to a cable plug: these messages don't say its roles.
    Port,
    /// A cable plug or a VCONN-powered device.
    CablePlug,
}

impl fmt::Display for Sender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Sender::SourceDfp => "source DFP",
            Sender::SourceUfp => "source UFP",
            Sender::SinkDfp => "sink DFP",
            Sender::SinkUfp => "sink UFP",
            Sender::Port => "port",
            Sender::CablePlug => "cable plug",
        })
    }
}

/// The message header (Table 6.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Header {
    /// What the message is.
    #[serde(rename = "type")]
    pub message_type: MessageType,
    /// The sender's count of messages, 0 to 7; a retry and its GoodCRC have the same one.
    pub message_id: u8,
    /// Number of data objects, 0 to 7.
    pub data_objects: u8,
    /// The sender's specification revision.
    pub revision: Revision,
    /// Who sent it.
    pub sender: Sender,
}

impl Header {
    pub(super) fn decode(raw: u16, sop: Sop, notes: &mut Notes) -> Self {
        let b = Bits(u32::from(raw));
        let code = b.small(4, 0);
        let data_objects = b.small(14, 12);
        let sender = if sop.is_cable() {
            notes.reserved("header", b.0, 1 << 5);
            if b.flag(8) {
                Sender::CablePlug
            } else {
                Sender::Port
            }
        } else {
            match (b.flag(8), b.flag(5)) {
                (true, true) => Sender::SourceDfp,
                (true, false) => Sender::SourceUfp,
                (false, true) => Sender::SinkDfp,
                (false, false) => Sender::SinkUfp,
            }
        };
        Header {
            message_type: if b.flag(15) {
                MessageType::Extended(ExtendedType::from_code(code))
            } else if data_objects == 0 {
                MessageType::Control(ControlType::from_code(code))
            } else {
                MessageType::Data(DataType::from_code(code))
            },
            message_id: b.small(11, 9),
            data_objects,
            revision: Revision::from_code(b.small(7, 6)),
            sender,
        }
    }
}

/// The extended message header (Table 6.3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ExtendedHeader {
    /// The message comes in chunks of at most 26 bytes.
    pub chunked: bool,
    /// Which chunk this is, or which one is asked for.
    pub chunk_number: u8,
    /// This message asks for a chunk, and carries none.
    pub request_chunk: bool,
    /// Length of the whole data block, over all chunks; 0 in a request for a chunk.
    pub data_bytes: u16,
}

impl ExtendedHeader {
    pub(super) fn decode(raw: u16, notes: &mut Notes) -> Self {
        let b = Bits(u32::from(raw));
        notes.reserved("extended header", b.0, 1 << 9);
        ExtendedHeader {
            chunked: b.flag(15),
            chunk_number: b.small(14, 11),
            request_chunk: b.flag(10),
            data_bytes: b.half(8, 0),
        }
    }
}
