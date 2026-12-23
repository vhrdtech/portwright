extern crate std;

use portwright_api::{Holder, PdCapsEnd, PdCapsError, RpCurrent, VbusMode};
use std::vec::Vec;
use ww_si::ww_numeric::NumericValue;
use ww_si::{Prefix, Second};

use super::*;
use crate::plug_sink::{DEBOUNCE_UPDATES, Levels, PlugSink};
use crate::power::{Sample, Switch};

const FREE: Plug = Plug {
    switch_on: false,
    cycling: false,
    plug_mv: Some(2_200),
    role: Role::Released,
    swd: false,
};

/// ADC updates a charger keeps its VBUS after Rd went off: longer than the debounce.
const VBUS_OFF_UPDATES: u8 = DEBOUNCE_UPDATES + 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    /// `plug.pd.caps`.
    Caps,
    /// The exchange is over, for any reason.
    End,
    /// `plug.vbus_mode` on; the button and the boot setting write the same way.
    PowerOn,
    PowerOff,
    /// `plug.vbus_cycle` or `vbus_pulse`, from the arming to its end.
    Cycle,
    ChargerIn,
    ChargerOut,
    ComputerIn,
    ComputerOut,
    /// Any reset, with `plug_vbus_at_boot` on.
    Reset,
    /// Time for every debounce.
    Settle,
}

const EVENTS: [Event; 11] = [
    Event::Caps,
    Event::End,
    Event::PowerOn,
    Event::PowerOff,
    Event::Cycle,
    Event::ChargerIn,
    Event::ChargerOut,
    Event::ComputerIn,
    Event::ComputerOut,
    Event::Reset,
    Event::Settle,
];

/// The board between a computer and a charger, with the rules as `fw/portwright/src/power.rs` joins them.
#[derive(Clone)]
struct Bench {
    session: Session,
    switch: Switch,
    rule: PlugSink,
    computer: bool,
    charger: bool,
    /// ADC updates the charger's VBUS stays, 0: off.
    charger_vbus: u8,
    /// Rd on the plug, from the session or from the board's own role.
    rd: bool,
}

impl Bench {
    fn new() -> Self {
        Bench {
            session: Session::after_reset(false, Role::Released),
            switch: Switch::new(true),
            rule: PlugSink::new(Role::Released),
            computer: true,
            charger: false,
            charger_vbus: 0,
            rd: false,
        }
    }

    fn powered(&self) -> bool {
        self.computer || self.charger_vbus > 0
    }

    fn receptacle_mv(&self) -> i32 {
        if self.computer { 5_000 } else { 2_200 }
    }

    fn plug_mv(&self) -> i32 {
        if self.charger_vbus > 0 {
            5_100
        } else if self.switch.enabled() {
            self.receptacle_mv()
        } else {
            2_200
        }
    }

    fn sample(&self) -> Sample {
        Sample {
            vbus_mv: self.receptacle_mv(),
            current_ma: 0,
            plug_mv: self.plug_mv(),
            above_rating: false,
            plug_above: None,
        }
    }

    fn power_on(&mut self) -> bool {
        let mode = VbusMode::ForceOn {
            max_voltage: volt(5_500),
        };
        self.switch.set_mode(mode, Some(self.sample()), 0).is_ok()
    }

    fn rd_off(&mut self) {
        if self.session.shows_rd() {
            self.rd = self.session.rd_off() == After::TakeOver;
            if self.rd {
                self.rule.set_role(Role::Sink);
            }
            self.sync();
        }
    }

    fn sync(&mut self) {
        self.switch.set_pd_sink(self.session.holds());
        self.switch.set_dut_supplies(self.rule.role() == Role::Sink);
    }

    fn update(&mut self) {
        // the charger
        if !self.charger {
            self.charger_vbus = 0;
        } else if self.rd {
            self.charger_vbus = VBUS_OFF_UPDATES;
        } else {
            self.charger_vbus = self.charger_vbus.saturating_sub(1);
        }
        // the board
        let wanted = self.rule.update(Levels {
            receptacle_mv: self.receptacle_mv(),
            plug_mv: self.plug_mv(),
            plug_switch_on: self.switch.enabled(),
        });
        match self.session.update(self.plug_mv(), wanted) {
            Change::TakeOver => self.rd_off(),
            Change::None if self.session.shows_rd() => {}
            Change::None | Change::Over => {
                if let Some(role) = wanted {
                    self.rd = role == Role::Sink;
                    self.rule.set_role(role);
                }
            }
        }
        self.sync();
    }

