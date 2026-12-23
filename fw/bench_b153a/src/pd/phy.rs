//! No USB PD PHY.

/// Asked by the release's `src/can/trim.rs` before a trim step.
pub fn transmits() -> bool {
    false
}
