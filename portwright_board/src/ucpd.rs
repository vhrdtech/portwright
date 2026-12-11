//! UCPD1 (receptacle, to the computer) and UCPD2 (plug, to the DUT) for the `debug` level (`ucpd`, `ucpd_role`,
//! API-18): which CC role a port may take on this board, and the UCPD_CR fields of a role (RM0444 §34.7.2).
//!
//! Rev A has no Rd of its own on the receptacle and no OVP on CC (hw_b153a.md §0, §4, §14): UCPD1 stays off for
//! normal use and may only be a sink (Rd) for PD tests. An Rp there would present a source to the computer.
//!
//! Rev B ties DBCC1 / DBCC2 to the receptacle CC: its dead-battery Rd asks the computer for VBUS, and the firmware
//! hands it to UCPD1 as a sink at boot (notes_b153b.md N7). UCPD1 stays a sink: any other role takes the Rd away
//! and the computer drops VBUS within 20 us.

use crate::Revision;
use crate::pins::{Denied, Holder};
use portwright_api::{CcRole, UcpdPort};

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

/// The CC lines of `port` that reach a connector on a board of revision `rev`, as CCENABLE bits. UCPD2's CC1 is PD0,
/// the red LED on rev B: the plug's A5 is on CC2 there (notes_b153b.md N4).
pub const fn cc_lines(port: UcpdPort, rev: Revision) -> u8 {
    match (port, rev) {
        (UcpdPort::Ucpd2, Revision::B) => 0b10,
        _ => 0b11,
    }
}

/// The function that holds a port's CC pins while it has a role.
pub const fn holder(port: UcpdPort) -> Holder {
    match port {
        UcpdPort::Ucpd1 => Holder::Ucpd1,
        UcpdPort::Ucpd2 => Holder::Ucpd2,
    }
}

/// The CR fields of `role` on `port` on a board of revision `rev`, or why it is refused.
pub fn role_fields(port: UcpdPort, role: CcRole, rev: Revision) -> Result<RoleFields, Denied> {
    let ccenable = cc_lines(port, rev);
    if rev == Revision::B && port == UcpdPort::Ucpd1 && role != CcRole::Rd {
        return Err(Denied::Refused(
            "UCPD1's Rd keeps the computer's VBUS on (rev B)",
        ));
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
        CcRole::Rp0A9 | CcRole::Rp1A5 | CcRole::Rp3A0 => {
            if rev == Revision::A && port == UcpdPort::Ucpd1 {
                return Err(Denied::Refused(
                    "Rp on UCPD1 presents a source to the computer (rev A)",
                ));
            }
            RoleFields {
                sink: false,
                rp: match role {
                    CcRole::Rp0A9 => 1,
                    CcRole::Rp1A5 => 2,
                    _ => 3,
                },
                ccenable,
            }
        }
        #[allow(unreachable_patterns)] // a role of a newer host
        _ => {
            return Err(Denied::Invalid {
                arg: 1,
                reason: "unknown CC role",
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
    fn rev_a_ucpd1_is_off_or_sink() {
        for role in [CcRole::Off, CcRole::Rd] {
            assert!(role_fields(UcpdPort::Ucpd1, role, Revision::A).is_ok());
        }
        for role in [CcRole::Rp0A9, CcRole::Rp1A5, CcRole::Rp3A0] {
            assert!(matches!(
                role_fields(UcpdPort::Ucpd1, role, Revision::A),
                Err(Denied::Refused(r)) if r.len() <= 64
            ));
            assert!(role_fields(UcpdPort::Ucpd2, role, Revision::A).is_ok());
        }
    }

    #[test]
    fn rev_b_ucpd1_stays_a_sink() {
        assert!(role_fields(UcpdPort::Ucpd1, CcRole::Rd, Revision::B).is_ok());
        for role in [CcRole::Off, CcRole::Rp0A9, CcRole::Rp1A5, CcRole::Rp3A0] {
            assert!(matches!(
                role_fields(UcpdPort::Ucpd1, role, Revision::B),
                Err(Denied::Refused(r)) if r.len() <= 64
            ));
        }
    }

    #[test]
    fn fields_read_back_as_the_role() {
        for rev in [Revision::A, Revision::B] {
            for role in [
                CcRole::Off,
                CcRole::Rd,
                CcRole::Rp0A9,
                CcRole::Rp1A5,
                CcRole::Rp3A0,
            ] {
                let f = role_fields(UcpdPort::Ucpd2, role, rev).unwrap();
                assert_eq!(f.cr() & !CR_ROLE_MASK, 0);
                assert_eq!(role_of(f.cr()), Some(role));
            }
        }
        assert_eq!(role_of(1 << 10), None);
    }

    #[test]
    fn rev_b_plug_role_leaves_the_led_pin_alone() {
        for role in [CcRole::Rd, CcRole::Rp3A0] {
            // CC2 only: UCPD2's CC1 is PD0, LED_RED
            assert_eq!(
                role_fields(UcpdPort::Ucpd2, role, Revision::B)
                    .unwrap()
                    .ccenable,
                0b10
            );
            assert_eq!(
                role_fields(UcpdPort::Ucpd2, role, Revision::A)
                    .unwrap()
                    .ccenable,
                0b11
            );
        }
        assert_eq!(
            role_fields(UcpdPort::Ucpd1, CcRole::Rd, Revision::B)
                .unwrap()
                .ccenable,
            0b11
        );
    }
}
