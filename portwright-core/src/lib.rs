//! Host library for Portwright dongles: enumeration and selection ([device]), the generated `portwright_api` client
//! ([client]) and a typed facade per level of the API tree ([levels]) for the CLI, the GUI and the Python
//! bindings. With the `mock` feature, [mock] serves `PortwrightApi` in the same process, as the test double.

// the update of a mock dongle nests the client's, the server's and the ROM's futures deeper than the default 128
#![recursion_limit = "256"]

pub mod adc;
pub mod any_line;
pub mod can;
pub mod client;
pub mod config;
pub mod console;
#[cfg(feature = "elf")]
pub mod counters;
#[cfg(feature = "elf")]
pub mod crash;
pub mod debug;
pub mod device;
pub mod device_time;
pub mod error;
pub mod first_flash;
pub mod image;
pub mod levels;
pub mod lock;
#[cfg(feature = "elf")]
pub mod log;
pub mod meter_calibration;
pub mod meter_readings;
pub mod meter_trace;
pub mod mismatch;
#[cfg(feature = "mock")]
pub mod mock;
pub mod names;
pub mod nets;
pub mod paced;
pub mod pd;
pub mod pin_watch;
pub mod power_on;
pub mod release;
pub mod signature;
pub mod swd_memtest;
pub mod target;
pub mod trace;
pub mod udev;
pub mod update;
pub mod usb;
pub mod variant;

pub use device::{DeviceEntry, Dongle, Selector, set_client_kind};
pub use error::{DeviceError, DeviceErrorKind, Error, Result};
pub use mismatch::{HostProgram, Mismatch};
pub use portwright_api as api;
pub use portwright_api_host::{action_refusal, vbus};
pub use wire_weaver_client::ClientKind;
pub use ww_gpio;
pub use ww_i2c;
pub use ww_indication;

pub use variant::FirmwareVariant;

/// Holds on `plug`, `vio` and `header` (API-88), taken with `dongle.client().plug().hold("name")`: the dongle
/// switches the level off when the program is gone. The lab firmware only.
///
/// `dongle.client().lifecycle()` shows who holds what, and stores what a person chose for [PLUG], [HEADER] or [VIO]
/// (FW-127).
pub mod hold {
    use wire_weaver::shrink_wrap::UNib32;
    pub use wire_weaver_client::Hold;
    pub use ww_client_server::hold::{HoldEnd, Millis};
    pub use ww_lifecycle::{ChoiceError, HoldTime, PathId, StoreState, WithoutHost};

    /// The path of `plug` in the API.
    pub const PLUG: [PathId; 1] = [PathId::new(UNib32(4))];
    /// The path of `header` in the API.
    pub const HEADER: [PathId; 1] = [PathId::new(UNib32(5))];
    /// The path of `vio` in the API.
    pub const VIO: [PathId; 1] = [PathId::new(UNib32(16))];

    /// `time` as the hold time that `lifecycle.set_level` takes.
    pub fn hold_time(time: Millis<u32>) -> HoldTime {
        HoldTime::new(UNib32(time.get()))
    }
}

/// Power into the DUT of a meter reading, in W: `vbus_in` x `current` (the device doesn't send it, it is exactly
/// this product; the U601 drop is not measured).
pub fn reading_power_w(r: &api::MeterReading) -> f64 {
    r.vbus_in.to_f64() * r.current.to_f64()
}
