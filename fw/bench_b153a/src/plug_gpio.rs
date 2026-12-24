//! `gpio.plug`: both lines analog, no other mode.

use portwright_api::{Cause, PinMode};
use portwright_board::sbu::gpio::PlugBank;
use wire_weaver::prelude::*;

use crate::vio::refused;

type Outcome = Result<(), CommonError<'static, Cause>>;

pub fn bank() -> PlugBank {
    PlugBank::new()
}

pub fn set(_index: usize, mode: PinMode, _level: Option<bool>) -> Outcome {
    match mode {
        PinMode::Analog => Ok(()),
        _ => Err(refused()),
    }
}

pub async fn settled(_index: usize) -> Outcome {
    Ok(())
}

pub fn path_ready() -> Outcome {
    Err(refused())
}

pub fn path_lost() -> bool {
    true
}

pub fn level(_index: usize) -> Result<bool, CommonError<'static, Cause>> {
    Ok(false)
}

pub fn set_output(_index: usize, _high: bool) -> Outcome {
    Err(refused())
}
