//! UCPD1 (receptacle, to the computer) and UCPD2 (plug, to the DUT) for the `debug` level (`ucpd`, `ucpd_role`,
//! API-18): which CC role a port may take on this board, and the UCPD_CR fields of a role (RM0444 §34.7.2).
//!
//! The receptacle's DBCC1 / DBCC2 are tied to its CC: the dead-battery Rd asks the computer for VBUS, and the firmware
//! hands it to UCPD1 as a sink at boot (notes_b153b.md N7). UCPD1 stays a sink: any other role takes the Rd away and
//! the computer drops VBUS within 20 us.
//!
//! The plug shows an Rp while it gives VBUS ([`plug_cr`], FW-74), as the plug of a USB-A to USB-C cable does with its
//! resistor from VBUS to A5 (USB Type-C R2.0 table 3-13). It is on A5 alone, the one CC
//! contact of a plug: B5 is VCONN, and an Rp there as well would make the plug a debug accessory. It says default USB
//! current, the lowest level: nothing on the board reads how much the receptacle carries. A sink attaches once it has
//! seen both Rp and VBUS for tCCDebounce, in either order.

use crate::pd::Rp;
use crate::pins::{Claims, Denied, Holder};
use portwright_api::{Cause, CcRole, UcpdPort};

/// UCPD_CR fields of a CC role.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RoleFields {
    /// ANAMODE: `true` sink (Rd), `false` source (Rp).
    pub sink: bool,
    /// ANASUBMODE: the Rp current, 1 default USB, 2 1.5 A, 3 3.0 A; 0 for a sink.
    pub rp: u8,
    /// CCENABLE: bit 0 the CC1 PHY, bit 1 CC2; 0 turns the CC PHY off (the role `Off`).
    pub ccenable: u8,
}

/// The UCPD_CR bits a role sets: CCENABLE 11:10, ANAMODE 9, ANASUBMODE 8:7 (RM0444 §34.7.2).
pub const CR_ROLE_MASK: u32 = 0b1_1111 << 7;

impl RoleFields {
    /// Whether the role turns the CC PHY on.
    pub const fn enabled(&self) -> bool {
        self.ccenable != 0
    }

    /// The fields in their UCPD_CR places, within [`CR_ROLE_MASK`].
    pub const fn cr(&self) -> u32 {
        ((self.ccenable as u32 & 3) << 10) | ((self.sink as u32) << 9) | ((self.rp as u32 & 3) << 7)
    }
}

/// UCPD_CR of the plug as a sink ([`crate::plug_sink`]): Rd on CC2, as [role_fields] gives it.
pub const PLUG_SINK_CR: u32 = RoleFields {
    sink: true,
    rp: 0,
    ccenable: cc_lines(UcpdPort::Ucpd2),
}
.cr();

/// UCPD_CR of the plug as the source of a debug accessory (USB Type-C 2.3, annex B): Rp at 3 A on A5. The 12K on B5
/// gives the lower level that tells the target the orientation (notes_b153b.md N4).
pub const DEBUG_ACCESSORY_CR: u32 = RoleFields {
    sink: false,
    rp: 3,
    ccenable: cc_lines(UcpdPort::Ucpd2),
}
.cr();

/// UCPD_CR of the plug while it gives VBUS: Rp for default USB current on A5.
pub const PLUG_SOURCE_CR: u32 = RoleFields {
    sink: false,
    rp: 1,
    ccenable: cc_lines(UcpdPort::Ucpd2),
}
.cr();

/// UCPD_CR of the plug as a PD source with `rp` on A5.
pub const fn source_cr(rp: Rp) -> u32 {
    RoleFields {
        sink: false,
        rp: match rp {
            Rp::DefaultUsb => 1,
            Rp::A1_5 => 2,
            Rp::A3_0 => 3,
        },
        ccenable: cc_lines(UcpdPort::Ucpd2),
    }
    .cr()
}

/// The role bits UCPD2 has by itself: [`PLUG_SOURCE_CR`] while the board gives the plug VBUS
/// ([`crate::plug_sink::PlugSink::gives_vbus`]), off otherwise. `None` while a function or a role of the `debug` level
/// has the plug's CC. It claims no pins, so it is never in the way of one, and is back when that one ends.
pub fn plug_cr(claims: &Claims, gives_vbus: bool) -> Option<u32> {
    let taken = [Holder::PdSource, Holder::SwdCc, Holder::Ucpd2]
        .into_iter()
        .any(|h| claims.holds_any(h));
    (!taken).then_some(if gives_vbus { PLUG_SOURCE_CR } else { 0 })
}

/// Whether UCPD_CR drives an Rp: a source with its CC PHY on.
pub const fn drives_rp(cr: u32) -> bool {
    (cr >> 10) & 3 != 0 && (cr >> 9) & 1 == 0
}

/// Why UCPD2 takes no role now, not even `Off`: the functions that drive it by themselves.
pub fn ucpd2_driver(claims: &Claims) -> Option<Holder> {
    [Holder::PdSource, Holder::SwdCc]
        .into_iter()
        .find(|h| claims.holds_any(*h))
}

/// The CC lines of `port` that reach a connector, as CCENABLE bits. UCPD2's CC1 is PD0, the red LED: the plug's A5 is
/// on CC2 (notes_b153b.md N4).
pub const fn cc_lines(port: UcpdPort) -> u8 {
    match port {
        UcpdPort::Ucpd1 => 0b11,
        UcpdPort::Ucpd2 => 0b10,
    }
}

/// The function that holds a port's CC pins while it has a role.
pub const fn holder(port: UcpdPort) -> Holder {
    match port {
        UcpdPort::Ucpd1 => Holder::Ucpd1,
        UcpdPort::Ucpd2 => Holder::Ucpd2,
    }
}

