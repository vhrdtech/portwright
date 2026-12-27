//! How a line's SN74LXC1T45 turns round, and what its delays leave of the SWD clock (FW-89).
//!
//! B is the MCU's side, supplied with 3.3 V. A is the line's side, supplied with VIO. While the translator receives it
//! drives the MCU's side, so the MCU's pin may only be an output once the translator's output there is off. [`receive`]
//! and [`transmit`] are the only two ways to turn, for a whole session as for SWDIO inside a transfer.

use core::num::NonZeroU32;

use super::path::Direction;
use portwright_api::SwdPort;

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

/// What the way to the target and back takes besides the lines themselves, ns.
const FIXED_NS: NonZeroU32 =
    NonZeroU32::new(CABLE_NS + SAMPLE_NS + TARGET_NS).expect("the way takes time");

/// The fastest SWCLK over lines that take `lines_ns` for both ways, Hz.
const fn limit_hz(lines_ns: u32) -> u32 {
    1_000_000_000 / FIXED_NS.saturating_add(lines_ns).get()
}

/// The fastest SWCLK at which a bit of the target is back before the host samples it, one period after the edge that
/// sent it, Hz. It leaves the target [`TARGET_NS`].
pub fn swclk_limit_hz(vio_mv: u16) -> u32 {
    let d = delays(vio_mv);
    limit_hz(d.out_ns + d.in_ns)
}

/// From the edge on H1 at the MCU to the target's data back on H2 at the MCU, without the target, ns, by the lowest VIO
/// it holds for, mV. Worked out from the rates of the header's lines (notes_b153b.md N14, simulated), not measured:
/// - half a clock of SPI where a rate is given: 20 MHz at 3.3 V, 10 MHz at 1.8 V;
/// - half a bit of the UART's receive rate elsewhere: 2 Mbaud at 2.5 V, 3 Mbaud at 1.65 V;
/// - below that no rate is given: the edge the pull-up makes from VIO to the MCU's threshold takes 1.5 times as long
///   from 1.2 V as from 1.65 V, by its RC.
const HEADER_ROUND_TRIP_NS: [(u16, u32); 5] = [
    (3_000, 25),
    (2_000, 250),
    (1_710, 50),
    (1_570, 167),
    (0, 250),
];

/// [`swclk_limit_hz`] for H1 / H2 of the header, which have pass FETs in place of translators.
pub fn header_swclk_limit_hz(vio_mv: u16) -> u32 {
    let mut round_trip_ns = 0;
    for (from_mv, ns) in HEADER_ROUND_TRIP_NS.iter().rev() {
        if vio_mv >= *from_mv {
            round_trip_ns = *ns;
        }
    }
    limit_hz(round_trip_ns)
}

/// Whether an SWD session on the header has the pull-ups on the MCU's side on, at VIO `vio_mv`.
pub fn header_pull_ups(vio_mv: u16) -> bool {
    (1..HEADER_PULL_UPS_BELOW_MV).contains(&vio_mv)
}

/// Below this VIO the header's lines need the pull-ups on the MCU's side, mV: a pass FET lets a high through only up to
/// VIO, and the MCU reads a high from 0.7 x 3.3 V = 2.31 V on.
pub const HEADER_PULL_UPS_BELOW_MV: u16 = 3_000;

/// The slowest SWCLK, Hz: slow enough that the jitter of the bit loop cannot matter.
pub const SWCLK_MIN_HZ: NonZeroU32 = NonZeroU32::new(10_000).expect("a clock runs");
/// The fastest SWCLK of the firmware's bit loop: about 21 HCLK cycles a bit with
/// both halves of the clock equal (scope, 13 Oct 2026), Hz.
pub const SWCLK_LOOP_HZ: u32 = 3_000_000;

// every line carries the slowest clock, so `swclk_hz` is never above what a line carries
const _: () = {
    let mut i = 0;
    while i < DELAYS.len() {
        let d = &DELAYS[i].1;
        assert!(limit_hz(d.out_ns + d.in_ns) >= SWCLK_MIN_HZ.get());
        i += 1;
    }
    let mut i = 0;
    while i < HEADER_ROUND_TRIP_NS.len() {
        assert!(limit_hz(HEADER_ROUND_TRIP_NS[i].1) >= SWCLK_MIN_HZ.get());
        i += 1;
    }
    assert!(SWCLK_LOOP_HZ >= SWCLK_MIN_HZ.get());
};

/// The SWCLK to run at for `asked_hz`: not above what the bit loop and the lines of `port` at VIO `vio_mv` carry, Hz.
pub fn swclk_hz(port: SwdPort, asked_hz: u32, vio_mv: u16) -> NonZeroU32 {
    let lines_hz = match port {
        SwdPort::Header => header_swclk_limit_hz(vio_mv),
        _ => swclk_limit_hz(vio_mv),
    };
    NonZeroU32::new(asked_hz.min(SWCLK_LOOP_HZ).min(lines_hz))
        .map_or(SWCLK_MIN_HZ, |hz| hz.max(SWCLK_MIN_HZ))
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
            assert_eq!(
                swclk_hz(SwdPort::Plug, 0, vio_mv),
                SWCLK_MIN_HZ,
                "{vio_mv} mV"
            );
            assert_eq!(
                swclk_hz(SwdPort::Plug, 1_000_000, vio_mv).get(),
                1_000_000,
                "{vio_mv} mV"
            );
            assert_eq!(
                swclk_hz(SwdPort::Plug, u32::MAX, vio_mv).get(),
                SWCLK_LOOP_HZ,
                "{vio_mv} mV"
            );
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

    #[test]
    fn the_header_pulls_up_only_where_a_pass_fet_stops_below_a_high() {
        for (vio_mv, on) in [
            (0, false),
            (1_200, true),
            (1_800, true),
            (2_999, true),
            (3_000, false),
            (3_300, false),
        ] {
            assert_eq!(header_pull_ups(vio_mv), on, "VIO {vio_mv} mV");
        }
    }

    #[test]
    fn the_header_keeps_the_loops_rate_where_its_lines_carry_it() {
        for (vio_mv, hz) in [
            (3_300, SWCLK_LOOP_HZ),
            (2_500, 2_487_562),
            (1_800, SWCLK_LOOP_HZ),
            (1_650, SWCLK_LOOP_HZ),
            (1_200, 2_487_562),
        ] {
            assert_eq!(
                swclk_hz(SwdPort::Header, u32::MAX, vio_mv).get(),
                hz,
                "{vio_mv} mV"
            );
            assert_eq!(swclk_hz(SwdPort::Header, 0, vio_mv), SWCLK_MIN_HZ);
        }
    }
}
