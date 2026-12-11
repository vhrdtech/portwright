//! The plug SBU lines (API-14): which function holds them, the cable orientation read from their idle levels
//! (FW-70 for SWD, FW-7 for the UART), the pins of `uart[0]` and when it may drive them.
//!
//! **One function at a time.** SWD, the plug GPIO bank, `uart[0]` (and later I2C) each take the SBU pins through the
//! claim table ([`Claims`]): [`take`] gives them to a function while they are free and names the holder while
//! another one has them, so its request answers `InUse`. [`function`] reads `sbu.function` from the same table, so
//! there is one record of who has SBU. [`release`] frees them all: the firmware puts every SBU pin to Hi-Z first,
//! and a new function starts only from there.
//!
//! **SWD orientation.** A target with a debug-accessory SBU mux (B129A) routes its SWD pins to SBU once both plug CC
//! lines are driven high: SWCLK on SBU1 and SWDIO on SBU2 of its receptacle. SWCLK has a pull-down (B129A: R28,
//! 10 kΩ, plus the MCU's own) and SWDIO a pull-up (the MCU's own). With the dongle's weak pull-ups on both SBU nets
//! the SWCLK net reads low and the SWDIO net high, so the net that reads low tells where SWCLK is.
//!
//! **UART.** `uart[0]` runs on the B side of the TXS0102 level shifter (hw_b153a.md §8): USART3 with TX on PB8
//! (SBU1 net) and RX on PB9 (SBU2 net), and its CR2.SWAP for a swapped cable. The monitor receives both lines at
//! once: USART1_RX on PB7 (SBU1 net) and USART3_RX on PB9 (SBU2 net). While the shifter is on (OE high), PA0 / PA1
//! on its A side stay inputs.

use crate::pins::{Claims, Holder};
use portwright_api::{McuPin, Orientation, SbuFunction};

const fn pin(port: portwright_api::GpioPort, pin: u8) -> McuPin {
    McuPin { port, pin }
}

/// SBU1 net, A side of the level shifter, straight to the plug.
pub const SBU1: McuPin = pin(portwright_api::GpioPort::A, 1);
/// SBU2 net, A side of the level shifter.
pub const SBU2: McuPin = pin(portwright_api::GpioPort::A, 0);
/// SBU1 net, B side: USART3_TX (AF4), or its RX with CR2.SWAP.
pub const SBU1_VT_USART3: McuPin = pin(portwright_api::GpioPort::B, 8);
/// SBU2 net, B side: USART3_RX (AF4), or its TX with CR2.SWAP.
pub const SBU2_VT_USART3: McuPin = pin(portwright_api::GpioPort::B, 9);
/// SBU1 net, B side: USART1_RX (AF0), the monitor's line A.
pub const SBU1_VT_USART1: McuPin = pin(portwright_api::GpioPort::B, 7);
/// The level shifter's output enable (SBU_OE).
pub const SBU_OE: McuPin = pin(portwright_api::GpioPort::B, 2);
/// The switched 3K3 pull-ups to V_SBU (SBU_PU_EN).
pub const SBU_PU_EN: McuPin = pin(portwright_api::GpioPort::C, 15);

/// The functions that sit on the SBU lines, what [`release`] frees.
pub const HOLDERS: [Holder; 6] = [
    Holder::Swd,
    Holder::SwdCc,
    Holder::PlugSbu,
    Holder::SbuUart,
    Holder::SbuI2c,
    Holder::SbuUsb,
];

/// Who has the SBU lines now (`sbu.function`), from the holder of the SBU nets' pins.
pub fn function(claims: &Claims) -> SbuFunction {
    for p in [SBU1, SBU2, SBU1_VT_USART3, SBU2_VT_USART3] {
        match claims.holder(p) {
            Some(Holder::Swd) => return SbuFunction::Swd,
            Some(Holder::PlugSbu) => return SbuFunction::Gpio,
            Some(Holder::SbuUart) => {
                return SbuFunction::Uart {
                    owner: portwright_api::UartOwner::WireWeaver,
                };
            }
            Some(Holder::SbuI2c) => return SbuFunction::I2c,
            Some(Holder::SbuUsb) => return SbuFunction::Usb,
            _ => {}
        }
    }
    SbuFunction::Off
}

/// Gives the SBU lines to `holder` while they are free (or its own already). Else they stay as they are and the
/// error is the function that has them, for `InUse`.
pub fn take(claims: &mut Claims, holder: Holder) -> Result<(), Holder> {
    debug_assert!(HOLDERS.contains(&holder), "not an SBU function");
    claims.claim(holder)
}

/// Frees the SBU lines from whichever function has them. The pins themselves are the caller's to put to Hi-Z first.
pub fn release(claims: &mut Claims) {
    for h in HOLDERS {
        claims.release(h);
    }
}

/// Whether `sbu.pullups` may change now: `Err` names the holder of SBU_PU_EN (an SWD session keeps it low).
pub fn pullups_free(claims: &Claims) -> Result<(), Holder> {
    match claims.holder(SBU_PU_EN) {
        Some(h) => Err(h),
        None => Ok(()),
    }
}

