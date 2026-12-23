//! Messages byte by byte, each with the table of USB PD R3.2 V1.1 that its bytes come from.

use serde_json::json;
use ww_si::{Ampere, Second};

use super::*;

/// The bytes of `text`, hex with spaces anywhere.
fn hex(text: &str) -> Vec<u8> {
    let digits: Vec<u32> = text
        .chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| c.to_digit(16).unwrap())
        .collect();
    assert!(digits.len().is_multiple_of(2), "{text}");
    digits.chunks(2).map(|d| (d[0] * 16 + d[1]) as u8).collect()
}

fn decode_as(decoder: &mut Decoder, direction: Direction, sop: Sop, bytes: &[u8]) -> Message {
    decoder.decode(&Packet {
        direction,
        sop,
        delivered: true,
        bytes,
    })
}

/// Decodes `text` with a new decoder, as received on SOP.
fn decode(text: &str) -> Message {
    decode_as(&mut Decoder::new(), Direction::Rx, Sop::Sop, &hex(text))
}

/// Checks name and text of a received SOP message.
#[track_caller]
fn check(text: &str, name: &str, lines: &[&str]) {
    let message = decode(text);
    assert_eq!(message.name(), name, "{text}");
    assert_eq!(message.lines(), lines, "{text}");
}

/// The text of a Vendor_Defined message of `objects`, the VDM header first.
fn vdm(sop: Sop, objects: &[u32]) -> Vec<String> {
    let header = 0x008F | (objects.len() as u16) << 12;
    let mut bytes = header.to_le_bytes().to_vec();
    bytes.extend(objects.iter().flat_map(|o| o.to_le_bytes()));
    let message = decode_as(&mut Decoder::new(), Direction::Rx, sop, &bytes);
    assert_eq!(message.name(), "Vendor_Defined");
    message.lines()
}

/// The bytes of an unchunked extended message (Tables 6.1 and 6.3).
fn unchunked(code: u8, data: &[u8]) -> Vec<u8> {
    let mut bytes = (0x8080 | u16::from(code)).to_le_bytes().to_vec();
    bytes.extend((data.len() as u16).to_le_bytes());
    bytes.extend(data);
    bytes
}

/// Source_Capabilities with a fixed, a PPS and an SPR AVS supply among others.
const SOURCE_CAPABILITIES: &str = "a161 2c910108 2cd10200 2cb10400 f4410600 6421a4c1 f4d107e0";

#[test]
fn builds_in_milli_units() {
    let PdSource::Source {
        max_current,
        sender_response,
    } = source(1.5, Some(100))
    else {
        panic!("not a source");
    };
    assert_eq!(max_current, Ampere::milli(1500));
    assert_eq!(sender_response, Some(Second::milli(100)));
    assert!(matches!(
        source(0.5, None),
        PdSource::Source {
            sender_response: None,
            ..
        }
    ));
}

/// Table 6.1: type, data role, revision, power role, message id and object count.
#[test]
fn the_header_names_its_sender() {
    let header = |text, sop| {
        decode_as(&mut Decoder::new(), Direction::Rx, sop, &hex(text))
            .header
            .unwrap()
    };
    let accept = header("a303", Sop::Sop);
    assert_eq!(
        accept.message_type,
        MessageType::Control(ControlType::Accept),
    );
    assert_eq!(accept.message_id, 1);
    assert_eq!(accept.data_objects, 0);
    assert_eq!(accept.revision, Revision::R3);
    assert_eq!(accept.sender, Sender::SourceDfp);
    assert_eq!(header("8100", Sop::Sop).sender, Sender::SinkUfp);
    assert_eq!(header("a100", Sop::Sop).sender, Sender::SinkDfp);
    assert_eq!(header("8101", Sop::Sop).sender, Sender::SourceUfp);
    assert_eq!(header("8100", Sop::SopPrime).sender, Sender::Port);
    assert_eq!(
        header("8101", Sop::SopDoublePrime).sender,
        Sender::CablePlug,
    );
}

