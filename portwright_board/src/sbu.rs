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

use crate::Revision;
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

/// The function that has the SBU lines, `None` while they are free. It goes by the holders, so it is right on rev B
/// too, whose SBU nets are on other pins.
pub fn holder(claims: &Claims) -> Option<Holder> {
    HOLDERS.into_iter().find(|h| claims.holds_any(*h))
}

/// The pins that sense the plug's SBU1 and SBU2 nets as analog inputs: rev A's are straight on the plug, rev B's
/// (SBU1_GPIO_OD, SBU2_GPIO_OD) behind the LSF0102, which passes a level up to about VIO (notes_b153b.md N12).
pub const fn sense_pins(rev: Revision) -> [McuPin; 2] {
    match rev {
        Revision::A => [SBU1, SBU2],
        Revision::B => [
            pin(portwright_api::GpioPort::B, 10),
            pin(portwright_api::GpioPort::B, 11),
        ],
    }
}

/// Lowest VIO, in mV, at which rev B's SBU levels are read: below it the LSF0102 isolates the lines, and the
/// converter would read 0 V whatever the plug carries. The VIO range starts at 1.2 V.
pub const SENSE_VIO_MIN_MV: u16 = 1_000;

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

/// `uart[0]`'s pins for an orientation in use: USART3 sends, the USART on the DUT's TX line receives.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct UartPins {
    /// USART3's CR2.SWAP: its TX on the SBU2 net.
    pub swap: bool,
    /// The pin that sends (USART3).
    pub tx: McuPin,
    /// The pin that receives: USART3_RX on the SBU2 net, USART1_RX on SBU1 (swapped). The receiver of each net is
    /// the same in every session, so `Auto` can listen on both and keep the one that decodes ([`Drive::Listen`]).
    pub rx: McuPin,
    /// The A side pin of the RX net: what reads the DUT's TX idle level while the shifter is off.
    pub rx_direct: McuPin,
}

/// The pins for `orientation` (resolved first, see [`resolve`]; `Auto` is taken as `Normal` here).
pub const fn uart_pins(orientation: Orientation) -> UartPins {
    match orientation {
        Orientation::Swapped => UartPins {
            swap: true,
            tx: SBU2_VT_USART3,
            rx: SBU1_VT_USART1,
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

/// Whether `uart[0]` may drive the SBU lines (the level shifter on): always without `prevent_back_feed`, else only
/// while the DUT has power. Otherwise the shifter stays off and nothing on SBU is driven: an idle-high TX and the
/// shifter's 10K pull-ups would feed an unpowered DUT through its pins.
pub const fn may_drive(prevent_back_feed: bool, power: DutPower) -> bool {
    !prevent_back_feed || power.plug_vbus || power.own_supply
}

/// How long plug VBUS must have been off before a line idling high counts as the DUT's own supply: its rail, and
/// with it its TX, takes a while to fall once the switch opens.
pub const SUPPLY_DECAY_MS: u32 = 200;

/// How often `Auto` looks at the idle levels while it listens and nothing decoded: a DUT that stays silent until
/// spoken to is resolved this way. A look turns the shifter off for about 0.1 ms, and a byte that starts then is
/// lost, so looks are rare.
pub const LISTEN_LOOK_MS: u32 = 250;

/// What the level shifter of `uart[0]` does after a look of the guard ([`UartGuard::poll`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Drive {
    /// Off: nothing on SBU is driven, PA0 / PA1 read the idle levels with pull-downs.
    Park,
    /// On with no TX driven: `Auto` is not resolved, the DUT may be driven. The SBU1 net's receiver (USART1) and the
    /// SBU2 net's (USART3) both listen, and the first that decodes a chunk resolves it ([`UartGuard::decoded`]).
    /// The DUT's first line after power-on goes out right after its TX goes high, faster than a look at the idle
    /// levels could follow.
    Listen,
    /// On, TX driven, in this orientation.
    Line(Orientation),
}

/// The back-feed guard of `uart[0]` over a session: from one look at plug VBUS and the idle levels to the next, it
/// says what the level shifter does ([`UartGuard::poll`]).
///
/// The idle levels can be read only while the shifter is off. A line read high while plug VBUS was on says nothing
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

    /// One look, `elapsed_ms` after the last: plug VBUS now and the idle levels of SBU1 and SBU2 when the shifter
    /// is off (`None` while it is on). [`Drive::Park`] unless [`may_drive`] allows it; then the orientation once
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
            assert_eq!(super::holder(&c), None);
            assert_eq!(take(&mut c, holder), Ok(()));
            assert_eq!(function(&c), f);
            assert_eq!(super::holder(&c), Some(holder));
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

    /// Neither revision senses SBU on a pin that the boot functions hold.
    #[test]
    fn sense_pins_are_free_at_boot() {
        for rev in [Revision::A, Revision::B] {
            let c = Claims::boot(rev);
            for p in sense_pins(rev) {
                assert_eq!(c.holder(p), None, "{p:?} on {rev:?}");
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

    /// The guard's answers for `(plug VBUS, levels)` steps 5 ms apart, the shifter on while it says so; the
    /// levels are read while it is off, and while it listens when a look is due.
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
    fn swapped_uart_sends_on_sbu2() {
        let n = uart_pins(Orientation::Normal);
        assert_eq!(
            (n.swap, n.tx, n.rx, n.rx_direct),
            (false, SBU1_VT_USART3, SBU2_VT_USART3, SBU2)
        );
        let s = uart_pins(Orientation::Swapped);
        assert_eq!(
            (s.swap, s.tx, s.rx, s.rx_direct),
            (true, SBU2_VT_USART3, SBU1_VT_USART1, SBU1)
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