/// The orientation from the levels of the dongle's SBU1 net (PA1) and SBU2 net (PA0), read with pull-ups while
/// the plug CC is driven. `None` when both read alike: no target, a target without power or without the SWCLK
/// pull-down, or a mux that did not switch.
pub fn orientation_from_levels(sbu1_high: bool, sbu2_high: bool) -> Option<Orientation> {
    match (sbu1_high, sbu2_high) {
        // SWCLK (low) on SBU1: the target's SBU1 is the dongle's SBU1
        (false, true) => Some(Orientation::Normal),
        // SWCLK on the dongle's SBU2: the plug went in the other way round
        (true, false) => Some(Orientation::Swapped),
        (true, true) | (false, false) => None,
    }
}

/// The orientation of a UART on SBU from the idle levels of the SBU1 and SBU2 nets, read on PA1 / PA0 with
/// pull-downs and the level shifter off. A powered DUT holds its TX high when idle, and that is the dongle's RX:
/// SBU2 in [`Orientation::Normal`], SBU1 swapped. `None` when both read alike: no DUT, an unpowered one, a DUT that
/// pulls its RX up as hard, or one sending at that moment.
pub fn uart_orientation_from_idle(sbu1_high: bool, sbu2_high: bool) -> Option<Orientation> {
    // the same table as SWD's for another reason: the high line is the DUT's TX there, SWDIO here
    orientation_from_levels(sbu1_high, sbu2_high)
}

/// The orientation in use for `setting` (`plug.orientation`): `Auto` takes what was `detected`, `Normal` when
/// nothing was.
pub fn resolve(setting: Orientation, detected: Option<Orientation>) -> Orientation {
    match setting {
        Orientation::Auto => match detected {
            Some(Orientation::Swapped) => Orientation::Swapped,
            _ => Orientation::Normal,
        },
        o => o,
    }
}

/// `uart[0]`'s USART3 set-up for an orientation in use.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct UartPins {
    /// CR2.SWAP: TX on the SBU2 net, RX on SBU1.
    pub swap: bool,
    /// The pin that sends.
    pub tx: McuPin,
    /// The pin that receives.
    pub rx: McuPin,
    /// The A side pin of the RX net: what reads the DUT's TX idle level while the shifter is off.
    pub rx_direct: McuPin,
}

/// The USART3 pins for `orientation` (`Auto` resolved first, see [`resolve`]; taken as `Normal` here).
pub const fn uart_pins(orientation: Orientation) -> UartPins {
    match orientation {
        Orientation::Swapped => UartPins {
            swap: true,
            tx: SBU2_VT_USART3,
            rx: SBU1_VT_USART3,
            rx_direct: SBU1,
        },
        Orientation::Normal | Orientation::Auto => UartPins {
            swap: false,
            tx: SBU1_VT_USART3,
            rx: SBU2_VT_USART3,
            rx_direct: SBU2,
        },
    }
}

/// What tells that the DUT has power, for `prevent_back_feed`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DutPower {
    /// Plug VBUS is on (`plug.vbus` reads `On`).
    pub plug_vbus: bool,
    /// The DUT's TX idled high at `configure`: it has a supply of its own.
    pub own_supply: bool,
}

/// Whether `uart[0]` may drive the SBU lines (the level shifter on): always without `prevent_back_feed`, else only
/// while the DUT has power. Otherwise the shifter stays off and nothing on SBU is driven: an idle-high TX and the
/// shifter's 10K pull-ups would feed an unpowered DUT through its pins.
pub const fn may_drive(prevent_back_feed: bool, power: DutPower) -> bool {
    !prevent_back_feed || power.plug_vbus || power.own_supply
}

