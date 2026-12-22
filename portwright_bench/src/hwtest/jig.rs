//! The test jig as the production test sees it: what it supplies, loads, drives and measures. [Jig] has the operations
//! the steps use and no other; [OPERATIONS] lists them for whoever writes the jig's firmware.
//!
//! A real driver of the jig does not exist yet (CORE-31). [super::sim] has a simulated one.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::bringup::site::Later;

/// What went wrong with the jig itself. It says nothing about the board.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum JigError {
    #[error("the test jig does not answer: {0}")]
    Link(String),
    /// The jig keeps its dangerous outputs off while the lever is open.
    #[error("the lever of the test jig is open")]
    LeverOpen,
    #[error("the test jig refused: {0}")]
    Refused(String),
}

pub type JigResult<T> = std::result::Result<T, JigError>;

/// Which jig it is, for the result files.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JigInfo {
    pub name: String,
    pub serial: String,
    pub firmware: String,
    /// No hardware behind it: the results are worth nothing for a board.
    pub is_simulated: bool,
}

/// A USB-C connector of the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Connector {
    /// J401, to the computer.
    Receptacle,
    /// J501, to the device under test.
    Plug,
}

/// A supply of the jig: `volts`, never more than `limit_a`, reached over `ramp`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Supply {
    pub volts: f64,
    pub limit_a: f64,
    pub ramp: Duration,
}

/// What a supply of the jig gives now.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SupplyReading {
    pub volts: f64,
    pub amps: f64,
    /// It is at its current limit.
    pub is_limiting: bool,
}

/// Where the jig can load the board.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rail {
    ReceptacleVbus,
    PlugVbus,
    /// J701.10.
    HeaderVbus,
    /// TP903; the load also takes a negative current here, which feeds the rail.
    Vio,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Load {
    Off,
    Amps(f64),
    /// 10 kohm to ground, for a rail that is off.
    Ohms10k,
}

/// A contact of the plug J501 the jig has a source and a meter on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlugPin {
    /// CC1.
    A5,
    /// CC2, VCONN.
    B5,
    A6,
    A7,
    /// SBU1.
    A8,
    /// SBU2.
    B8,
}

impl PlugPin {
    pub const ALL: [PlugPin; 6] = [
        PlugPin::A5,
        PlugPin::B5,
        PlugPin::A6,
        PlugPin::A7,
        PlugPin::A8,
        PlugPin::B8,
    ];

    pub const fn name(self) -> &'static str {
        match self {
            PlugPin::A5 => "a5",
            PlugPin::B5 => "b5",
            PlugPin::A6 => "a6",
            PlugPin::A7 => "a7",
            PlugPin::A8 => "a8",
            PlugPin::B8 => "b8",
        }
    }
}

/// A signal of the board the jig drives and measures.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Plug(PlugPin),
    /// CC1 of the receptacle J401.
    ReceptacleCc1,
    /// H0 to H3 of J701, by number.
    Header(u8),
    /// J702.1.
    PdIo,
    /// J702.2: high keeps plug VBUS off.
    Inhibit,
    /// Pad 1 of JP201: high puts the plug's Ra on.
    RaEnable,
}

/// What the jig puts on a [Line].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drive {
    Open,
    /// A voltage behind a resistor.
    Source {
        volts: f64,
        ohms: f64,
    },
    /// A current drawn out of the line, in mA; negative, it is fed into the line from at most 3.3 V.
    DrawMa(f64),
}

/// A voltage the jig measures, against the board's ground.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Node {
    /// J401 VBUS at the connector.
    ReceptacleVbus,
    /// J501 VBUS at the connector.
    PlugVbus,
    /// J701.10.
    HeaderVbus,
    /// J702.5.
    PlugVbusSense,
    /// TP801, behind the diodes both connectors feed.
    PowerOr,
    /// TP802.
    Rail3v8,
    /// J701.5.
    Rail3v3,
    /// TP301.
    HubVbusSense,
    /// TP302.
    HubReset,
    /// TP701.
    HeaderGate,
    /// TP903.
    Vio,
    /// TP904.
    ChargePump,
    Line(Line),
}

/// One of the two CC contacts of a connector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CcPin {
    Cc1,
    Cc2,
}

/// The current a source advertises with its Rp.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RpLevel {
    Default,
    A1_5,
    A3_0,
}

/// What the jig is on a CC contact; the other contact of the connector is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CcEnd {
    Open,
    /// A source without PD.
    Rp(RpLevel),
    /// A sink that negotiates PD and accepts 5 V.
    PdSink,
}

/// A contact of J501 as USB-C names it: `B6`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Contact(pub &'static str);

/// Where the jig puts its USB device. The computer lists it behind the board's hub when the path is good.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UsbPlace {
    Nowhere,
    /// D+ and D- of the plug: port 2 of the hub.
    Plug,
    /// J701.7 and J701.8: port 3.
    Header,
    /// The plug's SBU contacts: port 4.
    Sbu,
    /// TP522 and TP523, which port 2 goes to while the plug's data is cut.
    CutPads,
}

