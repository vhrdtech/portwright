//! Which side of the plug's CC the board takes: a 5 V sink when it runs from the plug alone, nothing otherwise
//! (`fw/portwright/src/plug_sink.rs`).
//!
//! The board runs from the receptacle or the plug, whichever VBUS is higher (D801 / D802). A USB-C source on the plug
//! keeps its VBUS on only while it sees Rd, so a board without receptacle VBUS shows Rd on the plug; one with
//! receptacle VBUS shows none, and never asks a device for VBUS.
//!
//! The role is decided twice: at every reset from one conversion of the receptacle VBUS ([`RECEPTACLE_CODE_MIN`]),
//! then by [`PlugSink`] from every ADC update:
//!
//! | Receptacle VBUS | Plug VBUS from the device | Role |
//! |---|---|---|
//! | off | on | [`Role::Sink`] |
//! | on | off | [`Role::Released`] |
//! | on | on | stays: the side that came first keeps its rules |
//! | off | off | stays: the board loses its supply, or a debug probe powers it |

/// Whether the plug shows Rd.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Rd on the plug: the device supplies the board. Plug VBUS stays off.
    Sink,
    /// No Rd on the plug: the board runs from the receptacle and may supply the device.
    Released,
}

/// A VBUS from here up is on, mV: below the 3.67 V a source may sag to with a load, above [`OFF_MV`].
pub const ON_MV: i32 = 3_600;
/// A VBUS below this is off, mV. Not vSafe0V (0.8 V): the leakage of the other side's diode through the 10K / 1K62
/// divider holds an open side up, about 2.2 V at 200 uA.
pub const OFF_MV: i32 = 3_000;
/// A level counts after this many ADC updates in a row (14.3 ms each).
pub const DEBOUNCE_UPDATES: u8 = 3;

/// The receptacle's VBUS sense (10K / 1K62) at reset, as a 12 bit code: from here up the receptacle has VBUS.
///
/// [`OFF_MV`] at VDDA = 3.3 V, and right at any VDDA: the code is a ratio to VDDA, and VDDA comes from VBUS through a
/// buck and an LDO, which only lower it. A receptacle that powers the board so has at least VDDA, which reads as
/// 3.3 V or more however far the supply has risen; one without VBUS reads its leakage.
pub const RECEPTACLE_CODE_MIN: u16 = vbus_code(OFF_MV, 3_300);

/// The code of a VBUS sense at `vbus_mv` with a supply of `vdda_mv`.
const fn vbus_code(vbus_mv: i32, vdda_mv: i32) -> u16 {
    // 11.62K / 1.62K; 21 V x 162 x 4095 is above i32, so the ratio is taken in two steps
    let pin_mv = vbus_mv * 162 / 1162;
    let code = pin_mv * 4095 / vdda_mv;
    if code > 4095 { 4095 } else { code as u16 }
}

/// One ADC update as the state machine reads it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Levels {
    pub receptacle_mv: i32,
    pub plug_mv: i32,
    /// The board's own switch feeds the plug: its VBUS says nothing of the device then.
    pub plug_switch_on: bool,
}

/// A debounced VBUS level.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Level {
    on: bool,
    /// Updates in a row that say the opposite.
    against: u8,
}

impl Level {
    pub(crate) const fn new(on: bool) -> Self {
        Level { on, against: 0 }
    }

    pub(crate) const fn is_on(self) -> bool {
        self.on
    }

    pub(crate) fn update(&mut self, mv: i32) {
        let differs = if self.on { mv < OFF_MV } else { mv >= ON_MV };
        if !differs {
            self.against = 0;
            return;
        }
        self.against += 1;
        if self.against >= DEBOUNCE_UPDATES {
            *self = Level::new(!self.on);
        }
    }
}

/// The role after the boot decision, from the ADC updates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlugSink {
    role: Role,
    receptacle: Level,
    device: Level,
}

impl PlugSink {
    /// `role` as the boot decided it, and the supply that decision means.
    pub const fn new(role: Role) -> Self {
        let sink = matches!(role, Role::Sink);
        PlugSink {
            role,
            receptacle: Level::new(!sink),
            device: Level::new(sink),
        }
    }

    pub const fn role(&self) -> Role {
        self.role
    }

    /// Whether the board gives the plug VBUS: its switch is on and there is receptacle VBUS to pass on. A switch left
    /// on while only the device supplies gives nothing.
    pub fn gives_vbus(&self, plug_switch_on: bool) -> bool {
        plug_switch_on && self.receptacle.on && self.role == Role::Released
    }

