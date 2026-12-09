//! The device contract of `portwright_api` 0.9.0, wire line w2.2, as firmware of portwright 0.29.0 runs it (CLI-66).
//!
//! A mock dongle built from it reports itself as `portwright_api` 0.9.0, so a host of a newer line meets a firmware
//! on an older line: its generated client is refused at link setup, a firmware update still works. In the real crate
//! both lines are versions of `portwright_api`; a workspace can't hold two versions of one crate, so the old one is
//! kept under its own name. Only `device.firmware`, `device.uid` and `device.boot` are here, at their paths of 0.9.0:
//! what a firmware update reaches.
#![no_std]

use ww_api::prelude::*;

/// Portwright on wire line 2: the device level only.
#[ww_api_root]
pub trait PortwrightApi {
    /// Device contract.
    ww_impl!(device: Device);
}

/// The part of 0.9.0's device contract a firmware update uses.
#[ww_trait]
pub trait Device {
    /// Firmware name, version, git, build id.
    ww_impl!(firmware: ww_firmware_info::FirmwareInfo);
    /// STM32 96-bit unique id.
    ww_impl!(uid: ww_uid::Uid);
    /// `reboot(Updater)` goes to the STM32 ROM bootloader.
    ww_impl!(boot: ww_dfu::BootControl);
}
