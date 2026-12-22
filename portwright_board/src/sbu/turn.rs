//! How a line's SN74LXC1T45 turns round, and what its delays leave of the SWD clock (FW-89).
//!
//! B is the MCU's side, supplied with 3.3 V. A is the line's side, supplied with VIO. While the translator receives it
//! drives the MCU's side, so the MCU's pin may only be an output once the translator's output there is off. [`receive`]
//! and [`transmit`] are the only two ways to turn, for a whole session as for SWDIO inside a transfer.

use super::path::Direction;

/// The longest time from DIR low until the translator's output on the MCU's side is off, ns: `tdis` DIR to B at VCCA
/// 1.2 V, VCCB 3.3 V (SCES934A, 6.7).
pub const DISABLE_NS: u32 = 33;
/// How long [`Translator::wait_disabled`] waits, ns: far above [`DISABLE_NS`] and still short for a transfer.
pub const TURN_ROUND_NS: u32 = 125;

/// A line's translator and the MCU pin behind it.
pub trait Translator {
    /// Makes the MCU's pin an input.
    fn mcu_lets_go(&mut self);
    /// Makes the MCU's pin an output, at the level its register already has.
    fn mcu_drives(&mut self);
    /// Sets the DIR pin.
    fn set_direction(&mut self, to: Direction);
    /// Waits [`TURN_ROUND_NS`] or longer.
    fn wait_disabled(&mut self);
}

/// The MCU lets go of its side, then the translator drives it.
#[inline(always)]
pub fn receive(line: &mut impl Translator) {
    line.mcu_lets_go();
    line.set_direction(Direction::Receive);
}

/// The translator lets go of the MCU's side, then the MCU drives it.
#[inline(always)]
pub fn transmit(line: &mut impl Translator) {
    line.set_direction(Direction::Transmit);
    line.wait_disabled();
    line.mcu_drives();
}

/// The propagation delay through one translator at a VIO, ns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Delays {
    /// B to A, MCU to line.
    pub out_ns: u32,
    /// A to B, line to MCU.
    pub in_ns: u32,
}

/// The worst delays of SCES934A 6.7 to 6.11 over -40 to 125 degC at VCCB 3.3 V, by the lowest VIO they hold for, mV.
const DELAYS: [(u16, Delays); 5] = [
    (
        3_000,
        Delays {
            out_ns: 13,
            in_ns: 13,
        },
    ),
    (
        2_300,
        Delays {
            out_ns: 14,
            in_ns: 14,
        },
    ),
    (
        1_650,
        Delays {
            out_ns: 18,
            in_ns: 17,
        },
    ),
    (
        1_400,
        Delays {
            out_ns: 22,
            in_ns: 20,
        },
    ),
    (
        0,
        Delays {
            out_ns: 57,
            in_ns: 34,
        },
    ),
];

/// The delays at `vio_mv`: those of the next lower supply range of the datasheet.
pub fn delays(vio_mv: u16) -> Delays {
    let mut found = DELAYS[DELAYS.len() - 1].1;
    for (from_mv, d) in DELAYS.iter().rev() {
        if vio_mv >= *from_mv {
            found = *d;
        }
    }
    found
}

/// What the cable, the connectors and the port protection add to both ways, ns.
const CABLE_NS: u32 = 20;
/// The MCU's input register samples a pin up to two HCLK cycles late, ns.
const SAMPLE_NS: u32 = 32;
/// What is left to the target from its clock edge to its data, ns.
pub const TARGET_NS: u32 = 100;

/// The fastest SWCLK at which a bit of the target is back before the host samples it, one period after the edge that
/// sent it, Hz. It leaves the target [`TARGET_NS`].
pub fn swclk_limit_hz(vio_mv: u16) -> u32 {
    let d = delays(vio_mv);
    1_000_000_000 / (d.out_ns + d.in_ns + CABLE_NS + SAMPLE_NS + TARGET_NS)
}

/// The slowest SWCLK, Hz: slow enough that the jitter of the bit loop cannot matter.
pub const SWCLK_MIN_HZ: u32 = 10_000;
/// The fastest SWCLK of the firmware's bit loop: about 21 HCLK cycles a bit with
/// both halves of the clock equal (scope, 13 Oct 2026), Hz.
pub const SWCLK_LOOP_HZ: u32 = 3_000_000;

