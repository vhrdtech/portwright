//! The words `pw` and the Python package use for the API's enums, so both name a state alike.

use portwright_api::{
    CcPolarity, CcPull, HeaderFunction, PdCapsEnd, PdState, RpCurrent, SbuFunction, SwdPort,
    UartOwner,
};
use ww_can_bus::{ErrorState, Mode as CanMode, ProtocolError};
use ww_gpio::{Mode, Pull};

use crate::levels::Side;

/// The function that owns the plug SBU lines.
pub fn sbu_function(function: SbuFunction) -> &'static str {
    match function {
        SbuFunction::Off => "off",
        SbuFunction::Swd => "swd",
        SbuFunction::Uart { .. } => "uart",
        SbuFunction::I2c => "i2c",
        SbuFunction::Gpio => "gpio",
        SbuFunction::Usb => "usb",
        SbuFunction::Can => "can",
        // a function of a newer firmware
        SbuFunction::Unknown(_) => "unknown",
    }
}

/// The function that has the header's H1 / H2.
pub fn header_function(function: HeaderFunction) -> &'static str {
    match function {
        HeaderFunction::Uart => "uart",
        HeaderFunction::I2c => "i2c",
        HeaderFunction::Gpio => "gpio",
        HeaderFunction::Swd => "swd",
        // a function of a newer firmware
        HeaderFunction::Unknown(_) => "unknown",
    }
}

/// Where SWD is.
pub fn swd_port(port: SwdPort) -> &'static str {
    match port {
        SwdPort::Plug => "plug",
        SwdPort::Header => "header",
        SwdPort::Unknown(_) => "unknown",
    }
}

/// Who holds the plug UART, WireWeaver or the CDC-ACM tty; `None` while another function has the SBU lines.
pub fn uart_owner(function: SbuFunction) -> Option<&'static str> {
    match function {
        SbuFunction::Uart {
            owner: UartOwner::WireWeaver,
        } => Some("wireweaver"),
        SbuFunction::Uart {
            owner: UartOwner::Acm,
        } => Some("acm"),
        SbuFunction::Uart { .. } => Some("unknown"),
        _ => None,
    }
}

/// The current a Type-C source announces with its Rp.
pub fn rp_current(rp: RpCurrent) -> &'static str {
    match rp {
        RpCurrent::None => "none",
        RpCurrent::DefaultUsb => "default",
        RpCurrent::A1_5 => "1.5A",
        RpCurrent::A3_0 => "3A",
        _ => "unknown",
    }
}

/// How a reading of a charger ended.
pub fn pd_caps_end(end: &PdCapsEnd) -> &'static str {
    match end {
        PdCapsEnd::Contract => "contract",
        PdCapsEnd::NoPd => "no-pd",
        PdCapsEnd::Refused => "refused",
        PdCapsEnd::NoFit => "no-fit",
        PdCapsEnd::NoAnswer => "no-answer",
        PdCapsEnd::Disconnected => "disconnected",
        PdCapsEnd::OverVoltage { .. } => "over-voltage",
        _ => "unknown",
    }
}

/// A pin of the banks by its index there: `sbu1`, `h0`.
pub fn gpio_pin((side, index): (Side, u32)) -> &'static str {
    match (side, index) {
        (Side::Plug, 0) => "sbu1",
        (Side::Plug, 1) => "sbu2",
        (Side::Header, 0) => "h0",
        (Side::Header, 1) => "h1",
        (Side::Header, 2) => "h2",
        (Side::Header, 3) => "h3",
        // the banks have no other
        _ => "unknown",
    }
}

/// A pin's mode; `off` is a pin let go of.
pub fn gpio_mode(mode: Mode) -> &'static str {
    match mode {
        Mode::PushPullOutput => "output",
        Mode::OpenDrainOutput => "open-drain",
        Mode::Input => "input",
        Mode::HighZ | Mode::Analog => "off",
        Mode::Custom(_) => "alternate",
    }
}

/// A pin's internal pull resistor.
pub fn gpio_pull(pull: Pull) -> &'static str {
    match pull {
        Pull::None => "none",
        Pull::Up => "up",
        Pull::Down => "down",
        Pull::Custom(_) => "custom",
    }
}

/// Where the PD source stands.
pub fn pd_state(state: &PdState) -> &'static str {
    match state {
        PdState::Off => "off",
        PdState::Unattached => "unattached",
        PdState::Attached { .. } => "attached",
        PdState::Contract { .. } => "contract",
        PdState::NoPd { .. } => "no-pd",
        PdState::Failed { .. } => "failed",
        _ => "unknown",
    }
}

/// The CC line a cable connects.
pub fn cc_polarity(cc: CcPolarity) -> &'static str {
    match cc {
        CcPolarity::Cc1 => "CC1",
        CcPolarity::Cc2 => "CC2",
        _ => "unknown",
    }
}

/// The pull a partner has on its CC line.
pub fn cc_pull(pull: CcPull) -> &'static str {
    match pull {
        CcPull::Open => "open",
        CcPull::Rd => "Rd",
        CcPull::Ra => "Ra",
        CcPull::Rp => "Rp",
        _ => "unknown",
    }
}

/// The mode of a CAN port; `closed` is a port whose pins are free.
pub fn can_mode(mode: CanMode) -> &'static str {
    match mode {
        CanMode::Off => "closed",
        CanMode::Config => "config",
        CanMode::Normal => "normal",
        CanMode::Restricted => "restricted",
        CanMode::ListenOnly => "listen-only",
        CanMode::InternalLoopback => "internal-loopback",
        CanMode::ExternalLoopback => "external-loopback",
        _ => "other",
    }
}

/// The error state of a CAN port.
pub fn can_error_state(state: ErrorState) -> &'static str {
    match state {
        ErrorState::Stopped => "stopped",
        ErrorState::Active => "active",
        ErrorState::Warning => "warning",
        ErrorState::Passive => "passive",
        ErrorState::BusOff => "bus-off",
        _ => "other",
    }
}

/// What went wrong with a frame on a CAN bus.
pub fn can_error(error: ProtocolError) -> &'static str {
    match error {
        ProtocolError::Stuff => "stuff",
        ProtocolError::Form => "form",
        ProtocolError::Ack => "not acknowledged",
        ProtocolError::Bit1 => "sent 1, read 0",
        ProtocolError::Bit0 => "sent 0, read 1",
        ProtocolError::Crc => "crc",
        ProtocolError::Exception => "protocol exception",
        _ => "other",
    }
}