/// Table 6.5, all codes.
#[test]
fn every_control_message_has_its_name() {
    let names = [
        "GoodCRC",
        "GotoMin",
        "Accept",
        "Reject",
        "Ping",
        "PS_RDY",
        "Get_Source_Cap",
        "Get_Sink_Cap",
        "DR_Swap",
        "PR_Swap",
        "VCONN_Swap",
        "Wait",
        "Soft_Reset",
        "Data_Reset",
        "Data_Reset_Complete",
        "Not_Supported",
        "Get_Source_Cap_Extended",
        "Get_Status",
        "FR_Swap",
        "Get_PPS_Status",
        "Get_Country_Codes",
        "Get_Sink_Cap_Extended",
        "Get_Source_Info",
        "Get_Revision",
    ];
    for (code, name) in (1u8..).zip(names) {
        let message = decode_as(
            &mut Decoder::new(),
            Direction::Tx,
            Sop::Sop,
            &[0x80 | code, 0],
        );
        assert_eq!(message.name(), name);
        assert_eq!(message.lines(), [""; 0], "{name}");
    }
    for code in [0u8].into_iter().chain(25..32) {
        let message = decode_as(
            &mut Decoder::new(),
            Direction::Tx,
            Sop::Sop,
            &[0x80 | code, 0],
        );
        assert_eq!(message.undecoded, Some(Undecoded::ReservedType { code }));
        assert_eq!(
            message.name(),
            format!("reserved control message {code:#04x}"),
        );
    }
}

/// Tables 6.9 (fixed), 6.13 (PPS) and 6.14 (SPR AVS).
#[test]
fn source_capabilities() {
    check(
        SOURCE_CAPABILITIES,
        "Source_Capabilities",
        &[
            "1: fixed 5 V, max 3 A, unconstrained power",
            "2: fixed 9 V, max 3 A",
            "3: fixed 15 V, max 3 A",
            "4: fixed 20 V, max 5 A",
            "5: PPS 3.3 V to 21 V, max 5 A",
            "6: SPR AVS max 5 A up to 15 V, max 5 A up to 20 V",
        ],
    );
}

/// Tables 6.17 (fixed), 6.19 (battery) and 6.18 (variable).
#[test]
fn sink_capabilities() {
    check(
        "8430 2c910134 b4900159 9690018f",
        "Sink_Capabilities",
        &[
            "1: fixed 5 V, 3 A, dual-role power, USB data, needs more than 5 V",
            "2: battery 5 V to 20 V, 45 W",
            "3: variable 5 V to 12 V, 1.5 A",
        ],
    );
}

/// Tables 6.23 (fixed), 6.24 (battery), 6.25 (PPS) and 6.26 (AVS): the kind of supply says how to read a request.
#[test]
fn a_request_is_read_by_the_supply_it_names() {
    let cases = [
        (
            "a111 32900100",
            "8210 2cc90017",
            "object 1 (fixed 5 V, max 0.5 A): 0.5 A, max 3 A, capability mismatch, USB data, \
             no USB suspend",
        ),
        (
            "a121 2c910108 b4900159",
            "8210 b4e00120",
            "object 2 (battery 5 V to 20 V, 45 W): 30 W, max 45 W",
        ),
        (
            SOURCE_CAPABILITIES,
            "8210 3c840350",
            "object 5 (PPS 3.3 V to 21 V, max 5 A): 9 V, 3 A",
        ),
        (
            SOURCE_CAPABILITIES,
            "8210 3cb00460",
            "object 6 (SPR AVS max 5 A up to 15 V, max 5 A up to 20 V): 15 V, 3 A",
        ),
    ];
    for (capabilities, request, text) in cases {
        let mut decoder = Decoder::new();
        decode_as(&mut decoder, Direction::Tx, Sop::Sop, &hex(capabilities));
        let message = decode_as(&mut decoder, Direction::Rx, Sop::Sop, &hex(request));
        assert_eq!(message.name(), "Request");
        assert_eq!(message.lines(), [text]);
    }
}