    fn event(&mut self, e: Event) {
        match e {
            Event::Caps => {
                let plug = Plug {
                    switch_on: self.switch.enabled(),
                    cycling: self.switch.cycling(),
                    plug_mv: Some(self.plug_mv()),
                    role: self.rule.role(),
                    swd: false,
                };
                if self.session.start(plug).is_ok() {
                    self.sync();
                    self.rd = true;
                }
            }
            Event::End => self.rd_off(),
            Event::PowerOn => {
                self.power_on();
            }
            Event::PowerOff => {
                let off = self.switch.set_mode(VbusMode::ForceOff, None, 0);
                assert_eq!(off, Ok(()), "off is never refused");
            }
            Event::Cycle => {
                if let Ok(token) = self.switch.cycle_arm() {
                    self.switch.cycle_off(token);
                    self.update();
                    let _ = self.switch.cycle_end(token, Some(self.sample()), 0);
                }
            }
            Event::ChargerIn => self.charger = true,
            Event::ChargerOut => self.charger = false,
            Event::ComputerIn => self.computer = true,
            Event::ComputerOut => self.computer = false,
            Event::Reset => {
                let held = self.session.holds() || self.rule.role() == Role::Sink;
                let role = if self.computer {
                    Role::Released
                } else {
                    Role::Sink
                };
                self.session = Session::after_reset(held, role);
                self.rule = PlugSink::new(role);
                self.switch = Switch::new(true);
                self.rd = role == Role::Sink;
                self.sync();
                self.power_on();
            }
            Event::Settle => {
                for _ in 0..3 * VBUS_OFF_UPDATES {
                    self.update();
                }
            }
        }
        self.update();
    }

    fn check(&self, order: &[Event]) {
        assert!(
            !(self.switch.enabled() && self.charger_vbus > 0),
            "two supplies on the plug: {order:?}"
        );
        assert!(
            !(self.switch.enabled() && self.session.holds()),
            "the switch is on in a session: {order:?}"
        );
        assert!(
            !self.session.shows_rd() || self.rd,
            "a session without Rd: {order:?}"
        );
        assert!(
            self.computer || self.rd,
            "a board that lives from the plug has no Rd: {order:?}"
        );
    }
}

/// Every order of the events up to `depth` of them. A board without any supply is off: the order ends there.
fn walk(bench: &Bench, order: &mut Vec<Event>, depth: usize, seen: &mut u32) {
    if depth == 0 {
        return;
    }
    for e in EVENTS {
        let mut next = bench.clone();
        order.push(e);
        next.event(e);
        if next.powered() {
            *seen += 1;
            // the computer's side is debounced: judge a settled board, and the supplies always
            if e == Event::Settle || next.computer {
                next.check(order);
            }
            walk(&next, order, depth - 1, seen);
        }
        order.pop();
    }
}

#[test]
fn two_supplies_never_meet_in_any_order_of_the_events() {
    let mut seen = 0;
    walk(&Bench::new(), &mut Vec::new(), 6, &mut seen);
    assert!(seen > 100_000, "only {seen} orders");
}

#[test]
fn a_reading_from_start_to_end() {
    let mut b = Bench::new();
    b.event(Event::ChargerIn);
    b.event(Event::Caps);
    assert!(b.session.shows_rd());
    assert!(!b.power_on(), "refused while Rd is shown");
    b.event(Event::End);
    assert!(b.session.holds() && !b.session.shows_rd());
    assert!(!b.power_on(), "refused while the charger's VBUS is there");
    b.event(Event::Settle);
    assert!(!b.session.holds());
    assert!(b.power_on(), "free again");
}

#[test]
fn a_reset_in_a_reading_keeps_the_switch_open_until_vbus_is_gone() {
    let mut b = Bench::new();
    for e in [Event::ChargerIn, Event::Caps, Event::Settle, Event::Reset] {
        b.event(e);
    }
    assert!(b.session.holds() && !b.session.shows_rd() && !b.rd);
    assert!(!b.switch.enabled(), "plug_vbus_at_boot is refused");
    b.event(Event::Settle);
    assert!(!b.session.holds());
}

#[test]
fn a_computer_that_leaves_hands_the_board_to_the_charger() {
    let mut b = Bench::new();
    for e in [
        Event::ChargerIn,
        Event::Caps,
        Event::Settle,
        Event::ComputerOut,
        Event::Settle,
    ] {
        b.event(e);
    }
    assert!(!b.session.holds());
    assert_eq!(b.rule.role(), Role::Sink);
    assert!(b.rd, "the board lives from the charger");
    // the computer comes back, both supplies are there: still no switch
    b.event(Event::ComputerIn);
    b.event(Event::Settle);
    assert!(!b.power_on());
}