/// The SWCLK to run at for `asked_hz`: not above what the bit loop and the lines at VIO `vio_mv` carry, Hz.
pub fn swclk_hz(asked_hz: u32, vio_mv: u16) -> u32 {
    asked_hz.clamp(SWCLK_MIN_HZ, SWCLK_LOOP_HZ.min(swclk_limit_hz(vio_mv)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One turn costs the pins at least this long, ns: a store takes one HCLK cycle.
    const STORE_NS: u32 = 15;

    /// The net between the MCU and the translator over time. The translator's output comes on at once, the worst case,
    /// and goes off after [`DISABLE_NS`].
    struct Net {
        now_ns: u32,
        mcu: bool,
        translator: bool,
        off_at_ns: Option<u32>,
        both_ns: u32,
    }

    impl Net {
        fn new(receiving: bool) -> Self {
            Self {
                now_ns: 0,
                mcu: !receiving,
                translator: receiving,
                off_at_ns: None,
                both_ns: 0,
            }
        }

        fn pass(&mut self, ns: u32) {
            for _ in 0..ns {
                if self.off_at_ns.is_some_and(|t| self.now_ns >= t) {
                    self.translator = false;
                    self.off_at_ns = None;
                }
                self.both_ns += u32::from(self.mcu && self.translator);
                self.now_ns += 1;
            }
        }
    }

    impl Translator for Net {
        fn mcu_lets_go(&mut self) {
            self.mcu = false;
            self.pass(STORE_NS);
        }

        fn mcu_drives(&mut self) {
            self.mcu = true;
            self.pass(STORE_NS);
        }

        fn set_direction(&mut self, to: Direction) {
            match to {
                Direction::Receive => {
                    self.translator = true;
                    self.off_at_ns = None;
                }
                Direction::Transmit => self.off_at_ns = Some(self.now_ns + DISABLE_NS),
            }
            self.pass(STORE_NS);
        }

        fn wait_disabled(&mut self) {
            self.pass(TURN_ROUND_NS);
        }
    }

    #[test]
    fn the_mcu_and_the_translator_never_drive_together() {
        let mut net = Net::new(false);
        for _ in 0..100 {
            receive(&mut net);
            assert!(net.translator && !net.mcu, "receiving");
            net.pass(400);
            transmit(&mut net);
            assert!(net.mcu && !net.translator, "transmitting");
            net.pass(400);
        }
        assert_eq!(net.both_ns, 0, "ns with two drivers on one net");
    }

    #[test]
    fn the_model_sees_a_wrong_order() {
        let mut net = Net::new(true);
        net.mcu_drives();
        net.set_direction(Direction::Transmit);
        net.wait_disabled();
        assert!(net.both_ns > 0);
    }

    #[test]
    fn delays_grow_as_vio_falls() {
        let mut last = Delays {
            out_ns: 0,
            in_ns: 0,
        };
        for vio_mv in (1_200..=3_300).rev().step_by(50) {
            let d = delays(vio_mv);
            assert!(
                d.out_ns >= last.out_ns && d.in_ns >= last.in_ns,
                "{vio_mv} mV"
            );
            last = d;
        }
        assert_eq!(delays(3_300).out_ns, 13);
        assert_eq!(delays(1_800).out_ns, 18);
        assert_eq!(delays(1_200).out_ns, 57);
    }

    #[test]
    fn a_rate_is_kept_within_the_limits() {
        for vio_mv in [1_200, 1_500, 1_800, 2_500, 3_300] {
            assert_eq!(swclk_hz(0, vio_mv), SWCLK_MIN_HZ, "{vio_mv} mV");
            assert_eq!(swclk_hz(1_000_000, vio_mv), 1_000_000, "{vio_mv} mV");
            assert_eq!(swclk_hz(u32::MAX, vio_mv), SWCLK_LOOP_HZ, "{vio_mv} mV");
        }
    }

    #[test]
    fn swclk_limits() {
        for (vio_mv, hz) in [
            (3_300, 5_617_977),
            (2_500, 5_555_555),
            (1_800, 5_347_593),
            (1_500, 5_154_639),
            (1_200, 4_115_226),
        ] {
            assert_eq!(swclk_limit_hz(vio_mv), hz, "{vio_mv} mV");
        }
    }
}
