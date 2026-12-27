//! What `plug.cc` answers (API-90): the DUT's pull on the plug's A5, from the registers of UCPD2 as they are. Reading
//! them changes nothing: whoever has the CC (the plug's own Rp or Rd, the PD source, the reading of a charger, an SWD
//! session, `debug.ucpd_role`) goes on as before.
//!
//! UCPD2 compares the line with thresholds that fit its own pull, so a level means something only together with the
//! role (RM0444 rev 6, table 248), and each role sees only the opposite pull (USB Type-C R2.0, tables 4-14 and 4-15):
//!
//! | Board shows | TYPEC_VSTATE 0 | 1 | 2 | 3 |
//! |---|---|---|---|---|
//! | Rp | vRa: `Ra` | vRd: `Rd` | vOPEN: `Open`, or the DUT has an Rp too | not used |
//! | Rd | vRa: `Open`, or the DUT has an Rd or Ra | `Rp`, default USB | `Rp`, 1.5 A | `Rp`, 3 A |
//! | nothing | `Unknown` | `Unknown` | `Unknown` | `Unknown` |
//!
//! A5 is the plug's CC1 and on UCPD2's CC2 (notes_b153b.md N4). The plug's B5 is not looked at.

use crate::ucpd::{CR_ROLE_MASK, role_of};
use portwright_api::{CcPolarity, CcPull, CcRole, CcState};

/// Nothing looks at the line, or it has not settled.
pub const UNKNOWN: CcState = CcState {
    polarity: CcPolarity::Unknown,
    pull: CcPull::Unknown,
};

/// UCPD_CR CCENABLE for CC2.
const CR_CC2_ENABLE: u32 = 1 << 11;
/// UCPD_CR CC2TCDIS: the level detector of CC2 is off.
const CR_CC2_DETECTOR_OFF: u32 = 1 << 21;
/// UCPD_SR TYPEC_VSTATE_CC2, its lowest bit.
const SR_VSTATE_CC2: u32 = 18;

/// One look at UCPD2: the role it has on A5 and the level there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// The role bits of UCPD_CR, 0 while nothing looks at the line.
    role: u32,
    /// TYPEC_VSTATE_CC2.
    vstate: u8,
}

impl Look {
    /// `cr` and `sr`: UCPD_CR and UCPD_SR, read together; 0 while the peripheral has no clock.
    pub const fn new(cr: u32, sr: u32) -> Self {
        if cr & CR_CC2_ENABLE == 0 || cr & CR_CC2_DETECTOR_OFF != 0 {
            return Look { role: 0, vstate: 0 };
        }
        Look {
            role: cr & CR_ROLE_MASK,
            vstate: (sr >> SR_VSTATE_CC2) as u8 & 3,
        }
    }

    /// What the level says of the DUT, once it has settled.
    pub fn state(self) -> CcState {
        let pull = match (role_of(self.role), self.vstate) {
            (Some(CcRole::Rd), 0) => CcPull::Open,
            (Some(CcRole::Rd), _) => CcPull::Rp,
            (Some(CcRole::Rp0A9 | CcRole::Rp1A5 | CcRole::Rp3A0), 0) => CcPull::Ra,
            (Some(CcRole::Rp0A9 | CcRole::Rp1A5 | CcRole::Rp3A0), 1) => CcPull::Rd,
            (Some(CcRole::Rp0A9 | CcRole::Rp1A5 | CcRole::Rp3A0), 2) => CcPull::Open,
            _ => return UNKNOWN,
        };
        let polarity = if pull == CcPull::Open {
            CcPolarity::Unknown
        } else {
            CcPolarity::Cc1
        };
        CcState { polarity, pull }
    }
}

/// `plug.cc` from one look per ADC update. A level counts once two looks in a row have it: a pull that just went on has
/// not settled yet, and a plug on its way in bounces.
#[derive(Clone, Copy, Debug)]
pub struct CcWatch {
    last: Look,
    state: CcState,
}

impl CcWatch {
    pub const fn new() -> Self {
        CcWatch {
            last: Look::new(0, 0),
            state: UNKNOWN,
        }
    }

    pub const fn state(&self) -> CcState {
        self.state
    }

    /// Takes a look. Whether the answer changed.
    pub fn update(&mut self, look: Look) -> bool {
        let before = self.state;
        if look == self.last {
            self.state = look.state();
        } else if look.role != self.last.role {
            // the old level was one of another role
            self.state = UNKNOWN;
        }
        self.last = look;
        self.state != before
    }
}

impl Default for CcWatch {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use std::vec::Vec;

    use super::*;
    use crate::ucpd::{DEBUG_ACCESSORY_CR, PLUG_SINK_CR, PLUG_SOURCE_CR, role_fields};
    use portwright_api::UcpdPort;

    const fn sr(vstate: u32) -> u32 {
        vstate << 18
    }

    fn pull(cr: u32, vstate: u32) -> CcPull {
        Look::new(cr, sr(vstate)).state().pull
    }