/// The capabilities have to come from the other side, to get through, and to be of this connection.
#[test]
fn a_request_without_its_capabilities_is_not_guessed() {
    let request = hex("8210 2cc90017");
    let capabilities = hex("a111 32900100");
    let unknown = Some(Undecoded::NoCapabilities);

    let mut decoder = Decoder::new();
    let read =
        |decoder: &mut Decoder| decode_as(decoder, Direction::Rx, Sop::Sop, &request).undecoded;
    assert_eq!(read(&mut decoder), unknown);
    decode_as(&mut decoder, Direction::Rx, Sop::Sop, &capabilities);
    assert_eq!(read(&mut decoder), unknown, "its own capabilities");
    decoder.decode(&Packet {
        direction: Direction::Tx,
        sop: Sop::Sop,
        delivered: false,
        bytes: &capabilities,
    });
    assert_eq!(
        read(&mut decoder),
        unknown,
        "capabilities that didn't get through",
    );
    decode_as(&mut decoder, Direction::Tx, Sop::Sop, &capabilities);
    assert_eq!(read(&mut decoder), None);
    decoder.reset();
    assert_eq!(read(&mut decoder), unknown, "after a reset");

    decode_as(&mut decoder, Direction::Tx, Sop::Sop, &capabilities);
    let second = decode_as(&mut decoder, Direction::Rx, Sop::Sop, &hex("8210 2cc90027"));
    assert_eq!(
        second.undecoded,
        Some(Undecoded::NoSuchSupply { position: 2 }),
    );
}

/// Tables 6.27, 6.46 to 6.52.
#[test]
fn data_messages_with_one_object() {
    check("a311 00000050", "BIST", &["Carrier Mode"]);
    check(
        "a371 00000080 55555555 55555555 55555555 55555555 55555555 55555555",
        "BIST",
        &["Test Data"],
    );
    check(
        "a511 0006f401",
        "Battery_Status",
        &["discharging, 50 Wh left"],
    );
    check(
        "a611 02000084",
        "Alert",
        &["over-current, power button pressed"],
    );
    check(
        "a611 00001102",
        "Alert",
        &["battery status change, batteries 0 4"],
    );
    check("a711 00004544", "Get_Country_Info", &["country DE"]);
    check(
        "a811 00e06720",
        "Enter_USB",
        &[
            "mode USB4, cable USB4 Gen3, passive, 5 A, PCIe tunneling, DisplayPort tunneling, \
             Thunderbolt 3, host present",
        ],
    );
    check("8a10 00008c01", "EPR_Mode", &["enter, sink needs 140 W"]);
    check(
        "aa11 00000104",
        "EPR_Mode",
        &["enter failed: cable not EPR capable"],
    );
    check(
        "ab11 64646480",
        "Source_Info",
        &["guaranteed capability port, max 100 W, present 100 W, reported 100 W"],
    );
    check(
        "ac11 00001132",
        "Revision",
        &["USB PD revision 3.2, version 1.1"],
    );
}

/// Table 6.26 with the copy of the supply that EPR_Request brings along (6.4.9): needs no capabilities.
#[test]
fn an_epr_request_brings_its_supply() {
    check(
        "8920 64c04890 8c9630d2",
        "EPR_Request",
        &["object 9 (EPR AVS 15 V to 28 V, 140 W): 28 V, 5 A, EPR capable"],
    );
    let zero = decode("8920 64c04890 00000000");
    assert_eq!(
        zero.undecoded,
        Some(Undecoded::NoSuchSupply { position: 9 }),
    );
}

/// Tables 6.29 (header), 6.33 (ID header), 6.37, 6.38 and 6.41 (passive cable), on SOP'.
#[test]
fn identity_of_a_passive_cable() {
    let message = decode_as(
        &mut Decoder::new(),
        Direction::Rx,
        Sop::SopPrime,
        &hex("8f51 41a800ff 34126018 a0860100 03020100 43260a12"),
    );
    assert_eq!(message.name(), "Vendor_Defined");
    assert_eq!(message.header.unwrap().sender, Sender::CablePlug);
    assert_eq!(
        message.lines(),
        [
            "Discover Identity ACK, SVID 0xff00, version 2.1",
            "ID Header: vendor 0x1234, passive cable",
            "Cert Stat: XID 0x000186a0",
            "Product: 0x0001, version 0x0203",
            "Passive Cable: VBUS 5 A, USB-C to USB-C, USB4 Gen3, max 50 V, EPR capable, \
             hardware 1, firmware 2, under 10 ns (~1 m), VCONN not required",
        ]
    );
}