    /// Takes one ADC update and returns the role the board should change to, `None` while it has the right one. The
    /// answer repeats with every update until [`PlugSink::set_role`] confirms the change.
    pub fn update(&mut self, levels: Levels) -> Option<Role> {
        self.receptacle.update(levels.receptacle_mv);
        if levels.plug_switch_on {
            self.device = Level::new(false);
            return None;
        }
        self.device.update(levels.plug_mv);
        let wanted = match (self.receptacle.on, self.device.on) {
            (false, true) => Role::Sink,
            (true, false) => Role::Released,
            (true, true) | (false, false) => self.role,
        };
        (wanted != self.role).then_some(wanted)
    }

    /// The CC pins have `role` now.
    pub fn set_role(&mut self, role: Role) {
        self.role = role;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Event {
        ReceptacleOn,
        ReceptacleOff,
        PlugOn,
        PlugOff,
    }

    const EVENTS: [Event; 4] = [
        Event::ReceptacleOn,
        Event::ReceptacleOff,
        Event::PlugOn,
        Event::PlugOff,
    ];

    /// The board with both supplies, run until the levels settle after each event.
    struct Bench {
        sink: PlugSink,
        receptacle: bool,
        plug: bool,
        changes: u32,
    }

    impl Bench {
        fn boot(receptacle: bool, plug: bool) -> Self {
            let mv = if receptacle { 5_000 } else { 0 };
            let role = if vbus_code(mv, 3_300) >= RECEPTACLE_CODE_MIN {
                Role::Released
            } else {
                Role::Sink
            };
            let mut b = Bench {
                sink: PlugSink::new(role),
                receptacle,
                plug,
                changes: 0,
            };
            b.settle();
            b
        }

        fn levels(&self) -> Levels {
            // an open side reads the leakage of the other side's diode, not 0
            let mv = |on| if on { 4_700 } else { 2_200 };
            Levels {
                receptacle_mv: mv(self.receptacle),
                plug_mv: mv(self.plug),
                plug_switch_on: false,
            }
        }

        fn settle(&mut self) {
            for _ in 0..2 * DEBOUNCE_UPDATES {
                if let Some(role) = self.sink.update(self.levels()) {
                    self.sink.set_role(role);
                    self.changes += 1;
                }
            }
        }

        fn event(&mut self, e: Event) {
            match e {
                Event::ReceptacleOn => self.receptacle = true,
                Event::ReceptacleOff => self.receptacle = false,
                Event::PlugOn => self.plug = true,
                Event::PlugOff => self.plug = false,
            }
            self.settle();
        }
    }

    /// The table of the module docs, the only rule there is.
    fn expected(before: Role, receptacle: bool, plug: bool) -> Role {
        match (receptacle, plug) {
            (false, true) => Role::Sink,
            (true, false) => Role::Released,
            _ => before,
        }
    }

    #[test]
    fn every_order_of_the_four_events() {
        let mut orders = 0;
        for a in 0..4 {
            for b in 0..4 {
                for c in 0..4 {
                    for d in 0..4 {
                        let order = [a, b, c, d];
                        if (0..4).any(|i| !order.contains(&i)) {
                            continue;
                        }
                        orders += 1;
                        for (receptacle, plug) in
                            [(true, false), (false, true), (true, true), (false, false)]
                        {
                            let mut bench = Bench::boot(receptacle, plug);
                            for i in order {
                                let before = bench.sink.role();
                                let changes = bench.changes;
                                bench.event(EVENTS[i]);
                                let want = expected(before, bench.receptacle, bench.plug);
                                let at = (receptacle, plug, order, EVENTS[i]);
                                assert_eq!(bench.sink.role(), want, "{at:?}");
                                // one event never makes the role go there and back
                                let changed = u32::from(want != before);
                                assert_eq!(bench.changes - changes, changed, "{at:?}");
                            }
                        }
                    }
                }
            }
        }
        assert_eq!(orders, 24);
    }

    #[test]
    fn a_boot_takes_the_side_that_has_vbus() {
        assert_eq!(Bench::boot(true, false).sink.role(), Role::Released);
        assert_eq!(Bench::boot(false, true).sink.role(), Role::Sink);
        assert_eq!(Bench::boot(true, true).sink.role(), Role::Released);
        // a debug probe on 3.3 V
        assert_eq!(Bench::boot(false, false).sink.role(), Role::Sink);
    }

    #[test]
    fn a_later_computer_changes_nothing_until_the_device_stops() {
        let mut b = Bench::boot(false, true);
        b.event(Event::ReceptacleOn);
        assert_eq!(b.sink.role(), Role::Sink);
        b.event(Event::PlugOff);
        assert_eq!(b.sink.role(), Role::Released);
        // a device that supplies without being asked gets no Rd while the computer is there
        b.event(Event::PlugOn);
        assert_eq!(b.sink.role(), Role::Released);
        b.event(Event::ReceptacleOff);
        assert_eq!(b.sink.role(), Role::Sink);
    }

    #[test]
    fn the_own_switch_never_makes_a_sink() {
        let mut s = PlugSink::new(Role::Released);
        let on = |receptacle_mv| Levels {
            receptacle_mv,
            plug_mv: 5_000,
            plug_switch_on: true,
        };
        for _ in 0..10 {
            assert_eq!(s.update(on(5_000)), None);
        }
        for _ in 0..10 {
            assert_eq!(s.update(on(0)), None);
        }
        // switched off, the device's capacitors have to outlast the debounce with no receptacle VBUS
        let off = Levels {
            receptacle_mv: 0,
            plug_mv: 4_000,
            plug_switch_on: false,
        };
        assert_eq!(s.update(off), None);
        assert_eq!(s.update(off), None);
        assert_eq!(s.update(off), Some(Role::Sink));
    }

    #[test]
    fn a_plug_that_gets_vbus_is_never_a_sink() {
        for (receptacle, plug) in [(true, false), (false, true), (true, true), (false, false)] {
            let mut b = Bench::boot(receptacle, plug);
            for e in EVENTS {
                b.event(e);
                let gives = b.sink.gives_vbus(true);
                assert_eq!(gives, b.receptacle && b.sink.role() == Role::Released);
                assert!(!b.sink.gives_vbus(false));
            }
        }
    }

    #[test]
    fn a_switch_left_on_gives_nothing_once_the_receptacle_is_off() {
        let mut s = PlugSink::new(Role::Released);
        assert!(s.gives_vbus(true), "from the boot on");
        let back_fed = Levels {
            receptacle_mv: 0,
            plug_mv: 5_000,
            plug_switch_on: true,
        };
        for _ in 0..DEBOUNCE_UPDATES {
            assert_eq!(s.update(back_fed), None);
        }
        assert!(!s.gives_vbus(true));
    }

    #[test]
    fn short_dips_and_sags_change_nothing() {
        let mut s = PlugSink::new(Role::Sink);
        let at = |plug_mv| Levels {
            receptacle_mv: 5_000,
            plug_mv,
            plug_switch_on: false,
        };
        for _ in 0..10 {
            assert_eq!(s.update(at(5_000)), None);
            assert_eq!(s.update(at(0)), None);
            assert_eq!(s.update(at(0)), None);
        }
        // between the two thresholds
        for _ in 0..10 {
            assert_eq!(s.update(at(OFF_MV)), None);
        }
        assert_eq!(s.role(), Role::Sink);
    }

    #[test]
    fn an_unconfirmed_change_is_asked_again() {
        let mut s = PlugSink::new(Role::Released);
        let levels = Levels {
            receptacle_mv: 0,
            plug_mv: 5_000,
            plug_switch_on: false,
        };
        let asked = (0..10).filter(|_| s.update(levels).is_some()).count();
        assert_eq!(asked, 10 + 1 - usize::from(DEBOUNCE_UPDATES));
        assert_eq!(s.role(), Role::Released);
    }

    #[test]
    fn the_boot_code_holds_at_every_supply() {
        // VDDA rises with VBUS and is never above it: ADC minimum 1.62 V to 3.4 V
        for vdda_mv in (1_620..=3_400).step_by(20) {
            for vbus_mv in [vdda_mv + 300, 5_000, 21_000] {
                assert!(
                    vbus_code(vbus_mv, vdda_mv) >= RECEPTACLE_CODE_MIN,
                    "{vbus_mv} mV at VDDA {vdda_mv} mV"
                );
            }
        }
        // leakage from the plug side, and what the ROM's pull-up on PA3 (25K) leaves: under the threshold
        assert!(vbus_code(2_200, 3_300) < RECEPTACLE_CODE_MIN);
        let rom_pull_up_mv = 3_300 * 1_394 / (25_000 + 1_394);
        assert!((rom_pull_up_mv * 4095 / 3_300) < i32::from(RECEPTACLE_CODE_MIN));
        assert_eq!(RECEPTACLE_CODE_MIN, 518);
    }
}
