//! The header's IO7 / IO8 (PB3 / PB4, API-16): `uart[1]` has them from boot, `i2c[1]` takes them when it becomes a
//! master and gives them back when it is disabled, `header.release_io` is called, or the dongle resets.
//!
//! The claim table ([`Claims`]) holds one record of who has the pins. [`take_i2c`] and [`give_back`] change it in
//! one step, so no other function sees the pins free in between, and [`function`] reads `header.io_function` from it.
//! The firmware stops or restarts the USART5 tasks according to what these return.

use crate::pins::{Claims, Holder};
use portwright_api::{GpioPort, HeaderFunction, McuPin};

/// IO7, header pin 1: USART5_TX, I2C3_SCL.
pub const IO7: McuPin = McuPin {
    port: GpioPort::B,
    pin: 3,
};
/// IO8, header pin 2: USART5_RX, I2C3_SDA.
pub const IO8: McuPin = McuPin {
    port: GpioPort::B,
    pin: 4,
};

/// Who has IO7 / IO8 now.
pub fn function(claims: &Claims) -> HeaderFunction {
    match claims.holder(IO7) {
        Some(Holder::HeaderI2c) => HeaderFunction::I2c,
        _ => HeaderFunction::Uart,
    }
}

/// What [`take_i2c`] did to the claim table.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Taken {
    /// `uart[1]` had the pins: the firmware stops it.
    FromUart,
    /// `i2c[1]` had them already.
    AlreadyHeld,
}

/// Gives IO7 / IO8 to `i2c[1]`. `Err` names the function that has a pin and is not `uart[1]`: the pins stay as
/// they are.
pub fn take_i2c(claims: &mut Claims) -> Result<Taken, Holder> {
    match claims.holder(IO7) {
        Some(Holder::HeaderI2c) => return Ok(Taken::AlreadyHeld),
        Some(Holder::HeaderUart) | None => {}
        Some(other) => return Err(other),
    }
    // the uart's claim goes only once the I2C claim can succeed
    let before = *claims;
    claims.release(Holder::HeaderUart);
    match claims.claim(Holder::HeaderI2c) {
        Ok(()) => Ok(Taken::FromUart),
        Err(other) => {
            *claims = before;
            Err(other)
        }
    }
}

/// Gives IO7 / IO8 back to `uart[1]`. `false` when `i2c[1]` did not have them (nothing to give back).
pub fn give_back(claims: &mut Claims) -> bool {
    if claims.holder(IO7) != Some(Holder::HeaderI2c) {
        return false;
    }
    claims.release(Holder::HeaderI2c);
    let again = claims.claim(Holder::HeaderUart);
    debug_assert!(again.is_ok(), "the header pins were free after i2c let go");
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uart_has_the_pins_at_boot() {
        assert_eq!(function(&Claims::boot()), HeaderFunction::Uart);
    }

    #[test]
    fn i2c_takes_them_from_the_uart_and_gives_them_back() {
        let mut c = Claims::boot();
        assert_eq!(take_i2c(&mut c), Ok(Taken::FromUart));
        assert_eq!(function(&c), HeaderFunction::I2c);
        assert_eq!(c.holder(IO8), Some(Holder::HeaderI2c));
        // PB1 is tied to IO7 and goes with them
        assert_eq!(
            c.holder(McuPin {
                port: GpioPort::B,
                pin: 1
            }),
            Some(Holder::HeaderI2c)
        );
        assert!(give_back(&mut c));
        assert_eq!(c, Claims::boot());
    }

    #[test]
    fn a_second_take_changes_nothing() {
        let mut c = Claims::boot();
        take_i2c(&mut c).unwrap();
        let held = c;
        assert_eq!(take_i2c(&mut c), Ok(Taken::AlreadyHeld));
        assert_eq!(c, held);
    }

    #[test]
    fn giving_back_without_holding_is_reported() {
        let mut c = Claims::boot();
        assert!(!give_back(&mut c));
        assert_eq!(c, Claims::boot());
    }
}
