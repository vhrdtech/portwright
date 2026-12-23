//! The header's H1 / H2 (PB3 / PB4; API-16, API-15): `uart[1]` has them from boot. `i2c[1]`
//! takes them when it becomes a master, the GPIO bank `gpio[1]` when H1 or H2 leaves analog mode, an SWD session with
//! `swd.port` on the header when it starts (FW-116); each gives them back when it is done, `header.release_io` is called, or the dongle resets.
//!
//! The claim table ([`Claims`]) holds one record of who has the pins. [`take`] and [`give_back`] change it in one
//! step, so no other function sees the pins free in between, and [`function`] reads `header.io_function` from it.
//! The firmware stops or restarts the USART5 tasks according to what these return.

use crate::pins::{Claims, Holder};
use portwright_api::{GpioPort, HeaderFunction, McuPin};

/// H1: USART5_TX, I2C3_SCL, SPI1_SCK.
pub const H1: McuPin = McuPin {
    port: GpioPort::B,
    pin: 3,
};
/// H2: USART5_RX, I2C3_SDA, SPI1_MISO.
pub const H2: McuPin = McuPin {
    port: GpioPort::B,
    pin: 4,
};
/// H3: SPI1_MOSI, FDCAN2_RX, and the target's reset of an SWD session.
pub const H3: McuPin = McuPin {
    port: GpioPort::B,
    pin: 5,
};

/// Who has H1 / H2 now: the holder of H1, or of H2 when the bank holds only that one.
pub fn function(claims: &Claims) -> HeaderFunction {
    match claims.holder(H1) {
        Some(Holder::HeaderI2c) => HeaderFunction::I2c,
        Some(Holder::HeaderGpioH1H2) => HeaderFunction::Gpio,
        Some(Holder::HeaderSwd) => HeaderFunction::Swd,
        _ => HeaderFunction::Uart,
    }
}

/// The functions that take H1 / H2 from `uart[1]`.
const fn takes_the_bus(holder: Holder) -> bool {
    matches!(
        holder,
        Holder::HeaderI2c | Holder::HeaderGpioH1H2 | Holder::HeaderSwd
    )
}

/// What [`take`] did to the claim table.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Taken {
    /// `uart[1]` had the pins: the firmware stops it.
    FromUart,
    /// The function had them already.
    AlreadyHeld,
}

/// Gives H1 / H2 to `holder`: `i2c[1]` ([`Holder::HeaderI2c`]), the GPIO bank ([`Holder::HeaderGpioH1H2`]) or an SWD
/// session ([`Holder::HeaderSwd`]). `Err` names the function that has a pin and is not `uart[1]`, or `holder` itself
/// when it is none of these: the
/// pins stay as they are.
pub fn take(claims: &mut Claims, holder: Holder) -> Result<Taken, Holder> {
    if !takes_the_bus(holder) {
        return Err(holder);
    }
    match claims.holder(H1) {
        Some(h) if h == holder => return Ok(Taken::AlreadyHeld),
        Some(Holder::HeaderUart) | None => {}
        Some(other) => return Err(other),
    }
    // the uart's claim goes only once the new claim can succeed
    let before = *claims;
    claims.release(Holder::HeaderUart);
    match claims.claim(holder) {
        Ok(()) => Ok(Taken::FromUart),
        Err(other) => {
            *claims = before;
            Err(other)
        }
    }
}

/// Gives H1 / H2 back to `uart[1]` from whichever function took them with [`take`]. `false` when none did
/// (nothing to give back), and when `uart[1]` could not take them: it must not drive pins it does not hold.
pub fn give_back(claims: &mut Claims) -> bool {
    let Some(holder) = claims.holder(H1).filter(|h| takes_the_bus(*h)) else {
        return false;
    };
    claims.release(holder);
    claims.claim(Holder::HeaderUart).is_ok()
}