/// Tables 6.39 (UFP) and 6.40 (DFP), with the padding object between them.
#[test]
fn identity_of_a_port_that_is_host_and_device() {
    let lines = vdm(
        Sop::Sop,
        &[
            0xFF00_A841,
            0xD540_1234,
            0,
            0x0001_0203,
            0x6D00_000B,
            0,
            0x4700_0001,
        ],
    );
    assert_eq!(
        lines[1..],
        [
            "ID Header: vendor 0x1234, device: peripheral, host: host, receptacle, \
             USB host data, USB device data, alternate modes",
            "Cert Stat: XID 0x00000000",
            "Product: 0x0001, version 0x0203",
            "UFP: USB4 Gen3, USB 2.0 device, USB 3.2 device, USB4 device, Thunderbolt 3",
            "padding",
            "DFP: port 1, USB 2.0 host, USB 3.2 host, USB4 host",
        ]
    );
}

/// Tables 6.42 and 6.43 (active cable) and 6.44 (VPD).
#[test]
fn identity_of_an_active_cable_and_a_vpd() {
    let active = vdm(
        Sop::SopPrime,
        &[0xFF00_A841, 0x2060_1234, 0, 0, 0x0008_383A, 0x4650_1249],
    );
    assert_eq!(
        active[4..],
        [
            "Active Cable 1: VBUS 3 A, USB-C to USB-C, USB 3.2/USB4 Gen2, max 20 V, \
             hardware 0, firmware 0, under 10 ns (~1 m), both ends active, passive SBU wires, \
             answers on SOP''",
            "Active Cable 2: copper, re-timer, two lanes, Gen2 or higher, \
             USB 2.0 (1 hub hops), USB 3.2, USB4, works to 70 °C, shuts down at 80 °C, \
             idle 5 to 10 mW",
        ]
    );
    // the version codes of Table C.2 (page 1018) and of the Linux kernel's `pd_vdo.h`: the same fields, and a note
    for (code, object) in [(2, 0x0048_383A), (3, 0x0068_383A)] {
        let other = vdm(
            Sop::SopPrime,
            &[0xFF00_A841, 0x2060_1234, 0, 0, object, 0x4650_1249],
        );
        assert_eq!(other[..active.len()], active[..]);
        assert_eq!(
            other[active.len()..],
            [format!(
                "note: Active Cable VDO1: reserved version code {code}, read as version 1.0"
            )]
        );
    }
    let reserved = vdm(
        Sop::SopPrime,
        &[0xFF00_A841, 0x2060_1234, 0, 0, 0x0028_383A, 0x4650_1249],
    );
    assert_eq!(
        reserved[4],
        "0x0028383a: version code 1 has no known layout"
    );
    let vpd = vdm(
        Sop::SopPrime,
        &[0xFF00_A841, 0x3060_1234, 0, 0, 0x1200_4C95],
    );
    assert_eq!(
        vpd[4..],
        ["VPD: charge-through 5 A, VBUS 50 mΩ, ground 10 mΩ, hardware 1, firmware 2"]
    );
}

/// The layouts of structured VDM version 1.0, from the Linux kernel's `include/linux/usb/pd_vdo.h`.
#[test]
fn identity_of_version_1() {
    let cable = vdm(
        Sop::SopPrime,
        &[0xFF00_8041, 0x1800_1234, 0, 0, 0x0008_2051],
    );
    assert_eq!(
        cable[4..],
        [
            "Cable: VBUS 5 A, USB-C to USB-C, USB 3.1 Gen1, under 10 ns (~1 m), \
             VCONN not required, VBUS through the cable, hardware 0, firmware 0"
        ]
    );
    let adapter = vdm(Sop::Sop, &[0xFF00_8041, 0x2C00_1234, 0, 0, 0x0000_0013]);
    assert_eq!(
        adapter[1..],
        [
            "ID Header: vendor 0x1234, device: Alternate Mode Adapter, alternate modes",
            "Cert Stat: XID 0x00000000",
            "Product: 0x0000, version 0x0000",
            "Alternate Mode Adapter: USB 2.0 Billboard only, needs VCONN 1 W, hardware 0, \
             firmware 0",
        ]
    );
}

