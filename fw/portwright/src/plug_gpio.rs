//! `gpio[0]`, SBU1 and SBU2 as GPIOs on the SBU path (FW-97). Which modes go together and what the pins do for them is
//! `portwright_board::sbu::gpio`, unit-tested on the host; this module keeps the bank and brings the path to it.
//!
//! The bank holds the SBU pins from the first mode out of analog until both lines are analog again.

use core::cell::Cell;

use cnt::cnt;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use portwright_api::{Cause, PinMode};
use portwright_board::pins::Holder;
use portwright_board::sbu::gpio::PlugBank;
use portwright_board::sbu::path::Status;
use wire_weaver::prelude::*;

use crate::sbu_path::{self, Source};
use crate::{pins, ww};

type Outcome = Result<(), CommonError<'static, Cause>>;

static BANK: Mutex<CriticalSectionRawMutex, Cell<PlugBank>> =
    Mutex::new(Cell::new(PlugBank::new()));

/// What the bank is asked for.
pub fn bank() -> PlugBank {
    BANK.lock(Cell::get)
}

/// Starts to bring line `index` to `mode`, with `level` in its output register.
pub fn set(index: usize, mode: PinMode, level: Option<bool>) -> Outcome {
    let bank = bank()
        .with(index, mode, level)
        .map_err(ww::common_error)
        .inspect_err(|_| {
            cnt!(gpio_plug_refused: u32);
        })?;
    if mode != PinMode::Analog {
        sbu_path::check_supplies()?;
        pins::claim(Holder::PlugSbu).map_err(ww::common_error)?;
    }
    BANK.lock(|b| b.set(bank));
    if bank.is_idle() {
        sbu_path::release(Holder::PlugSbu);
    } else {
        apply(&bank);
    }
    Ok(())
}

/// Waits until the path is as line `index` needs it. The line goes back to analog when it cannot be.
pub async fn settled(index: usize) -> Outcome {
    let there = sbu_path::ready().await;
    if there.is_err() {
        cnt!(gpio_plug_no_path: u32, warn);
        set(index, PinMode::Analog, None)?;
    }
    there
}

fn apply(bank: &PlugBank) {
    // the levels, before a line transmits them
    for (pin, write) in bank.push_pull_side() {
        sbu_path::write_pin(pin, write);
    }
    sbu_path::set_route(Holder::PlugSbu, bank.route(), Source::Output);
    // and the modes, once lines that no longer transmit let go
    for (pin, write) in bank
        .push_pull_side()
        .into_iter()
        .chain(bank.open_drain_side())
    {
        sbu_path::write_pin(pin, write);
    }
}

/// Whether the levels at the MCU are those of the lines now.
pub fn path_ready() -> Outcome {
    sbu_path::check()?;
    match sbu_path::status() {
        Status::Ready => Ok(()),
        _ => Err(CommonError::Busy),
    }
}

/// The path went down under the bank: the levels at the MCU are not those of the lines any more.
pub fn path_lost() -> bool {
    !matches!(sbu_path::status(), Status::Ready | Status::Changing)
}

/// The level of line `index`: low while it is analog, as a pin in that mode reads.
pub fn level(index: usize) -> Result<bool, CommonError<'static, Cause>> {
    if bank().mode(index) == PinMode::Analog {
        return Ok(false);
    }
    sbu_path::check()?;
    let (sbu1, sbu2) = sbu_path::levels();
    Ok(if index == 0 { sbu1 } else { sbu2 })
}

/// Sets the output register of line `index`: it shows once the line is an output.
pub fn set_output(index: usize, high: bool) -> Outcome {
    let bank = bank();
    // a line on its way takes the level along
    if bank.mode(index) != PinMode::Analog && sbu_path::status() != Status::Changing {
        sbu_path::check()?;
    }
    set(index, bank.mode(index), Some(high))
}

/// Both lines off, the pins given back.
pub fn release() {
    BANK.lock(|b| b.set(PlugBank::new()));
    sbu_path::release(Holder::PlugSbu);
}