/// Longest `uart[0].send_break`, in ms: longer is `Refused`.
pub const BREAK_MS_MAX: u32 = 5_000;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Revision;

    /// One SBU function each, as the firmware takes them.
    const FUNCTIONS: [(Holder, SbuFunction); 5] = [
        (Holder::Swd, SbuFunction::Swd),
        (Holder::PlugSbu, SbuFunction::Gpio),
        (
            Holder::SbuUart,
            SbuFunction::Uart {
                owner: portwright_api::UartOwner::WireWeaver,
            },
        ),
        (Holder::SbuI2c, SbuFunction::I2c),
        (Holder::SbuUsb, SbuFunction::Usb),
    ];

    #[test]
    fn swclk_low_on_sbu1_is_normal() {
        assert_eq!(
            orientation_from_levels(false, true),
            Some(Orientation::Normal)
        );
    }

    #[test]
    fn swclk_low_on_sbu2_is_swapped() {
        assert_eq!(
            orientation_from_levels(true, false),
            Some(Orientation::Swapped)
        );
    }

    #[test]
    fn both_alike_is_unknown() {
        // both high: nothing pulls down (no target, mux open); both low: no pull-ups win (unpowered target)
        assert_eq!(orientation_from_levels(true, true), None);
        assert_eq!(orientation_from_levels(false, false), None);
    }

    #[test]
    fn free_lines_are_off_and_taken_by_any_function() {
        for (holder, f) in FUNCTIONS {
            let mut c = Claims::boot(Revision::A);
            assert_eq!(function(&c), SbuFunction::Off);
            assert_eq!(take(&mut c, holder), Ok(()));
            assert_eq!(function(&c), f);
            // taking again is fine
            assert_eq!(take(&mut c, holder), Ok(()));
            assert_eq!(function(&c), f);
        }
    }

    #[test]
    fn a_held_line_is_in_use_for_every_other_function() {
        for (holder, f) in FUNCTIONS {
            for (other, _) in FUNCTIONS.iter().filter(|(o, _)| *o != holder) {
                let mut c = Claims::boot(Revision::A);
                take(&mut c, holder).unwrap();
                assert_eq!(
                    take(&mut c, *other),
                    Err(holder),
                    "{other:?} over {holder:?}"
                );
                // nothing moved
                assert_eq!(function(&c), f);
            }
        }
    }

    #[test]
    fn release_frees_from_every_state() {
        let mut states = [None; 5];
        for (i, (h, _)) in FUNCTIONS.iter().enumerate() {
            states[i] = Some(*h);
        }
        for state in states {
            let mut c = Claims::boot(Revision::A);
            if let Some(h) = state {
                take(&mut c, h).unwrap();
            }
            release(&mut c);
            assert_eq!(function(&c), SbuFunction::Off);
            assert_eq!(
                c,
                Claims::boot(Revision::A),
                "only the boot functions keep pins"
            );
            // and every function can start from there
            for (h, f) in FUNCTIONS {
                let mut next = c;
                take(&mut next, h).unwrap();
                assert_eq!(function(&next), f);
            }
        }
    }

    #[test]
    fn release_frees_the_swd_cc_drive_too() {
        let mut c = Claims::boot(Revision::A);
        c.claim(Holder::Swd).unwrap();
        c.claim(Holder::SwdCc).unwrap();
        release(&mut c);
        assert_eq!(c, Claims::boot(Revision::A));
    }

    #[test]
    fn pullups_are_kept_by_an_swd_session_only() {
        let mut c = Claims::boot(Revision::A);
        assert_eq!(pullups_free(&c), Ok(()));
        take(&mut c, Holder::SbuUart).unwrap();
        assert_eq!(pullups_free(&c), Ok(()));
        release(&mut c);
        take(&mut c, Holder::Swd).unwrap();
        assert_eq!(pullups_free(&c), Err(Holder::Swd));
    }

    #[test]
    fn uart_idle_high_line_is_the_receive_line() {
        assert_eq!(
            uart_orientation_from_idle(false, true),
            Some(Orientation::Normal)
        );
        assert_eq!(
            uart_orientation_from_idle(true, false),
            Some(Orientation::Swapped)
        );
        assert_eq!(uart_orientation_from_idle(true, true), None);
        assert_eq!(uart_orientation_from_idle(false, false), None);
    }

    #[test]
    fn auto_resolves_to_detected_or_normal() {
        use Orientation::*;
        assert_eq!(resolve(Auto, Some(Swapped)), Swapped);
        assert_eq!(resolve(Auto, Some(Normal)), Normal);
        assert_eq!(resolve(Auto, None), Normal);
        assert_eq!(resolve(Normal, Some(Swapped)), Normal);
        assert_eq!(resolve(Swapped, None), Swapped);
    }

    #[test]
    fn swapped_uart_sends_on_sbu2() {
        let n = uart_pins(Orientation::Normal);
        assert_eq!(
            (n.swap, n.tx, n.rx, n.rx_direct),
            (false, SBU1_VT_USART3, SBU2_VT_USART3, SBU2)
        );
        let s = uart_pins(Orientation::Swapped);
        assert_eq!(
            (s.swap, s.tx, s.rx, s.rx_direct),
            (true, SBU2_VT_USART3, SBU1_VT_USART3, SBU1)
        );
    }

    #[test]
    fn uart_pins_are_held_by_the_uart() {
        for p in [
            SBU1,
            SBU2,
            SBU_OE,
            SBU1_VT_USART3,
            SBU2_VT_USART3,
            SBU1_VT_USART1,
        ] {
            assert!(
                crate::pins::holder_pins(Holder::SbuUart, Revision::A).contains(&p),
                "{p:?}"
            );
        }
        // the pull-ups are `sbu.pullups`' own
        assert!(!crate::pins::holder_pins(Holder::SbuUart, Revision::A).contains(&SBU_PU_EN));
    }

    #[test]
    fn back_feed_guard_drives_only_a_powered_dut() {
        let off = DutPower::default();
        assert!(!may_drive(true, off));
        assert!(may_drive(false, off));
        let vbus = DutPower {
            plug_vbus: true,
            ..off
        };
        let own = DutPower {
            own_supply: true,
            ..off
        };
        assert!(may_drive(true, vbus));
        assert!(may_drive(true, own));
    }
}
