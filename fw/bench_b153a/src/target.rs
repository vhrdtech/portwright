//! No measurement of the target's level.

use embassy_time::Instant;
use portwright_api::Cause;
use portwright_board::vio::target::Target;
use wire_weaver::prelude::*;

pub fn measuring() -> bool {
    false
}

pub fn last() -> Target {
    Target::NOT_MEASURED
}

pub async fn detect() -> Result<Target, CommonError<'static, Cause>> {
    Err(crate::vio::refused())
}

pub fn now_ms() -> u32 {
    Instant::now().as_millis() as u32 // wraps, only differences are used
}
