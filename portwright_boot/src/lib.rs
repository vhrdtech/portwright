//! What the boot page, the firmware, the image stamp and `pw` agree on (FW-104).
//!
//! The boot page is a small program in the first 2 KiB of the flash (`fw/boot_page`). At every start it checks the
//! firmware image behind it and goes to the firmware or to the STM32 ROM bootloader. An update never writes it.
//!
//! - [`image`]: where things are in the flash, the header of a firmware image and its check.
//! - [`ucpd`]: the receptacle's Rd, which the boot page puts back.
//! - [`word`]: the boot word, a backup register that survives a reset.
//! - [`decide`]: where a start goes, as a pure function.
//! - [`watchdog`]: the watchdog the boot page starts and every firmware behind it feeds.
#![no_std]
#![forbid(unsafe_code)]

mod decide;
pub mod image;
pub mod ucpd;
pub mod watchdog;
pub mod word;

pub use decide::{Decision, Entry, ImageCheck, Next, decide};
pub use word::*;

/// The built boot page, all of page 0. `just boot-page` writes it.
#[cfg(feature = "page")]
pub const BOOT_PAGE: &[u8; image::BOOT_PAGE_BYTES as usize] = include_bytes!("../boot_page.bin");
