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
//! **UART.** `uart[0]` sends and receives through the push-pull translators (SN74LXC1T45, notes_b153b.md N12). USART3
//! sends on PB8 (SBU1), or with CR2.SWAP on PB9 (SBU2) for a swapped cable. Each line has one receiver in every
//! session: USART3 on PB9 for SBU2, and USART6 with CR2.SWAP on PB8 for SBU1. The monitor uses both receivers.
//!
//! How the lines are connected for each function is [`path`]'s, the modes of the GPIO bank are [`gpio`]'s.

pub mod gpio;
pub mod path;
pub mod turn;

use crate::pins::{Claims, Holder};
use portwright_api::{McuPin, Orientation, SbuFunction, UartOwner};

const fn pin(port: portwright_api::GpioPort, pin: u8) -> McuPin {
    McuPin { port, pin }
}

/// SBU1 through the LSF0102 level shifter (SBU1_GPIO_OD, notes_b153b.md N12): passes levels up to about VIO.
pub const SBU1: McuPin = pin(portwright_api::GpioPort::B, 10);
/// SBU2 through the LSF0102 (SBU2_GPIO_OD).
pub const SBU2: McuPin = pin(portwright_api::GpioPort::B, 11);
/// SBU1 through its push-pull translator (SBU1_GPIO_PP): USART3_TX (AF4), and USART6_RX (AF8) with CR2.SWAP.
pub const SBU1_PP: McuPin = pin(portwright_api::GpioPort::B, 8);
/// SBU2 through its push-pull translator (SBU2_GPIO_PP): USART3_RX (AF4), or its TX with CR2.SWAP.
pub const SBU2_PP: McuPin = pin(portwright_api::GpioPort::B, 9);
/// The direction of SBU1's translator: high receives, which its 10K pull-up gives at a reset.
pub const SBU1_DIR: McuPin = pin(portwright_api::GpioPort::B, 14);
/// The direction of SBU2's translator.
pub const SBU2_DIR: McuPin = pin(portwright_api::GpioPort::A, 2);

/// The functions that sit on the SBU lines, what [`release`] frees.
pub const HOLDERS: [Holder; 6] = [
    Holder::Swd,
    Holder::PlugSbu,
    Holder::SbuUart,
    Holder::SbuI2c,
    Holder::SbuUsb,
    Holder::PlugCan,
];

/// Who has the SBU lines now (`sbu.function`), with the side that has `uart[0]` while the UART runs.
pub fn function(claims: &Claims, owner: UartOwner) -> SbuFunction {
    match holder(claims) {
        Some(Holder::Swd) => SbuFunction::Swd,
        Some(Holder::PlugSbu) => SbuFunction::Gpio,
        Some(Holder::SbuUart) => SbuFunction::Uart { owner },
        Some(Holder::SbuI2c) => SbuFunction::I2c,
        Some(Holder::SbuUsb) => SbuFunction::Usb,
        Some(Holder::PlugCan) => SbuFunction::Can,
        _ => SbuFunction::Off,
    }
}

/// The function that has the SBU lines, `None` while they are free.
pub fn holder(claims: &Claims) -> Option<Holder> {
    HOLDERS.into_iter().find(|h| claims.holds_any(*h))
}

/// The pins that sense the plug's SBU1 and SBU2 nets as analog inputs.
pub const SENSE_PINS: [McuPin; 2] = [SBU1, SBU2];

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

/// The orientation from the levels of the dongle's SBU1 net and SBU2 net, read with pull-ups while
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

/// The orientation of a UART on SBU from the idle levels of the SBU1 and SBU2 nets, read with pull-downs
/// and the push-pull translators receiving. A powered DUT holds its TX high when idle, and that is the dongle's RX:
/// SBU2 in [`Orientation::Normal`], SBU1 swapped. `None` when both read alike: no DUT, an unpowered one, a DUT that
/// pulls its RX up as hard, or one sending at that moment.
pub fn uart_orientation_from_idle(sbu1_high: bool, sbu2_high: bool) -> Option<Orientation> {
    // the same table as SWD's for another reason: the high line is the DUT's TX there, SWDIO here
    orientation_from_levels(sbu1_high, sbu2_high)
}