/// Table 6.45 (Discover SVIDs) and the mode objects of DisplayPort and Thunderbolt 3.
#[test]
fn svids_and_modes() {
    check(
        "8f30 42a800ff 878001ff 00000000",
        "Vendor_Defined",
        &[
            "Discover SVIDs ACK, SVID 0xff00, version 2.1",
            "SVIDs: 0xff01, 0x8087",
            "SVIDs: 0x0000, 0x0000",
        ],
    );
    assert_eq!(
        vdm(Sop::Sop, &[0xFF01_A843, 0x001C_0045]),
        [
            "Discover Modes ACK, SVID 0xff01, version 2.1",
            "DisplayPort: sink (UFP_D), receptacle, sink pins CDE, HBR3, cable passive",
        ]
    );
    assert_eq!(
        vdm(Sop::Sop, &[0xFF01_A911, 0x0000_0406]),
        [
            "DisplayPort Configure REQ, SVID 0xff01, version 2.1, mode 1",
            "DisplayPort configuration: partner is sink (UFP_D), pins C, HBR3, cable passive",
        ]
    );
    // bit 30, the version of DisplayPort Alt Mode, is named and gives no note
    assert_eq!(
        vdm(Sop::Sop, &[0xFF01_A843, 0x401C_0045])[1..],
        [
            "DisplayPort: sink (UFP_D), receptacle, sink pins CDE, HBR3, cable passive, \
             DPAM version bit set"
        ]
    );
    assert_eq!(
        vdm(Sop::Sop, &[0xFF01_A911, 0x4000_0406])[1..],
        [
            "DisplayPort configuration: partner is sink (UFP_D), pins C, HBR3, cable passive, \
             DPAM version bit set"
        ]
    );
    assert_eq!(
        vdm(Sop::SopPrime, &[0x8087_A843, 0x000B_0001])[1],
        "Thunderbolt 3 cable: passive, 10 and 20 Gbps, generations 3 and 4"
    );
    assert_eq!(
        vdm(Sop::Sop, &[0x8087_A843, 0x0001_0001])[1],
        "Thunderbolt 3: Thunderbolt 3 adapter"
    );
}

/// Table 6.28: what the owner of an id defines is kept raw, never read as something else.
#[test]
fn vendor_objects_stay_raw() {
    check(
        "af21 05003412 efbeadde",
        "Vendor_Defined",
        &[
            "unstructured, SVID 0x1234, vendor bits 0x0005",
            "0xdeadbeef",
        ],
    );
    assert_eq!(
        vdm(Sop::Sop, &[0x1234_A843, 0xDEAD_BEEF])[1],
        "0xdeadbeef: a mode of SVID 0x1234"
    );
    // UFP version code 2, older than the layout of the specification
    assert_eq!(
        vdm(Sop::Sop, &[0xFF00_A841, 0x5040_1234, 0, 0, 0x4000_0000])[4],
        "0x40000000: version code 2 has no known layout"
    );
    // structured VDM version 3.0 doesn't exist
    assert_eq!(
        vdm(Sop::Sop, &[0xFF00_C041]),
        ["not decoded: reserved structured VDM version 0x8"]
    );
}