/// The device the jig is on the plug's SBU lines.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct I2cTarget {
    /// 7 bit.
    pub address: u8,
    /// Every read gives this byte.
    pub byte: u8,
    /// SCL and SDA change places, as in a plug that is the other way round.
    pub is_swapped: bool,
}

/// How the jig measures the board's relay between J701.11 and J701.12.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RelayTest {
    /// Four wires, at 100 mA.
    Closed,
    /// The leakage at 20 V.
    Open,
}

/// Samples of a node, started by another one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trace {
    pub node: Node,
    /// The first sample is taken when this node rises above `trigger_volts`.
    pub trigger: Node,
    pub trigger_volts: f64,
    pub every: Duration,
    pub samples: usize,
}

/// Light at the board's LEDs, relative to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colour {
    pub red: f64,
    pub green: f64,
}

/// The operations of the test jig. An operation returns when it has taken effect and settled: the supply is at its
/// voltage, the servo at its place.
pub trait Jig: Send + Sync {
    fn info(&self) -> Later<'_, JigResult<JigInfo>>;
    fn is_lever_closed(&self) -> Later<'_, JigResult<bool>>;
    /// Everything off, open and released, both VBUS discharged. Works in every state, also with the lever open.
    fn all_off(&self) -> Later<'_, JigResult<()>>;
    /// As [Jig::all_off], but both supplies and the CC of the receptacle stay as they are, and nothing is discharged.
    fn release(&self) -> Later<'_, JigResult<()>>;
    /// Switches the supply of a connector; `None` is off, and not discharged: the board may feed that connector.
    fn supply(&self, at: Connector, supply: Option<Supply>) -> Later<'_, JigResult<()>>;
    fn supply_reading(&self, at: Connector) -> Later<'_, JigResult<SupplyReading>>;
    fn load(&self, rail: Rail, load: Load) -> Later<'_, JigResult<()>>;
    /// Current out of the plug's VBUS contacts in A, negative into them.
    fn plug_amps(&self) -> Later<'_, JigResult<f64>>;
    fn volts(&self, node: Node) -> Later<'_, JigResult<f64>>;
    fn drive(&self, line: Line, drive: Drive) -> Later<'_, JigResult<()>>;
    /// Resistance from a line to ground, `None` above what the jig can tell from open.
    fn ohms(&self, line: Line) -> Later<'_, JigResult<Option<f64>>>;
    /// Current the board gives into ground from a line, in uA.
    fn short_ua(&self, line: Line) -> Later<'_, JigResult<f64>>;
    /// Puts `volts` on header line `h` for `time`, from a source of 50 mA, and answers the highest current in mA. The
    /// jig ends the pulse by itself.
    fn fault_pulse(&self, h: u8, volts: f64, time: Duration) -> Later<'_, JigResult<f64>>;
    /// Resistance from a plug contact to its net on the board at 1 mA, `None` when nothing connects.
    fn contact_ohms(&self, contact: Contact) -> Later<'_, JigResult<Option<f64>>>;
    /// Voltage of a plug contact fed with 0.2 V through 1 kohm, every contact of another net at 0 V.
    fn contact_volts(&self, contact: Contact) -> Later<'_, JigResult<f64>>;
    fn cc(&self, at: Connector, pin: CcPin, end: CcEnd) -> Later<'_, JigResult<()>>;
    /// Voltage of the contract the jig's PD sink has on the plug.
    fn pd_contract_volts(&self) -> Later<'_, JigResult<Option<f64>>>;
    fn trace_start(&self, trace: Trace) -> Later<'_, JigResult<()>>;
    /// The samples of the last trace in volts; [JigError::Refused] when its trigger never came.
    fn trace_read(&self) -> Later<'_, JigResult<Vec<f64>>>;
    fn usb_device(&self, place: UsbPlace) -> Later<'_, JigResult<()>>;
    /// Sends `bytes` to the jig's USB device and reads them back; how many came back right.
    fn usb_echo(&self, bytes: usize) -> Later<'_, JigResult<usize>>;
    /// IDCODE read by the jig's SWD probe on the receptacle's SBU contacts, `None` without an answer.
    fn swd_idcode(&self) -> Later<'_, JigResult<Option<u32>>>;
    /// Puts an I2C target on the plug's SBU contacts, or takes it off.
    fn i2c_target(&self, target: Option<I2cTarget>) -> Later<'_, JigResult<()>>;
    fn hold_button(&self, is_held: bool) -> Later<'_, JigResult<()>>;
    fn slide_switch(&self, is_on: bool) -> Later<'_, JigResult<()>>;
    /// Holds the board's NRST low at TP203, or lets it go.
    fn hold_reset(&self, is_held: bool) -> Later<'_, JigResult<()>>;
    fn colour(&self) -> Later<'_, JigResult<Colour>>;
    /// Resistance of the board's relay, `None` above what the jig can tell from open.
    fn relay_ohms(&self, test: RelayTest) -> Later<'_, JigResult<Option<f64>>>;
}