/// The orientation `uart[0]` uses for `setting` (`plug.orientation`) and the idle levels of the SBU1 and SBU2 nets
/// (see [`uart_orientation_from_idle`]). `Auto` takes the line that idles high as the DUT's TX. `None` while `Auto`
/// sees neither line high: the DUT is off, and the port stays parked until it idles its TX high. Both lines high (a
/// DUT that pulls its RX up as hard) is a powered DUT of unknown orientation: `Normal`.
pub fn resolve(setting: Orientation, sbu1_high: bool, sbu2_high: bool) -> Option<Orientation> {
    match setting {
        Orientation::Auto => match uart_orientation_from_idle(sbu1_high, sbu2_high) {
            Some(o) => Some(o),
            None if sbu1_high => Some(Orientation::Normal),
            None => None,
        },
        o => Some(o),
    }
}

/// The orientation in which the DUT's TX is the SBU1 net (`sbu1`) or the SBU2 net: the line that decoded while
/// `Auto` listened.
pub const fn orientation_of_rx(sbu1: bool) -> Orientation {
    if sbu1 {
        Orientation::Swapped
    } else {
        Orientation::Normal
    }
}

/// What tells that the DUT has power, for `prevent_back_feed`.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DutPower {
    /// Plug VBUS is on (`plug.vbus` reads `On`).
    pub plug_vbus: bool,
    /// A line idled high while plug VBUS had been off for [`SUPPLY_DECAY_MS`]: the DUT has a supply of its own.
    pub own_supply: bool,
}

/// Whether `uart[0]` may drive the SBU lines: always without `prevent_back_feed`, else only while the DUT has power.
/// Otherwise both lines only receive: an idle-high TX would feed an unpowered DUT through its pin.
pub const fn may_drive(prevent_back_feed: bool, power: DutPower) -> bool {
    !prevent_back_feed || power.plug_vbus || power.own_supply
}

/// How long plug VBUS must have been off before a line idling high counts as the DUT's own supply: its rail, and
/// with it its TX, takes a while to fall once the switch opens.
pub const SUPPLY_DECAY_MS: u32 = 200;

/// How often `Auto` looks at the idle levels while it listens and nothing decoded: a DUT that stays silent until
/// spoken to is resolved this way. A look that falls into a start bit can take the DUT's pulled-up RX for its TX, so
/// looks are rare and a chunk that decodes comes first.
pub const LISTEN_LOOK_MS: u32 = 250;

/// What `uart[0]` does with the lines after a look of the guard ([`UartGuard::poll`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Drive {
    /// Nothing on SBU is driven, the idle levels are read with pull-downs.
    Park,
    /// As parked, but the DUT may be driven and `Auto` is not resolved. The SBU1 net's receiver (USART6) and the
    /// SBU2 net's (USART3) both listen, and the first that decodes a chunk resolves it ([`UartGuard::decoded`]).
    /// The DUT's first line after power-on goes out right after its TX goes high, faster than a look at the idle
    /// levels could follow.
    Listen,
    /// TX driven, in this orientation.
    Line(Orientation),
}