/// Tables 6.54 to 6.67, each message in one chunk with its padding.
#[test]
fn extended_messages_in_one_chunk() {
    check(
        "a1f1 1980 34120100a0860100030405140100000000000000010100648c00",
        "Source_Capabilities_Extended",
        &[
            "vendor 0x1234, product 0x0001, XID 0x000186a0, firmware 3, hardware 4",
            "SPR 100 W, EPR 140 W, load step 500 mA/us of 90 %, holdup 20 ms",
            "external supply, batteries: 0 fixed, 0 hot-swappable slots",
            "meets LPS, touch temperature IEC 62368-1 TS1",
        ],
    );
    check(
        "aff1 1880 34120100a08601000304010000000000012b0f2d3c00648c0000",
        "Sink_Capabilities_Extended",
        &[
            "vendor 0x1234, product 0x0001, XID 0x000186a0, firmware 3, hardware 4",
            "SPR min 15 W, operational 45 W, max 60 W",
            "EPR min 0 W, operational 100 W, max 140 W",
            "runs from VBUS, runs from battery, PPS charging, AVS, \
             batteries: 1 fixed, 0 hot-swappable slots",
            "load step 150 mA/us, touch temperature not applicable",
        ],
    );
    check(
        "a2b1 0780 2d060000020009000000",
        "Status",
        &["45 °C, temperature normal, external AC power, power state S0, LED on"],
    );
    check("a391 0180 0400", "Get_Battery_Cap", &["battery 4"]);
    check("a491 0180 0400", "Get_Battery_Status", &["battery 4"]);
    check(
        "a5b1 0980 34120100f401c7010000",
        "Battery_Capabilities",
        &["vendor 0x1234, product 0x0001, design 50 Wh, last full charge 45.5 Wh"],
    );
    check("a691 0280 0105", "Get_Manufacturer_Info", &["of battery 5"]);
    check(
        "a7b1 0980 3412010041434d450000",
        "Manufacturer_Info",
        &["vendor 0x1234, product 0x0001, \"ACME\""],
    );
    check(
        "aca1 0480 c201280a0000",
        "PPS_Status",
        &["9 V, 2 A, current limit, temperature normal"],
    );
    check(
        "ada1 0680 444500000102",
        "Country_Info",
        &["country DE, data 0102"],
    );
    check(
        "aea1 0680 020044455553",
        "Country_Codes",
        &["countries DE US"],
    );
    check("b091 0280 0300", "Extended_Control", &["EPR_KeepAlive"]);
    check(
        "bea1 0580 01003412aa00",
        "Vendor_Defined_Extended",
        &["SVID 0x1234, vendor bits 0x0001, data aa"],
    );
}

/// Table 6.56: on SOP' the same message type has a cable's block.
#[test]
fn a_cable_has_a_status_of_its_own() {
    let message = decode_as(
        &mut Decoder::new(),
        Direction::Rx,
        Sop::SopPrime,
        &hex("8291 0280 5a01"),
    );
    assert_eq!(message.name(), "Status");
    assert_eq!(message.lines(), ["90 °C, thermal shutdown"]);
}

/// 6.5.15.1: EPR supplies start at position 8, zeros fill the positions before; 36 bytes take two chunks.
#[test]
fn epr_capabilities_come_in_chunks() {
    let mut decoder = Decoder::new();
    let first = decode_as(
        &mut decoder,
        Direction::Rx,
        Sop::Sop,
        &hex("b1f1 2480 2c9101082cd102002cb10400f441060000000000000000000000"),
    );
    assert_eq!(first.name(), "EPR_Source_Capabilities");
    assert_eq!(first.lines(), ["26 of 36 bytes so far"]);
    let request = decode_as(
        &mut decoder,
        Direction::Tx,
        Sop::Sop,
        &hex("9190 008c 0000"),
    );
    assert_eq!(request.lines(), ["asks for chunk 1"]);
    let second = decode_as(
        &mut decoder,
        Direction::Rx,
        Sop::Sop,
        &hex("b1b1 2488 0000f4c108008c9630d2"),
    );
    assert_eq!(
        second.lines(),
        [
            "1: fixed 5 V, max 3 A, unconstrained power",
            "2: fixed 9 V, max 3 A",
            "3: fixed 15 V, max 3 A",
            "4: fixed 20 V, max 5 A",
            "5: unused",
            "6: unused",
            "7: unused",
            "8: fixed 28 V, max 5 A",
            "9: EPR AVS 15 V to 28 V, 140 W",
        ]
    );
}