/// The CR fields of `role` on `port`, or why it is refused.
pub fn role_fields(port: UcpdPort, role: CcRole) -> Result<RoleFields, Denied> {
    let ccenable = cc_lines(port);
    if port == UcpdPort::Ucpd1 && role != CcRole::Rd {
        return Err(Denied::Refused(Cause::Ucpd1RdOnly));
    }
    let fields = match role {
        CcRole::Off => RoleFields {
            sink: false,
            rp: 0,
            ccenable: 0,
        },
        CcRole::Rd => RoleFields {
            sink: true,
            rp: 0,
            ccenable,
        },
        CcRole::Rp0A9 | CcRole::Rp1A5 | CcRole::Rp3A0 => RoleFields {
            sink: false,
            rp: match role {
                CcRole::Rp0A9 => 1,
                CcRole::Rp1A5 => 2,
                _ => 3,
            },
            ccenable,
        },
        #[allow(unreachable_patterns)] // a role of a newer host
        _ => {
            return Err(Denied::Invalid {
                arg: 1,
                reason: Cause::UnknownCcRole,
            });
        }
    };
    Ok(fields)
}

/// The role UCPD_CR holds, `None` for a combination [role_fields] never writes.
pub fn role_of(cr: u32) -> Option<CcRole> {
    let enabled = (cr >> 10) & 3;
    let sink = (cr >> 9) & 1 != 0;
    let rp = (cr >> 7) & 3;
    Some(match (enabled, sink, rp) {
        (0, _, _) => CcRole::Off,
        (_, true, _) => CcRole::Rd,
        (_, false, 1) => CcRole::Rp0A9,
        (_, false, 2) => CcRole::Rp1A5,
        (_, false, 3) => CcRole::Rp3A0,
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_boot_sink_is_the_rd_role() {
        let rd = role_fields(UcpdPort::Ucpd2, CcRole::Rd).unwrap();
        assert_eq!(PLUG_SINK_CR, rd.cr());
        assert_eq!(PLUG_SINK_CR, 0xA00);
    }

    #[test]
    fn a_debug_accessory_sees_the_strongest_rp() {
        let rp = role_fields(UcpdPort::Ucpd2, CcRole::Rp3A0).unwrap();
        assert_eq!(DEBUG_ACCESSORY_CR, rp.cr());
    }

    #[test]
    fn the_plug_shows_default_usb_current_while_it_gives_vbus() {
        let free = Claims::boot();
        let rp = role_fields(UcpdPort::Ucpd2, CcRole::Rp0A9).unwrap();
        assert_eq!(plug_cr(&free, true), Some(rp.cr()));
        assert_eq!(plug_cr(&free, false), Some(0));
    }

    #[test]
    fn whoever_has_the_plug_cc_keeps_it_and_the_rp_comes_back() {
        for h in [Holder::PdSource, Holder::SwdCc, Holder::Ucpd2] {
            let mut c = Claims::boot();
            c.claim(h).unwrap();
            assert_eq!(plug_cr(&c, true), None, "{h:?}");
            assert_eq!(plug_cr(&c, false), None, "{h:?}");
            c.release(h);
            assert_eq!(plug_cr(&c, true), Some(PLUG_SOURCE_CR), "{h:?}");
        }
    }

    #[test]
    fn only_a_source_drives_rp() {
        assert!(drives_rp(PLUG_SOURCE_CR));
        assert!(drives_rp(DEBUG_ACCESSORY_CR));
        assert!(!drives_rp(PLUG_SINK_CR), "a plug sink's Rd stays");
        assert!(!drives_rp(0));
    }

    #[test]
    fn no_role_goes_on_top_of_a_function_that_drives_ucpd2() {
        for h in [Holder::PdSource, Holder::SwdCc] {
            let mut c = Claims::boot();
            assert_eq!(ucpd2_driver(&c), None);
            c.claim(h).unwrap();
            assert_eq!(ucpd2_driver(&c), Some(h));
        }
        let mut c = Claims::boot();
        c.claim(Holder::Ucpd2).unwrap();
        assert_eq!(ucpd2_driver(&c), None, "a role follows a role");
    }

    #[test]
    fn ucpd1_stays_a_sink() {
        let sink = role_fields(UcpdPort::Ucpd1, CcRole::Rd).unwrap();
        // what the boot page wrote: the firmware's Rd role leaves no gap
        assert_eq!(sink.cr(), portwright_boot::ucpd::RECEPTACLE_SINK_CR);
        for role in [CcRole::Off, CcRole::Rp0A9, CcRole::Rp1A5, CcRole::Rp3A0] {
            assert!(matches!(
                role_fields(UcpdPort::Ucpd1, role),
                Err(Denied::Refused(_))
            ));
        }
    }

    #[test]
    fn fields_read_back_as_the_role() {
        for role in [
            CcRole::Off,
            CcRole::Rd,
            CcRole::Rp0A9,
            CcRole::Rp1A5,
            CcRole::Rp3A0,
        ] {
            let f = role_fields(UcpdPort::Ucpd2, role).unwrap();
            assert_eq!(f.cr() & !CR_ROLE_MASK, 0);
            assert_eq!(role_of(f.cr()), Some(role));
        }
        assert_eq!(role_of(1 << 10), None);
    }

    #[test]
    fn the_plug_role_leaves_the_led_pin_alone() {
        let ccenable = |port, role| role_fields(port, role).unwrap().ccenable;
        for role in [CcRole::Rd, CcRole::Rp3A0] {
            // CC2 only: UCPD2's CC1 is PD0, LED_RED
            assert_eq!(ccenable(UcpdPort::Ucpd2, role), 0b10);
        }
        assert_eq!(ccenable(UcpdPort::Ucpd1, CcRole::Rd), 0b11);
    }
}
