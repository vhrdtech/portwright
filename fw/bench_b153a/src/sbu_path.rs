//! No way to the plug's SBU lines: rev A's switch stays off.

use portwright_api::Cause;
use wire_weaver::prelude::*;

use crate::vio::refused;

pub fn check_supplies() -> Result<(), CommonError<'static, Cause>> {
    Err(refused())
}

pub fn set_pull_ups(on: bool) -> Result<(), CommonError<'static, Cause>> {
    if on { Err(refused()) } else { Ok(()) }
}

pub fn pull_ups() -> bool {
    false
}

pub fn route_usb(on: bool) -> Result<(), CommonError<'static, Cause>> {
    if on { Err(refused()) } else { Ok(()) }
}

pub async fn release_all() {}

pub fn safe_state() {}