/// The specification's own examples, Figures 6.5 and 6.8 to 6.11: a request of 7 bytes, a response of 30.
#[test]
fn security_examples_of_the_specification() {
    let request = "7 bytes: 01020304050607";
    check("8880 0700 01020304050607", "Security_Request", &[request]);
    check(
        "88b0 0780 01020304050607 000000",
        "Security_Request",
        &[request],
    );

    let first = hex("a9f1 1e80 000102030405060708090a0b0c0d0e0f10111213141516171819");
    let last = hex("a9a1 1e88 1a1b1c1d 0000");
    let mut decoder = Decoder::new();
    let mut lines = |bytes: &[u8]| decode_as(&mut decoder, Direction::Rx, Sop::Sop, bytes).lines();
    let whole = "30 bytes: 000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d";
    assert_eq!(lines(&first), ["26 of 30 bytes so far"]);
    assert_eq!(lines(&last), [whole]);
    assert_eq!(lines(&last), [whole, "note: chunk 1 again"], "a retry");
}

#[test]
fn a_chunk_alone_is_not_decoded() {
    let last = hex("a9a1 1e88 1a1b1c1d 0000");
    let alone = Some(Undecoded::UnexpectedChunk { number: 1 });
    let mut decoder = Decoder::new();
    let message = decode_as(&mut decoder, Direction::Rx, Sop::Sop, &last);
    assert_eq!(message.undecoded, alone);
    assert_eq!(message.name(), "Security_Response");

    let first = hex("a9f1 1e80 000102030405060708090a0b0c0d0e0f10111213141516171819");
    decode_as(&mut decoder, Direction::Rx, Sop::Sop, &first);
    let other_way = decode_as(&mut decoder, Direction::Tx, Sop::Sop, &last);
    assert_eq!(other_way.undecoded, alone);
    // a Soft_Reset ends the message that was under way
    decode_as(&mut decoder, Direction::Tx, Sop::Sop, &hex("ad01"));
    let after_reset = decode_as(&mut decoder, Direction::Rx, Sop::Sop, &last);
    assert_eq!(after_reset.undecoded, alone);
}

#[test]
fn what_can_not_be_decoded_says_why() {
    // revision code 3 of Table 6.1
    assert_eq!(decode("c300").undecoded, Some(Undecoded::ReservedRevision));
    // data message 0x0d, extended message 0x13
    assert_eq!(
        decode("8d10 00000000").undecoded,
        Some(Undecoded::ReservedType { code: 0x0D })
    );
    assert_eq!(
        decode("9390 0180 0000").undecoded,
        Some(Undecoded::ReservedType { code: 0x13 })
    );
    // an EPR mode action after the last one of Table 6.50
    assert_eq!(
        decode("8a10 00000006").lines(),
        ["not decoded: reserved EPR mode action 0x6"]
    );
    // Table 6.55 has 7 bytes
    assert_eq!(
        decode("8290 0280 0000").undecoded,
        Some(Undecoded::BlockTooShort { have: 2, need: 7 })
    );
    // longer than MaxExtendedMsgLen of Table 6.84
    assert_eq!(
        decode("8290 0581 0000").lines(),
        ["not decoded: reserved data size 0x105"]
    );
    for sop in [Sop::SopPrimeDebug, Sop::SopDoublePrimeDebug, Sop::Unknown] {
        let message = decode_as(&mut Decoder::new(), Direction::Rx, sop, &hex("8100"));
        assert_eq!(message.name(), "undecoded");
        assert_eq!(message.undecoded, Some(Undecoded::UndefinedSop));
    }
}

/// A newer revision may use a reserved bit: the message is decoded, and the bit is named.
#[test]
fn reserved_bits_are_noted() {
    check(
        "ab11 64646481",
        "Source_Info",
        &[
            "guaranteed capability port, max 100 W, present 100 W, reported 100 W",
            "note: Source_Info object: reserved bits 0x01000000 are set",
        ],
    );
}

