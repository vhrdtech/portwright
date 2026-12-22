//! Data messages with one object of their own: BIST, battery status, alert, country, Enter_USB, EPR mode, source
//! info, revision (USB PD R3.2 V1.1 Tables 6.27 and 6.46 to 6.52).

use std::fmt;

use serde::Serialize;

use super::bits::{Bits, Milli, Notes, Parts, coded};
use super::identity::UsbSpeed;

coded! {
    /// What a BIST message asks for (Table 6.27).
    BistMode {
        Carrier = 5, "carrier", "Carrier Mode";
        TestData = 8, "test_data", "Test Data";
        SharedTestEntry = 9, "shared_test_entry", "Shared Test Mode Entry";
        SharedTestExit = 10, "shared_test_exit", "Shared Test Mode Exit";
    }
}

impl BistMode {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        notes.reserved("BIST object", raw, 0x0FFF_FFFF);
        BistMode::from_code(Bits(raw).small(31, 28))
    }
}

coded! {
    /// What a battery does (Table 6.46).
    ChargingStatus {
        Charging = 0, "charging", "charging";
        Discharging = 1, "discharging", "discharging";
        Idle = 2, "idle", "idle";
    }
}

/// Battery capacity in 0.1 Wh as watt-hours.
pub(super) struct Capacity(pub(super) u16);

impl fmt::Display for Capacity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", Milli(u32::from(self.0) * 100, "Wh"))
    }
}

/// A battery capacity as sent: `None` for the code that means "unknown".
pub(super) fn known_capacity(raw: u16) -> Option<u16> {
    (raw != 0xFFFF).then_some(raw)
}

/// The Battery Status Data Object (Table 6.46).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct BatteryStatus {
    /// Charge left, in 0.1 Wh; `None` when the battery's owner doesn't know it.
    pub charge_dwh: Option<u16>,
    /// The request named a battery that isn't one of the port's.
    pub invalid_reference: bool,
    /// What the battery does, when it is there.
    pub status: Option<ChargingStatus>,
}

impl BatteryStatus {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        let present = b.flag(9);
        // without a battery its charging status is reserved
        let unused = if present { 0 } else { 0b11 << 10 };
        notes.reserved("battery status", raw, (0xF << 12) | 0xFF | unused);
        BatteryStatus {
            charge_dwh: known_capacity(b.half(31, 16)),
            invalid_reference: b.flag(8),
            status: present.then(|| ChargingStatus::from_code(b.small(11, 10))),
        }
    }
}

impl fmt::Display for BatteryStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.flag(self.invalid_reference, "no such battery");
        parts.add(match self.status {
            Some(status) => status.to_string(),
            None => "battery not present".into(),
        });
        parts.add(match self.charge_dwh {
            Some(charge) => format!("{} left", Capacity(charge)),
            None => "charge unknown".into(),
        });
        write!(f, "{parts}")
    }
}

coded! {
    /// The event of an extended alert (Table 6.47).
    ExtendedAlert {
        PowerStateChange = 1, "power_state_change", "power state change";
        PowerButtonPress = 2, "power_button_press", "power button pressed";
        PowerButtonRelease = 3, "power_button_release", "power button released";
        ControllerWake = 4, "controller_wake", "controller initiated wake";
    }
}

/// The Alert Data Object (Table 6.47).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Alert {
    /// Numbers of the batteries whose status changed: 0 to 3 are fixed ones, 4 to 7 hot-swappable ones.
    pub batteries_changed: Vec<u8>,
    /// A battery's status changed.
    pub battery_change: bool,
    /// Over-current protection.
    pub over_current: bool,
    /// Over-temperature protection.
    pub over_temperature: bool,
    /// Over-voltage protection.
    pub over_voltage: bool,
    /// The operating condition changed.
    pub operating_condition_change: bool,
    /// The source's input changed.
    pub source_input_change: bool,
    /// The extended alert, when there is one.
    pub extended: Option<ExtendedAlert>,
}

impl Alert {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        let extended = b.flag(31);
        let unused = if extended { 0 } else { 0xF };
        notes.reserved("alert", raw, (1 << 24) | (0xFFF << 4) | unused);
        // bits 20 to 23 are the batteries 0 to 3, bits 16 to 19 the batteries 4 to 7
        let batteries_changed = (0u8..8)
            .filter(|battery| b.flag(16 + (u32::from(*battery) + 4) % 8))
            .collect();
        Alert {
            batteries_changed,
            battery_change: b.flag(25),
            over_current: b.flag(26),
            over_temperature: b.flag(27),
            operating_condition_change: b.flag(28),
            source_input_change: b.flag(29),
            over_voltage: b.flag(30),
            extended: extended.then(|| ExtendedAlert::from_code(b.small(3, 0))),
        }
    }
}

