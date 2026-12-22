//! What a firmware update calls on a dongle on any wire line of `portwright_api` (CLI-66), at the paths of the real
//! API: `device.firmware`, `device.board`, `device.uid`, `device.boot` and `device.boot_page`.
//!
//! A mock dongle built from it says it is `portwright_api` on the line before or after the host's, so a host meets a
//! firmware on another line: its generated client is refused at link setup, a firmware update still works.
#![no_std]

use ww_api::prelude::*;

/// Portwright on the wire line before the host's: the device level only.
#[ww_api_root(wire = "w3.0")]
pub trait LineBefore {
    /// Device contract.
    ww_impl!(device: Device);
}

/// Portwright on the wire line after the host's.
#[ww_api_root(wire = "w5.0")]
pub trait LineAfter {
    /// Device contract.
    ww_impl!(device: Device);
}

/// The part of the device contract a firmware update uses.
#[ww_trait]
pub trait Device {
    /// Firmware name, version, git, build id.
    ww_impl!(firmware: ww_firmware_info::FirmwareInfo);
    /// Board name, revision and variant: a release is written only to the revision it is signed for (CLI-61).
    ww_impl!(board: ww_board_info::BoardInfo);
    /// STM32 96-bit unique id.
    ww_impl!(uid: ww_uid::Uid);
    /// `reboot(Updater)` goes to the STM32 ROM bootloader.
    ww_impl!(boot: ww_dfu::BootControl);
    /// The boot page in the first flash page: an update of a board without one is refused (FW-104).
    property!(ro boot_page: BootPage);
}

/// What the boot page says about itself, the shape of `portwright_api::BootPage`.
#[derive_shrink_wrap(
    borrowed,
    owned(feature = "std"),
    derive(Copy, Clone, Debug, PartialEq, Eq)
)]
pub struct BootPage {
    /// The flash layout it starts images of.
    pub layout: u16,
    /// Counted up with every change of the boot page program.
    pub version: u16,
}