/// The back-feed guard of `uart[0]` over a session: from one look at plug VBUS and the idle levels to the next, it
/// says what the port does with the lines ([`UartGuard::poll`]).
///
/// The idle levels can be read only while no line is driven. A line read high while plug VBUS was on says nothing
/// about a supply of the DUT's own, so the guard parks the port when plug VBUS goes off and looks again: the DUT
/// keeps its TX high for [`SUPPLY_DECAY_MS`] on its own supply only. Once `Auto` is resolved, a look with both lines
/// low keeps the orientation while plug VBUS is on (the DUT sending a start bit) and forgets it while VBUS is off
/// (the DUT is off); a look with the other line high changes it. While `Auto` is not resolved and the DUT may be
/// driven, the guard listens ([`Drive::Listen`]) and looks every [`LISTEN_LOOK_MS`], or at once when asked.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct UartGuard {
    setting: Orientation,
    prevent_back_feed: bool,
    /// The orientation to drive with, `None` while `Auto` has not seen a line idle high or decode.
    orientation: Option<Orientation>,
    own_supply: bool,
    /// How long plug VBUS has been off, up to [`SUPPLY_DECAY_MS`].
    vbus_off_ms: u32,
    /// How long since the idle levels were read, up to [`LISTEN_LOOK_MS`].
    since_look_ms: u32,
}

impl UartGuard {
    /// A session's guard for `setting` (`plug.orientation`), with the orientation `Auto` was `resolved` to before
    /// (`None`: not yet). Plug VBUS counts as off for long already: a session starts from a settled DUT.
    pub const fn new(
        setting: Orientation,
        prevent_back_feed: bool,
        resolved: Option<Orientation>,
    ) -> Self {
        let orientation = match setting {
            Orientation::Auto => resolved,
            o => Some(o),
        };
        Self {
            setting,
            prevent_back_feed,
            orientation,
            own_supply: false,
            vbus_off_ms: SUPPLY_DECAY_MS,
            since_look_ms: 0,
        }
    }

    /// One look, `elapsed_ms` after the last: plug VBUS now and the idle levels of SBU1 and SBU2 when they were read
    /// (`None` while a line is driven). [`Drive::Park`] unless [`may_drive`] allows it; then the orientation once
    /// known ([`resolve`]), [`Drive::Listen`] before.
    pub fn poll(
        &mut self,
        elapsed_ms: u32,
        plug_vbus: bool,
        levels: Option<(bool, bool)>,
    ) -> Drive {
        self.vbus_off_ms = if plug_vbus {
            0
        } else {
            self.vbus_off_ms
                .saturating_add(elapsed_ms)
                .min(SUPPLY_DECAY_MS)
        };
        if let Some(l) = levels {
            self.since_look_ms = 0;
            self.own_supply = !plug_vbus && self.vbus_off_ms >= SUPPLY_DECAY_MS && (l.0 || l.1);
            match resolve(self.setting, l.0, l.1) {
                Some(o) => self.orientation = Some(o),
                // the DUT is off: the cable may come back the other way round
                None if !plug_vbus => self.orientation = None,
                None => {}
            }
        } else {
            self.since_look_ms = self
                .since_look_ms
                .saturating_add(elapsed_ms)
                .min(LISTEN_LOOK_MS);
        }
        let power = DutPower {
            plug_vbus,
            own_supply: self.own_supply,
        };
        if !may_drive(self.prevent_back_feed, power) {
            return Drive::Park;
        }
        match self.orientation {
            Some(o) => Drive::Line(o),
            None => Drive::Listen,
        }
    }

    /// Whether the next [`poll`](Self::poll) of a listening guard should get the idle levels: every
    /// [`LISTEN_LOOK_MS`], or at once when `asked` (the host sent bytes that need the orientation).
    pub const fn look_due(&self, asked: bool) -> bool {
        self.orientation.is_none() && (asked || self.since_look_ms >= LISTEN_LOOK_MS)
    }

    /// The receiver of the SBU1 net (`sbu1`) or the SBU2 net decoded a chunk while the guard listened: that line is
    /// the DUT's TX. Only `Auto` takes it, and only while not resolved.
    pub fn decoded(&mut self, sbu1: bool) {
        if self.setting == Orientation::Auto && self.orientation.is_none() {
            self.orientation = Some(orientation_of_rx(sbu1));
        }
    }
}