/// Battery numbers as text.
pub(super) fn battery_list(batteries: &[u8]) -> String {
    let numbers: Vec<String> = batteries.iter().map(ToString::to_string).collect();
    numbers.join(" ")
}

impl fmt::Display for Alert {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.flag(self.over_current, "over-current");
        parts.flag(self.over_temperature, "over-temperature");
        parts.flag(self.over_voltage, "over-voltage");
        parts.flag(self.battery_change, "battery status change");
        if !self.batteries_changed.is_empty() {
            parts.add(format!(
                "batteries {}",
                battery_list(&self.batteries_changed),
            ));
        }
        parts.flag(
            self.operating_condition_change,
            "operating condition change",
        );
        parts.flag(self.source_input_change, "source input change");
        if let Some(extended) = self.extended {
            parts.add(extended.to_string());
        }
        let text = parts.to_string();
        f.write_str(if text.is_empty() { "no event" } else { &text })
    }
}

/// A country code of two letters as text; anything else than two printable characters as hex.
pub(super) fn country(first: u8, second: u8) -> String {
    if first.is_ascii_graphic() && second.is_ascii_graphic() {
        [char::from(first), char::from(second)].iter().collect()
    } else {
        format!("0x{first:02x}{second:02x}")
    }
}

/// The country of a Country Code Data Object (Table 6.48).
pub(super) fn country_object(raw: u32, notes: &mut Notes) -> String {
    let b = Bits(raw);
    notes.reserved("country code", raw, 0xFFFF);
    country(b.small(31, 24), b.small(23, 16))
}

coded! {
    /// The USB mode a host enters (Table 6.49; the codes' names from the Linux kernel's `include/linux/usb/pd.h`).
    UsbMode {
        Usb2 = 0, "usb2", "USB 2.0";
        Usb3 = 1, "usb3", "USB 3.2";
        Usb4 = 2, "usb4", "USB4";
    }
}

coded! {
    /// Cable type, as the host found it (Table 6.49).
    EnterUsbCable {
        Passive = 0, "passive", "passive";
        Retimer = 1, "re_timer", "active, re-timer";
        Redriver = 2, "re_driver", "active, re-driver";
        Optical = 3, "optical", "optically isolated";
    }
}

coded! {
    /// Cable current, as the host found it (Table 6.49).
    EnterUsbCurrent {
        NoVbus = 0, "no_vbus", "no VBUS";
        A3 = 2, "3_a", "3 A";
        A5 = 3, "5_a", "5 A";
    }
}

/// The Enter_USB Data Object (Table 6.49).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct EnterUsb {
    /// The mode.
    pub mode: UsbMode,
    /// The host can be a USB4 device.
    pub usb4_device: bool,
    /// The host can be a USB 3.2 device.
    pub usb3_device: bool,
    /// Cable speed, as the host found it.
    pub cable_speed: UsbSpeed,
    /// Cable type.
    pub cable_type: EnterUsbCable,
    /// Cable current.
    pub cable_current: EnterUsbCurrent,
    /// The host tunnels PCIe.
    pub pcie: bool,
    /// The host tunnels DisplayPort.
    pub displayport: bool,
    /// The host's connection manager has Thunderbolt 3.
    pub thunderbolt3: bool,
    /// A host is at the top of the USB tree.
    pub host_present: bool,
}

impl EnterUsb {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved(
            "Enter_USB object",
            raw,
            (1 << 31) | (1 << 27) | (1 << 24) | 0x1FFF,
        );
        EnterUsb {
            mode: UsbMode::from_code(b.small(30, 28)),
            usb4_device: b.flag(26),
            usb3_device: b.flag(25),
            cable_speed: UsbSpeed::from_code(b.small(23, 21)),
            cable_type: EnterUsbCable::from_code(b.small(20, 19)),
            cable_current: EnterUsbCurrent::from_code(b.small(18, 17)),
            pcie: b.flag(16),
            displayport: b.flag(15),
            thunderbolt3: b.flag(14),
            host_present: b.flag(13),
        }
    }
}

impl fmt::Display for EnterUsb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut parts = Parts::default();
        parts.add(format!("mode {}", self.mode));
        parts.add(format!(
            "cable {}, {}, {}",
            self.cable_speed, self.cable_type, self.cable_current
        ));
        parts.flag(self.pcie, "PCIe tunneling");
        parts.flag(self.displayport, "DisplayPort tunneling");
        parts.flag(self.thunderbolt3, "Thunderbolt 3");
        parts.flag(self.host_present, "host present");
        parts.flag(self.usb4_device, "can be a USB4 device");
        parts.flag(self.usb3_device, "can be a USB 3.2 device");
        write!(f, "{parts}")
    }
}

