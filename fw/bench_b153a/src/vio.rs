//! No level-shifter supply on rev A: every change is refused.

use portwright_api::Cause;
use wire_weaver::prelude::*;

use crate::expander::ExpanderDown;

/// What the serial port sees, so that its loopback opens. No pin has it.
const LOOPBACK_MV: u16 = 3300;

pub fn check_on() -> Result<(), CommonError<'static, Cause>> {
    Err(refused())
}

/// The refusal of everything rev A does not have.
pub fn refused() -> CommonError<'static, Cause> {
    crate::ww::expander_down(ExpanderDown)
}

pub fn level() -> Result<u16, CommonError<'static, Cause>> {
    Ok(0)
}

pub fn line_mv() -> u16 {
    LOOPBACK_MV
}

pub fn poll() -> Option<u32> {
    None
}

pub fn safe_state() {}

pub fn set(level_mv: Option<u16>) -> Result<(), ExpanderDown> {
    level_mv.map_or(Ok(()), |_| Err(ExpanderDown))
}

pub async fn start(_level_mv: u16) {}