/// All types, object counts and lengths up to 2 + 7 x 4 bytes, the longest message without an unchunked block, and
/// two more.
#[test]
fn every_length_of_every_header() {
    // the low nibble of the second byte is the sender's: 16 values have all extended bits and object counts
    for first in 0..=u8::MAX {
        for second in (0..16).map(|high| high << 4) {
            for fill in [0x00, 0xA5, 0xFF] {
                let mut bytes = [fill; 32];
                bytes[0] = first;
                bytes[1] = second;
                for have in 0..=bytes.len() {
                    check_length(&bytes[..have]);
                }
            }
        }
    }
}

/// Decodes `bytes` and checks that a wrong length is told and that the rest of the message is never silently dropped.
fn check_length(bytes: &[u8]) {
    let message = decode_as(&mut Decoder::new(), Direction::Rx, Sop::Sop, bytes);
    let Some(header) = message.header else {
        assert!(bytes.len() < 2);
        let have = bytes.len();
        assert_eq!(message.undecoded, Some(Undecoded::Length { have, need: 2 }));
        return;
    };
    let control = matches!(header.message_type, MessageType::Control(_));
    assert!(
        control || message.body.is_some() != message.undecoded.is_some(),
        "{bytes:02x?}: {message:?}"
    );
    let unchunked = message.extended_header.is_some_and(|h| !h.chunked);
    if message.undecoded.is_none() && !unchunked {
        assert_eq!(bytes.len(), 2 + 4 * usize::from(header.data_objects));
    }
}

/// Every extended message with every data block from 0 to MaxExtendedMsgLen bytes (Table 6.84), whole and cut by one.
#[test]
fn every_length_of_an_unchunked_block() {
    for code in 0..32 {
        for length in 0..=260 {
            let data: Vec<u8> = (0..length).map(|i| (i * 7 + code) as u8).collect();
            let bytes = unchunked(code as u8, &data);
            let whole = decode_as(&mut Decoder::new(), Direction::Rx, Sop::Sop, &bytes);
            assert!(
                whole.body.is_some() != whole.undecoded.is_some(),
                "{code} {length}"
            );
            assert!(
                !matches!(whole.undecoded, Some(Undecoded::Length { .. })),
                "{code} {length}"
            );
            assert!(serde_json::to_value(&whole).is_ok());
            assert!(!whole.lines().is_empty(), "{code} {length}");
            if length > 0 {
                let cut = &bytes[..bytes.len() - 1];
                let cut = decode_as(&mut Decoder::new(), Direction::Rx, Sop::Sop, cut);
                assert_eq!(cut.body, None, "{code} {length}");
            }
        }
    }
}

/// The JSON of a request: numbers in milli-units, names in snake case.
#[test]
fn json_of_a_request() {
    let mut decoder = Decoder::new();
    decode_as(&mut decoder, Direction::Tx, Sop::Sop, &hex("a111 32900100"));
    let message = decode_as(&mut decoder, Direction::Rx, Sop::Sop, &hex("8210 2cc90017"));
    assert_eq!(
        serde_json::to_value(&message).unwrap(),
        json!({
            "header": {
                "type": "request",
                "message_id": 0,
                "data_objects": 1,
                "revision": "3.x",
                "sender": "sink_ufp",
            },
            "body": {
                "object_position": 1,
                "supply": {
                    "kind": "fixed_source",
                    "voltage_mv": 5000,
                    "max_current_ma": 500,
                    "peak_current": "none",
                    "dual_role_power": false,
                    "unconstrained_power": false,
                    "usb_communications": false,
                    "dual_role_data": false,
                    "usb_suspend": false,
                    "unchunked_extended": false,
                    "epr_capable": false,
                },
                "demand": {
                    "kind": "current",
                    "operating_current_ma": 500,
                    "max_current_ma": 3000,
                    "give_back": false,
                },
                "capability_mismatch": true,
                "usb_communications": true,
                "no_usb_suspend": true,
                "unchunked_extended": false,
                "epr_capable": false,
            },
        })
    );
}
