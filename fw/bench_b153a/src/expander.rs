//! Rev A has no I/O expander. "Up" lets the serial port open, which is a loopback here ([`crate::sbu_uart`]); the
//! switches that rev B has behind the expander refuse in their own modules.

#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
pub struct ExpanderDown;

pub fn check_up() -> Result<(), ExpanderDown> {
    Ok(())
}

pub fn sense_sbu(_on: bool) {}

pub fn sbu_open_ms() -> Option<u32> {
    None
}
