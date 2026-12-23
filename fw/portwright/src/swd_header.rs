//! The lines of an SWD session on the header J701 (FW-116), for `src/swd.rs`: H1 is SWCLK, H2 is SWDIO, H3 the target's
//! reset.
//!
//! The lines have pass FETs and no direction pin, so SWDIO turns round with the MCU's pin alone, and the bit loops of
//! the plug run here as they are. H1 / H2 come from `uart[1]` for the session ([`pins::header_take`]) and go back to
//! it. H3 is taken only when the debugger first pulls the reset low, and kept until the session ends: a header
//! without a reset wire leaves it to another function.
//!
//! Below 3.0 V the pull-ups on the MCU's side are on for the session (`sbu_path::header_swd`). Between two accesses
//! H1 and H2 are low, so an unpowered target gets no current from them then.

use embassy_stm32::pac::GPIOB;
use embassy_stm32::pac::gpio::vals;
use portwright_api::McuPin;
use portwright_board::header;
use portwright_board::pins::{Holder, MODE_ANALOG, MODE_OUTPUT, PinWrite};

use crate::{pins, sbu_path, swd, vio};

pub const SWCLK: McuPin = header::H1;
pub const SWDIO: McuPin = header::H2;
const NRESET: McuPin = header::H3;

/// Drive strength of SWCLK and SWDIO: OSPEEDR 1, as on the plug.
const SPEED: vals::Ospeedr = vals::Ospeedr::MediumSpeed;
/// PUPDR: pull-up.
const PULL_UP: u8 = 1;

const RELEASED: PinWrite = PinWrite {
    output: None,
    open_drain: false,
    pull: 0,
    af: None,
    mode: MODE_ANALOG,
};

/// Takes H1 / H2 and drives both low. `Err` names the function that has them.
pub async fn take() -> Result<(), Holder> {
    pins::header_take(Holder::HeaderSwd).await?;
    set_speed(SPEED);
    for pin in [SWCLK, SWDIO] {
        pins::write(
            pin,
            PinWrite {
                output: Some(false),
                mode: MODE_OUTPUT,
                ..RELEASED
            },
        );
    }
    sbu_path::header_swd(true);
    Ok(())
}

/// Lets go of the lines: `uart[1]` gets H1 / H2 back. Does nothing without a session here.
pub fn let_go() {
    if pins::holds(Holder::HeaderSwd) {
        // H3 only when the session took it
        let last = if pins::holds(Holder::HeaderSwdReset) {
            NRESET
        } else {
            SWDIO
        };
        critical_section::with(|_| {
            sbu_path::pins_analog(SWCLK.pin as usize..=last.pin as usize);
        });
        pins::release(Holder::HeaderSwdReset);
        sbu_path::header_swd(false);
        set_speed(vals::Ospeedr::LowSpeed);
        pins::header_give_back();
    }
}

/// The session holds both lines.
fn set_speed(speed: vals::Ospeedr) {
    critical_section::with(|_| {
        GPIOB.ospeedr().modify(|w| {
            w.set_ospeedr(SWCLK.pin as usize, speed);
            w.set_ospeedr(SWDIO.pin as usize, speed);
        });
    });
}

/// Takes H3 for the target's reset, released: open drain with the MCU's pull-up, so a line without a wire reads high.
/// `false` without a session here, and while another function has H3 (counted).
pub fn take_reset() -> bool {
    if !pins::holds(Holder::HeaderSwd) {
        return false;
    }
    if pins::holds(Holder::HeaderSwdReset) {
        return true;
    }
    if let Err(d) = pins::claim(Holder::HeaderSwdReset) {
        return swd::refused(d);
    }
    set_reset(true);
    true
}

/// Lets go of the reset (`high`) or pulls it low, once it is taken.
pub fn set_reset(high: bool) {
    if pins::holds(Holder::HeaderSwdReset) {
        pins::write(
            NRESET,
            PinWrite {
                output: Some(high),
                open_drain: true,
                pull: PULL_UP,
                mode: MODE_OUTPUT,
                ..RELEASED
            },
        );
    }
}

/// The level of the reset line: high while it is not taken, as on the plug.
pub fn reset_high() -> bool {
    !pins::holds(Holder::HeaderSwdReset) || sbu_path::is_high(NRESET)
}

/// SWDIO, `None` while VIO is off or no session has the lines.
pub fn swdio() -> Option<sbu_path::Swdio> {
    // built only then: a drop drives the pin
    (vio::line_mv() != 0 && pins::holds(Holder::HeaderSwd))
        .then(|| sbu_path::Swdio::new(SWDIO, None))
}