/// Longest `uart[0].send_break`, in ms: longer is `Refused`.
pub const BREAK_MS_MAX: u32 = 5_000;

#[cfg(test)]
mod tests {
    use super::*;

    /// One SBU function each, as the firmware takes them.
    const FUNCTIONS: [(Holder, SbuFunction); 6] = [
        (Holder::Swd, SbuFunction::Swd),
        (Holder::PlugSbu, SbuFunction::Gpio),
        (
            Holder::SbuUart,
            SbuFunction::Uart {
                owner: UartOwner::WireWeaver,
            },
        ),
        (Holder::SbuI2c, SbuFunction::I2c),
        (Holder::SbuUsb, SbuFunction::Usb),
        (Holder::PlugCan, SbuFunction::Can),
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
            let mut c = Claims::boot();
            assert_eq!(function(&c, UartOwner::WireWeaver), SbuFunction::Off);
            assert_eq!(super::holder(&c), None);
            assert_eq!(take(&mut c, holder), Ok(()));
            assert_eq!(function(&c, UartOwner::WireWeaver), f);
            assert_eq!(super::holder(&c), Some(holder));
            // taking again is fine
            assert_eq!(take(&mut c, holder), Ok(()));
            assert_eq!(function(&c, UartOwner::WireWeaver), f);
        }
    }

    #[test]
    fn the_uart_names_its_owner() {
        let mut c = Claims::boot();
        assert_eq!(function(&c, UartOwner::Acm), SbuFunction::Off);
        take(&mut c, Holder::SbuUart).unwrap();
        assert_eq!(
            function(&c, UartOwner::Acm),
            SbuFunction::Uart {
                owner: UartOwner::Acm
            }
        );
    }

    #[test]
    fn a_held_line_is_in_use_for_every_other_function() {
        for (holder, f) in FUNCTIONS {
            for (other, _) in FUNCTIONS.iter().filter(|(o, _)| *o != holder) {
                let mut c = Claims::boot();
                take(&mut c, holder).unwrap();
                assert_eq!(
                    take(&mut c, *other),
                    Err(holder),
                    "{other:?} over {holder:?}"
                );
                // nothing moved
                assert_eq!(function(&c, UartOwner::WireWeaver), f);
            }
        }
    }

    #[test]
    fn sense_pins_are_free_at_boot() {
        for p in SENSE_PINS {
            assert_eq!(Claims::boot().holder(p), None, "{p:?}");
        }
    }

    #[test]
    fn release_frees_from_every_state() {
        let mut states = [None; FUNCTIONS.len() + 1];
        for (i, (h, _)) in FUNCTIONS.iter().enumerate() {
            states[i] = Some(*h);
        }
        for state in states {
            let mut c = Claims::boot();
            if let Some(h) = state {
                take(&mut c, h).unwrap();
            }
            release(&mut c);
            assert_eq!(function(&c, UartOwner::WireWeaver), SbuFunction::Off);
            assert_eq!(c, Claims::boot(), "only the boot functions keep pins");
            // and every function can start from there
            for (h, f) in FUNCTIONS {
                let mut next = c;
                take(&mut next, h).unwrap();
                assert_eq!(function(&next, UartOwner::WireWeaver), f);
            }
        }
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
    fn auto_resolves_from_the_line_that_idles_high() {
        use Orientation::*;
        assert_eq!(resolve(Auto, true, false), Some(Swapped));
        assert_eq!(resolve(Auto, false, true), Some(Normal));
        // a powered DUT that pulls its RX up as hard as its TX
        assert_eq!(resolve(Auto, true, true), Some(Normal));
        assert_eq!(resolve(Normal, true, false), Some(Normal));
        assert_eq!(resolve(Swapped, false, false), Some(Swapped));
    }

    #[test]
    fn auto_waits_while_neither_line_idles_high() {
        assert_eq!(resolve(Orientation::Auto, false, false), None);
    }

    const OFF: (bool, bool) = (false, false);
    const SBU1_HIGH: (bool, bool) = (true, false);
    const SBU2_HIGH: (bool, bool) = (false, true);

    /// The guard's answers for `(plug VBUS, levels)` steps 5 ms apart, a line driven while it says so; the
    /// levels are read while parked, and while it listens when a look is due.
    fn run<const N: usize>(guard: &mut UartGuard, steps: [(bool, (bool, bool)); N]) -> [Drive; N] {
        let mut on = false;
        steps.map(|(vbus, levels)| {
            let look = !on || guard.look_due(false);
            let drive = guard.poll(5, vbus, look.then_some(levels));
            on = drive != Drive::Park;
            drive
        })
    }

    /// 5 ms steps of the decay time.
    const DECAY_STEPS: usize = (SUPPLY_DECAY_MS / 5) as usize;
    /// 5 ms steps between two looks of a listening guard.
    const LOOK_STEPS: usize = (LISTEN_LOOK_MS / 5) as usize;

    use Drive::{Line, Listen, Park};

    #[test]
    fn auto_listens_once_the_dut_may_be_driven_and_takes_the_line_that_decodes() {
        use Orientation::*;
        // a console opened before power-on on a swapped bench: VBUS off, then on, the banner decodes on SBU1
        let mut g = UartGuard::new(Auto, true, None);
        assert_eq!(
            run(&mut g, [(false, OFF), (true, OFF), (true, OFF)]),
            [Park, Listen, Listen]
        );
        g.decoded(true);
        assert_eq!(run(&mut g, [(true, SBU1_HIGH)]), [Line(Swapped)]);
        // a decode after that changes nothing: a resolved orientation changes only by a look
        g.decoded(false);
        assert_eq!(run(&mut g, [(true, SBU1_HIGH)]), [Line(Swapped)]);
        let mut g = UartGuard::new(Auto, true, None);
        assert_eq!(run(&mut g, [(true, OFF)]), [Listen]);
        g.decoded(false);
        assert_eq!(run(&mut g, [(true, OFF)]), [Line(Normal)]);
    }

    #[test]
    fn without_the_guard_auto_listens_at_once() {
        let mut g = UartGuard::new(Orientation::Auto, false, None);
        assert_eq!(run(&mut g, [(false, OFF)]), [Listen]);
    }

    #[test]
    fn a_set_orientation_takes_no_decode() {
        let mut g = UartGuard::new(Orientation::Normal, true, None);
        g.decoded(true);
        assert_eq!(run(&mut g, [(true, OFF)]), [Line(Orientation::Normal)]);
    }

    #[test]
    fn a_listening_auto_looks_now_and_then_for_a_silent_dut() {
        use Orientation::*;
        let mut g = UartGuard::new(Auto, true, None);
        // the DUT's TX idles high without a byte: the look after LISTEN_LOOK_MS resolves it
        let steps: [_; 2 + LOOK_STEPS] =
            core::array::from_fn(|i| (true, if i < 2 { OFF } else { SBU2_HIGH }));
        let got = run(&mut g, steps);
        assert!(
            got[..1 + LOOK_STEPS].iter().all(|d| *d == Listen),
            "{got:?}"
        );
        assert_eq!(got.last(), Some(&Line(Normal)));
    }

    #[test]
    fn a_listening_auto_looks_at_once_when_asked() {
        let mut g = UartGuard::new(Orientation::Auto, true, None);
        assert_eq!(run(&mut g, [(true, OFF)]), [Listen]);
        assert!(!g.look_due(false));
        assert!(g.look_due(true));
        assert_eq!(g.poll(5, true, Some(SBU1_HIGH)), Line(Orientation::Swapped));
        // resolved: no more looks
        assert!(!g.look_due(true));
    }

    #[test]
    fn auto_with_power_first_drives_at_once() {
        let mut g = UartGuard::new(Orientation::Auto, true, None);
        assert_eq!(
            run(&mut g, [(true, SBU2_HIGH)]),
            [Line(Orientation::Normal)]
        );
    }

    #[test]
    fn a_resolved_auto_keeps_its_orientation_through_a_start_bit() {
        use Orientation::*;
        // the session after a reorient starts while the DUT sends: both lines read low at its first look
        let mut g = UartGuard::new(Auto, true, Some(Swapped));
        assert_eq!(run(&mut g, [(true, OFF)]), [Line(Swapped)]);
    }

    #[test]
    fn a_parked_auto_follows_a_flipped_cable() {
        use Orientation::*;
        let mut g = UartGuard::new(Auto, true, Some(Swapped));
        // VBUS off parks the port, the DUT goes off, and the cable comes back the other way round
        let steps = [(true, SBU1_HIGH), (false, OFF), (false, OFF), (true, OFF)];
        assert_eq!(run(&mut g, steps), [Line(Swapped), Park, Park, Listen]);
        g.decoded(false);
        assert_eq!(run(&mut g, [(true, OFF)]), [Line(Normal)]);
    }

    #[test]
    fn a_set_orientation_drives_as_the_back_feed_guard_allows() {
        use Orientation::*;
        let mut g = UartGuard::new(Swapped, true, None);
        assert_eq!(
            run(&mut g, [(false, OFF), (true, OFF)]),
            [Park, Line(Swapped)]
        );
        let mut g = UartGuard::new(Normal, false, None);
        assert_eq!(run(&mut g, [(false, OFF)]), [Line(Normal)]);
        // a DUT on its own supply
        let mut g = UartGuard::new(Normal, true, None);
        assert_eq!(run(&mut g, [(false, SBU1_HIGH)]), [Line(Normal)]);
    }

    #[test]
    fn vbus_off_parks_a_dut_it_powered() {
        use Orientation::*;
        let mut g = UartGuard::new(Auto, true, None);
        // the DUT's TX stays up after VBUS went off, for less than the decay time, then falls
        let steps: [_; 2 + DECAY_STEPS + 10] = core::array::from_fn(|i| match i {
            0..2 => (true, SBU1_HIGH),
            i if i < 1 + DECAY_STEPS => (false, SBU1_HIGH),
            _ => (false, OFF),
        });
        let got = run(&mut g, steps);
        assert_eq!(got[..2], [Line(Swapped); 2]);
        assert!(got[2..].iter().all(|d| *d == Park), "{got:?}");
    }

    #[test]
    fn vbus_off_keeps_driving_a_dut_on_its_own_supply_after_the_decay_time() {
        let mut g = UartGuard::new(Orientation::Auto, true, None);
        let steps: [_; 2 + DECAY_STEPS] = core::array::from_fn(|i| (i == 0, SBU2_HIGH));
        let got = run(&mut g, steps);
        assert_eq!(got[0], Line(Orientation::Normal));
        assert!(got[1..DECAY_STEPS].iter().all(|d| *d == Park), "{got:?}");
        assert_eq!(got.last(), Some(&Line(Orientation::Normal)));
    }

    #[test]
    fn the_decoding_line_names_the_orientation() {
        assert_eq!(orientation_of_rx(true), Orientation::Swapped);
        assert_eq!(orientation_of_rx(false), Orientation::Normal);
    }

    #[test]
    fn the_pins_of_the_path_are_held_by_every_function_on_it() {
        for h in [
            Holder::PlugSbu,
            Holder::SbuUart,
            Holder::SbuI2c,
            Holder::SbuUsb,
            Holder::PlugCan,
        ] {
            for p in [SBU1, SBU2, SBU1_PP, SBU2_PP, SBU1_DIR, SBU2_DIR] {
                assert!(crate::pins::holder_pins(h).contains(&p), "{h:?} {p:?}");
            }
        }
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