    #[test]
    fn a_source_sees_what_pulls_down() {
        for role in [CcRole::Rp0A9, CcRole::Rp1A5, CcRole::Rp3A0] {
            let cr = role_fields(UcpdPort::Ucpd2, role).unwrap().cr();
            assert_eq!(pull(cr, 0), CcPull::Ra, "{role:?}");
            assert_eq!(pull(cr, 1), CcPull::Rd, "{role:?}");
            assert_eq!(pull(cr, 2), CcPull::Open, "{role:?}");
            assert_eq!(pull(cr, 3), CcPull::Unknown, "{role:?}");
        }
        assert_eq!(pull(PLUG_SOURCE_CR, 1), CcPull::Rd);
        assert_eq!(pull(DEBUG_ACCESSORY_CR, 1), CcPull::Rd);
    }

    #[test]
    fn a_sink_sees_the_rp_of_a_source() {
        assert_eq!(pull(PLUG_SINK_CR, 0), CcPull::Open);
        for vstate in 1..=3 {
            assert_eq!(pull(PLUG_SINK_CR, vstate), CcPull::Rp, "{vstate}");
        }
    }

    #[test]
    fn without_a_pull_of_the_board_nothing_is_known() {
        for vstate in 0..=3 {
            assert_eq!(pull(0, vstate), CcPull::Unknown);
            // CC1 is the red LED's pin
            let cc1_only = (PLUG_SOURCE_CR & !(3 << 10)) | (1 << 10);
            assert_eq!(pull(cc1_only, vstate), CcPull::Unknown);
            let detector_off = PLUG_SOURCE_CR | (1 << 21);
            assert_eq!(pull(detector_off, vstate), CcPull::Unknown);
            let no_current = PLUG_SOURCE_CR & !(3 << 7);
            assert_eq!(pull(no_current, vstate), CcPull::Unknown);
        }
    }

    #[test]
    fn the_receiver_bits_and_cc1_change_nothing() {
        // PHYCCSEL and PHYRXEN of a running contract, and a level on CC1
        let contract = PLUG_SOURCE_CR | (3 << 5);
        let look = Look::new(contract, sr(1) | (3 << 16) | 0xFFFF);
        assert_eq!(look, Look::new(PLUG_SOURCE_CR, sr(1)));
    }

    #[test]
    fn the_line_is_the_plugs_cc1_once_something_pulls() {
        let line = |cr, vstate| Look::new(cr, sr(vstate)).state().polarity;
        assert_eq!(line(PLUG_SOURCE_CR, 0), CcPolarity::Cc1);
        assert_eq!(line(PLUG_SOURCE_CR, 1), CcPolarity::Cc1);
        assert_eq!(line(PLUG_SINK_CR, 3), CcPolarity::Cc1);
        assert_eq!(line(PLUG_SOURCE_CR, 2), CcPolarity::Unknown);
        assert_eq!(line(PLUG_SINK_CR, 0), CcPolarity::Unknown);
        assert_eq!(line(0, 0), CcPolarity::Unknown);
    }

    /// The answers after each look, and how many of them were told.
    fn run(looks: &[(u32, u32)]) -> (Vec<CcPull>, usize) {
        let mut watch = CcWatch::new();
        let mut told = 0;
        let pulls = looks
            .iter()
            .map(|&(cr, vstate)| {
                let before = watch.state();
                let changed = watch.update(Look::new(cr, sr(vstate)));
                assert_eq!(changed, watch.state() != before);
                told += usize::from(changed);
                watch.state().pull
            })
            .collect();
        (pulls, told)
    }

    #[test]
    fn a_level_counts_at_the_second_look() {
        use CcPull::{Open, Rd, Unknown};
        const UP: u32 = PLUG_SOURCE_CR;
        // the first look comes right after the Rp went on: the level is still low
        let (pulls, told) = run(&[(0, 0), (UP, 0), (UP, 2), (UP, 2), (UP, 1), (UP, 1), (UP, 1)]);
        assert_eq!(pulls, [Unknown, Unknown, Unknown, Open, Open, Rd, Rd]);
        assert_eq!(told, 2);
    }

    #[test]
    fn a_short_change_of_the_level_is_not_told() {
        const UP: u32 = PLUG_SOURCE_CR;
        let (pulls, told) = run(&[
            (UP, 1),
            (UP, 1),
            (UP, 2),
            (UP, 1),
            (UP, 0),
            (UP, 1),
            (UP, 1),
        ]);
        assert_eq!(pulls[1..], [CcPull::Rd; 6]);
        assert_eq!(told, 1);
    }

    #[test]
    fn another_role_ends_the_answer_at_once() {
        use CcPull::{Rd, Rp, Unknown};
        const UP: u32 = PLUG_SOURCE_CR;
        const DOWN: u32 = PLUG_SINK_CR;
        let (pulls, _) = run(&[(UP, 1), (UP, 1), (0, 1), (0, 0)]);
        assert_eq!(pulls, [Unknown, Rd, Unknown, Unknown]);
        // level 1 is an Rd for a source and an Rp for a sink
        let (pulls, _) = run(&[(UP, 1), (UP, 1), (DOWN, 1), (DOWN, 1)]);
        assert_eq!(pulls, [Unknown, Rd, Unknown, Rp]);
    }
}