/// `holder` lets go of its pins once it is done with them: the GPIO bank's H1 / H2 go back to `uart[1]`, other pins
/// are free. `true` when `uart[1]` got its pins back (the firmware starts it again).
pub fn let_go(claims: &mut Claims, holder: Holder) -> bool {
    if holder == Holder::HeaderGpioH1H2 {
        return claims.holder(H1) == Some(holder) && give_back(claims);
    }
    claims.release(holder);
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    const PB1: McuPin = McuPin {
        port: GpioPort::B,
        pin: 1,
    };

    #[test]
    fn uart_has_the_pins_at_boot() {
        assert_eq!(function(&Claims::boot()), HeaderFunction::Uart);
    }

    #[test]
    fn i2c_takes_them_from_the_uart_and_gives_them_back() {
        let mut c = Claims::boot();
        assert_eq!(take(&mut c, Holder::HeaderI2c), Ok(Taken::FromUart));
        assert_eq!(function(&c), HeaderFunction::I2c);
        assert_eq!(c.holder(H2), Some(Holder::HeaderI2c));
        assert!(give_back(&mut c));
        assert_eq!(c, Claims::boot());
    }

    #[test]
    fn the_bus_leaves_pb1_to_h0() {
        let mut c = Claims::boot();
        assert_eq!(c.holder(PB1), None);
        assert_eq!(take(&mut c, Holder::HeaderGpioH1H2), Ok(Taken::FromUart));
        assert_eq!(c.holder(PB1), None);
        assert_eq!(c.claim(Holder::HeaderGpioH0), Ok(()));
        assert_eq!(c.holder(PB1), Some(Holder::HeaderGpioH0));
    }

    #[test]
    fn the_gpio_bank_takes_them_and_lets_go() {
        let mut c = Claims::boot();
        assert_eq!(take(&mut c, Holder::HeaderGpioH1H2), Ok(Taken::FromUart));
        assert_eq!(function(&c), HeaderFunction::Gpio);
        // i2c[1] can't have them while the bank does
        assert_eq!(take(&mut c, Holder::HeaderI2c), Err(Holder::HeaderGpioH1H2));
        assert!(let_go(&mut c, Holder::HeaderGpioH1H2));
        assert_eq!(c, Claims::boot());
        // the other bank pins are free once let go
        c.claim(Holder::HeaderGpioH3).unwrap();
        assert!(!let_go(&mut c, Holder::HeaderGpioH3));
        assert_eq!(c, Claims::boot());
    }

    #[test]
    fn swd_takes_them_and_leaves_h3_until_reset_is_used() {
        let mut c = Claims::boot();
        assert_eq!(take(&mut c, Holder::HeaderSwd), Ok(Taken::FromUart));
        assert_eq!(function(&c), HeaderFunction::Swd);
        assert_eq!(c.holder(H2), Some(Holder::HeaderSwd));
        for other in [Holder::HeaderI2c, Holder::HeaderGpioH1H2] {
            assert_eq!(take(&mut c, other), Err(Holder::HeaderSwd));
        }
        // H3 is another function's until the debugger resets the target
        assert_eq!(c.holder(H3), None);
        c.claim(Holder::HeaderGpioH3).unwrap();
        assert_eq!(c.claim(Holder::HeaderSwdReset), Err(Holder::HeaderGpioH3));
        c.release(Holder::HeaderGpioH3);
        c.claim(Holder::HeaderSwdReset).unwrap();
        assert_eq!(c.holder(H3), Some(Holder::HeaderSwdReset));
        c.release(Holder::HeaderSwdReset);
        assert!(give_back(&mut c));
        assert_eq!(c, Claims::boot());
    }

    #[test]
    fn swd_on_the_header_leaves_the_plug_to_others() {
        let mut c = Claims::boot();
        take(&mut c, Holder::HeaderSwd).unwrap();
        assert_eq!(c.claim(Holder::SbuUart), Ok(()));
        assert_eq!(c.claim(Holder::PdSource), Ok(()));
    }

    #[test]
    fn only_bus_functions_take_the_bus() {
        let mut c = Claims::boot();
        assert_eq!(
            take(&mut c, Holder::HeaderGpioH0),
            Err(Holder::HeaderGpioH0)
        );
        assert_eq!(c, Claims::boot());
    }

    #[test]
    fn a_second_take_changes_nothing() {
        let mut c = Claims::boot();
        take(&mut c, Holder::HeaderI2c).unwrap();
        let held = c;
        assert_eq!(take(&mut c, Holder::HeaderI2c), Ok(Taken::AlreadyHeld));
        assert_eq!(c, held);
    }

    #[test]
    fn giving_back_without_holding_is_reported() {
        let mut c = Claims::boot();
        assert!(!give_back(&mut c));
        assert!(!let_go(&mut c, Holder::HeaderGpioH1H2));
        assert_eq!(c, Claims::boot());
    }
}
