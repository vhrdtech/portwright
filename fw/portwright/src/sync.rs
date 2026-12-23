//! Portwright's shared clock (DEV-13, FW-44): host steer points discipline the local clock onto UTC, so the status
//! LEDs (`src/led.rs`) breathe and blink in phase with other boards on the same host. Steered and served as the API
//! (`clock`, `ww_timebase::Clock`) by `src/ww/clock.rs`; this module only holds the driver-level static, as
//! `src/led.rs` holds `LEDS` for the indication.
//!
//! No sync line (nothing to lock to on this board) and no oscillator backend: one step of Portwright's HSI16
//! trim is 0.3 %, far too coarse to follow a clock (decided 21 Oct 2026). Feature `can` trims it, but only into CAN's
//! tolerance (`src/can/trim.rs`).

/// The board's shared clock, read by the LED task every tick and steered from `clock.steer` (`src/ww/clock.rs`).
pub static SYNC: bedrock_sync::Sync = bedrock_sync::Sync::new(bedrock_sync::Config::DEFAULT);