coded! {
    /// Why a source can't enter EPR mode (Table 6.50).
    EprFailure {
        Unknown = 0, "unknown", "unknown cause";
        Cable = 1, "cable_not_epr_capable", "cable not EPR capable";
        Vconn = 2, "no_vconn_source", "source failed to become VCONN source";
        Request = 3, "not_set_in_request", "EPR capable bit not set in the request";
        Unable = 4, "source_unable", "source unable to enter EPR mode";
        Capabilities = 5, "not_set_in_capabilities", "EPR capable bit not set in the source's capabilities";
    }
}

/// The EPR Mode Data Object (Table 6.50).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum EprMode {
    /// The sink asks to enter.
    Enter {
        /// Power the sink needs, W.
        operational_pdp_w: u8,
    },
    /// The source got the request.
    EnterAcknowledged,
    /// EPR mode is on.
    EnterSucceeded,
    /// The source can't enter.
    EnterFailed {
        /// Why.
        reason: EprFailure,
    },
    /// Either side leaves.
    Exit,
}

impl EprMode {
    /// `Err` holds the code of an action that the specification reserves.
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Result<Self, u32> {
        let b = Bits(raw);
        let data = b.small(23, 16);
        let (mode, data_mask) = match b.field(31, 24) {
            1 => (
                EprMode::Enter {
                    operational_pdp_w: data,
                },
                0,
            ),
            2 => (EprMode::EnterAcknowledged, 0xFF << 16),
            3 => (EprMode::EnterSucceeded, 0xFF << 16),
            4 => (
                EprMode::EnterFailed {
                    reason: EprFailure::from_code(data),
                },
                0,
            ),
            5 => (EprMode::Exit, 0xFF << 16),
            action => return Err(action),
        };
        notes.reserved("EPR mode object", raw, 0xFFFF | data_mask);
        Ok(mode)
    }
}

impl fmt::Display for EprMode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EprMode::Enter { operational_pdp_w } => {
                write!(f, "enter, sink needs {operational_pdp_w} W")
            }
            EprMode::EnterAcknowledged => f.write_str("enter acknowledged"),
            EprMode::EnterSucceeded => f.write_str("enter succeeded"),
            EprMode::EnterFailed { reason } => write!(f, "enter failed: {reason}"),
            EprMode::Exit => f.write_str("exit"),
        }
    }
}

/// The Source_Info Data Object (Table 6.51).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SourceInfo {
    /// The port's power never changes; else it shares its supply and may.
    pub guaranteed: bool,
    /// Power the port is made for, W.
    pub maximum_pdp_w: u8,
    /// Power it can give now, W.
    pub present_pdp_w: u8,
    /// Power it offers, W.
    pub reported_pdp_w: u8,
}

impl SourceInfo {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved("Source_Info object", raw, 0x7F << 24);
        SourceInfo {
            guaranteed: b.flag(31),
            maximum_pdp_w: b.small(23, 16),
            present_pdp_w: b.small(15, 8),
            reported_pdp_w: b.small(7, 0),
        }
    }
}

impl fmt::Display for SourceInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} capability port, max {} W, present {} W, reported {} W",
            if self.guaranteed {
                "guaranteed"
            } else {
                "managed"
            },
            self.maximum_pdp_w,
            self.present_pdp_w,
            self.reported_pdp_w
        )
    }
}

/// The Revision Message Data Object (Table 6.52).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct SpecVersion {
    /// Major revision of USB PD.
    pub revision_major: u8,
    /// Minor revision of USB PD.
    pub revision_minor: u8,
    /// Major version of that revision.
    pub version_major: u8,
    /// Minor version of that revision.
    pub version_minor: u8,
}

impl SpecVersion {
    pub(super) fn decode(raw: u32, notes: &mut Notes) -> Self {
        let b = Bits(raw);
        notes.reserved("revision object", raw, 0xFFFF);
        SpecVersion {
            revision_major: b.small(31, 28),
            revision_minor: b.small(27, 24),
            version_major: b.small(23, 20),
            version_minor: b.small(19, 16),
        }
    }
}

impl fmt::Display for SpecVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "USB PD revision {}.{}, version {}.{}",
            self.revision_major, self.revision_minor, self.version_major, self.version_minor
        )
    }
}
