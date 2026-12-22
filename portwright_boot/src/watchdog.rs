//! The independent watchdog (IWDG): the boot page starts it right before the firmware, which feeds it, so a firmware
//! that hangs is reset, and one that hangs as it starts is a failed start (FW-45).
//!
//! - Every firmware of layout [`crate::image::LAYOUT`] feeds it, every [`FEED_EVERY_S`]. Only a reset stops it.
//! - It never runs in a planned visit to the ROM bootloader. The ROM would refresh it (AN2606 rev 71 table 112).
//! - It stands still while a debugger halts the core (`DBG_IWDG_STOP`, RM0444 40.10.3).

/// `IWDG_KR`: takes one of the keys below.
pub const IWDG_KR: u32 = 0x4000_3000;
/// `IWDG_PR`, writable after [`KEY_ACCESS`].
pub const IWDG_PR: u32 = 0x4000_3004;

pub const KEY_START: u32 = 0xCCCC;
pub const KEY_ACCESS: u32 = 0x5555;
pub const KEY_FEED: u32 = 0xAAAA;

/// `IWDG_PR`: the 32 kHz LSI divided by 64.
pub const PRESCALER: u32 = 4;
/// `IWDG_RLR` stays at its reset value, 4096 counts: 8.2 s without a feed.
pub const TIMEOUT_MS: u32 = 4096 * 64 / 32;
/// How often the firmware feeds it.
pub const FEED_EVERY_S: u64 = 1;

// a hang as the firmware starts is a failed start: the reset comes before the healthy mark
const _: () = assert!((TIMEOUT_MS as u64) < crate::HEALTHY_AFTER_S * 1000);