#[test]
fn a_take_over_repeats_until_rd_is_off() {
    let mut s = Session::after_reset(false, Role::Released);
    s.start(FREE).unwrap();
    assert_eq!(s.update(5_000, None), Change::None);
    assert_eq!(s.update(5_000, Some(Role::Sink)), Change::TakeOver);
    assert_eq!(s.update(5_000, Some(Role::Sink)), Change::TakeOver);
    // the computer is back in time: the exchange that ends now just leaves
    let mut back = s;
    assert_eq!(back.update(5_000, None), Change::None);
    assert_eq!(back.rd_off(), After::Leave);
    assert_eq!(s.rd_off(), After::TakeOver);
    assert!(!s.holds());
}

#[test]
fn leaving_needs_vbus_off_for_the_debounce() {
    let mut s = Session::after_reset(true, Role::Released);
    for _ in 0..3 {
        // one update with VBUS back starts the count again
        for _ in 1..DEBOUNCE_UPDATES {
            assert_eq!(s.update(0, None), Change::None);
        }
        assert_eq!(s.update(5_000, None), Change::None);
    }
    for _ in 1..DEBOUNCE_UPDATES {
        assert_eq!(s.update(0, None), Change::None);
    }
    assert!(s.holds());
    assert_eq!(s.update(0, None), Change::Over);
    assert!(!s.holds());
}

#[test]
fn a_boot_from_the_plug_has_no_session() {
    assert!(!Session::after_reset(true, Role::Sink).holds());
    assert!(!Session::after_reset(false, Role::Released).holds());
}

#[test]
fn every_refusal_names_its_reason() {
    let mut s = Session::after_reset(false, Role::Released);
    let refused = [
        (
            Plug {
                switch_on: true,
                plug_mv: Some(5_000),
                ..FREE
            },
            PdCapsError::PlugVbusOn,
        ),
        (
            Plug {
                cycling: true,
                ..FREE
            },
            PdCapsError::PlugVbusOn,
        ),
        (
            Plug {
                plug_mv: Some(5_000),
                ..FREE
            },
            PdCapsError::PlugPowered { plug: volt(5_000) },
        ),
        (
            Plug {
                role: Role::Sink,
                plug_mv: Some(5_000),
                ..FREE
            },
            PdCapsError::BoardOnPlug,
        ),
        (
            Plug {
                plug_mv: None,
                ..FREE
            },
            PdCapsError::NoMeasurement,
        ),
        (
            Plug { swd: true, ..FREE },
            PdCapsError::InUse { by: Holder::Swd },
        ),
    ];
    for (plug, why) in refused {
        assert_eq!(s.start(plug), Err(why), "{plug:?}");
        assert!(!s.holds(), "{plug:?}");
    }
    assert_eq!(s.start(FREE), Ok(()));
    assert_eq!(s.start(FREE), Err(PdCapsError::Running));
    s.rd_off();
    assert_eq!(s.start(FREE), Err(PdCapsError::Running));
}

#[test]
fn the_wait_has_a_range() {
    let s = |v| Second::new(Prefix::Unit, NumericValue::U32(v));
    assert_eq!(wait_us(&s(1)), Ok(1_000_000));
    assert_eq!(wait_us(&s(60)), Ok(60_000_000));
    for bad in [s(0), s(61), s(u32::MAX)] {
        assert_eq!(
            wait_us(&bad),
            Err(PdCapsError::WaitRange {
                min: ww_si::Millis::new(WAIT_MS.0),
                max: ww_si::Millis::new(WAIT_MS.1)
            }),
            "{bad:?}"
        );
    }
}

#[test]
fn a_message_on_the_line_is_no_rp_level() {
    let rp = |looks: &[u8]| {
        let mut w = RpWatch::default();
        looks.iter().for_each(|v| w.look(*v));
        w.rp()
    };
    assert_eq!(rp(&[]), RpCurrent::None);
    assert_eq!(rp(&[0, 0, 1, 3, 1, 2, 1, 1]), RpCurrent::DefaultUsb);
    assert_eq!(rp(&[0, 2, 2, 1, 1]), RpCurrent::A1_5);
    assert_eq!(rp(&[3, 3]), RpCurrent::A3_0);
}

#[test]
fn a_report_as_the_api_has_it() {
    let mut r = Report {
        rp: RpCurrent::A3_0,
        vbus_mv: 5_100,
        revision: Some(3),
        objects: [0x0801_912C; OBJECTS_MAX],
        objects_len: 2,
        end: None,
    };
    assert_eq!(r.objects().len(), 2);
    assert_eq!(r.end(), Ok(PdCapsEnd::Contract));
    r.end = Some(End::NoVbus);
    assert_eq!(r.end(), Err(PdCapsError::NoCharger));
    r.end = Some(End::OverVoltage { mv: 9_000 });
    assert_eq!(r.end(), Ok(PdCapsEnd::OverVoltage { vbus: volt(9_000) }));
}