/// Who carries an operation out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum By {
    /// The firmware of the jig.
    Firmware,
    /// The driver on the jig's computer, over USB.
    Computer,
}

/// One operation of [Jig], as asked of the people who build the jig.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Operation {
    /// Its method of [Jig].
    pub name: &'static str,
    pub by: By,
    /// What it has to do, with the ranges the steps use.
    pub what: &'static str,
}

const fn firmware(name: &'static str, what: &'static str) -> Operation {
    Operation {
        name,
        by: By::Firmware,
        what,
    }
}

const fn computer(name: &'static str, what: &'static str) -> Operation {
    Operation {
        name,
        by: By::Computer,
        what,
    }
}

/// Every operation of [Jig]. The tests check that a whole run uses each of them.
pub static OPERATIONS: &[Operation] = &[
    firmware(
        "info",
        "name, serial number and firmware version of the jig",
    ),
    firmware("is_lever_closed", "the lever's switch"),
    firmware(
        "all_off",
        "supplies, loads, sources and servos off, contacts open, both VBUS discharged; in every state, and by \
         itself when the link to the computer is gone",
    ),
    firmware(
        "release",
        "as all_off, but both supplies and the receptacle's CC stay",
    ),
    firmware(
        "supply",
        "receptacle 0 to 20 V, plug 0 to 5 V, limit 0.1 to 3 A, with a ramp, up and down; over 5.5 V only \
         with the lever closed",
    ),
    firmware(
        "supply_reading",
        "voltage at the connector, current, whether it limits",
    ),
    firmware(
        "load",
        "receptacle VBUS 1 A, plug VBUS 2.5 A, header VBUS 100 mA, VIO 20 mA both ways; 10 kohm on the plug's and \
         the header's VBUS",
    ),
    firmware(
        "plug_amps",
        "current out of J501 VBUS at the load of 1 and 2.5 A; the board's meter is calibrated to it and must then be \
         within 20 mA at 1 A",
    ),
    firmware(
        "volts",
        "both VBUS (the board's meter is calibrated to them and must then be within 1 %), J701.5, J701.10, J702.1, \
         J702.5, H0 to H3, A5, B5, A6, A7, A8, B8, TP301, TP302, TP701, TP801, TP802, TP903, TP904",
    ),
    firmware(
        "drive",
        "on one line: 0 to 3.3 V through 1 kohm; 3.3 V through 100 kohm on A5, B5, A6, A7, A8 and B8; 7 V through 1 \
         kohm on the CC1 of both connectors; 1 mA drawn or fed on the header and SBU",
    ),
    firmware(
        "ohms",
        "resistance to ground of A5 and B5, 1 to 6 kohm to better than 1 %, and open above 1 Mohm",
    ),
    firmware("short_ua", "current out of A5 into ground, 80 to 330 uA"),
    firmware(
        "fault_pulse",
        "plus and minus 20 V at 50 mA on one of H0 to H3 for 100 ms, peak current; the jig times it, and only with \
         the lever closed",
    ),
    firmware(
        "contact_ohms",
        "4-wire at 1 mA on B2, B3, B6, B7, B10 and B11 against their test points",
    ),
    firmware(
        "contact_volts",
        "0.2 V through 1 kohm on one contact of the plug, every contact of another net at 0 V",
    ),
    firmware(
        "cc",
        "open, Rp of 0.5, 1.5 and 3 A on either CC of the receptacle; Rp and a 5 V PD sink on the plug's",
    ),
    firmware(
        "pd_contract_volts",
        "voltage of the contract of the plug's PD sink",
    ),
    firmware(
        "trace_start",
        "samples one node from the moment another one rises above a voltage: TP302 every 100 us for 50 ms, plug \
         VBUS and TP701 every 100 us for 20 ms",
    ),
    firmware("trace_read", "the samples of the last trace"),
    firmware(
        "usb_device",
        "switches a USB 2.0 high-speed device to the plug's D pair, J701.7/8, the plug's SBU or TP522/523",
    ),
    computer("usb_echo", "1 MiB to that USB device and back, compared"),
    computer(
        "swd_idcode",
        "IDCODE through a debug probe on the receptacle's SBU",
    ),
    firmware(
        "i2c_target",
        "a target at 400 kHz on the plug's SBU, either way round, at the board's 1.8 or 3.3 V",
    ),
    firmware("hold_button", "servo on SW202"),
    firmware("slide_switch", "servo on SW201, both positions"),
    firmware("hold_reset", "TP203 to ground, open drain"),
    firmware("colour", "red and green light at the board's LEDs"),
    firmware(
        "relay_ohms",
        "J701.11 to J701.12: 4-wire at 100 mA, and leakage at 20 V to better than 1 Mohm",
    ),
];
