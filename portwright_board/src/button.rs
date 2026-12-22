//! Push button SW202 and slide switch SW201 on one ADC input (PA7), decoded from its voltage.
//!
//! R217 (10 kOhm) pulls PA7 up to the MCU's supply, the switch pulls it down through R218 (470 kOhm) and the button
//! through R219 (10 kOhm); C207 (100 nF) filters it, 1 ms with R217. As a fraction of VDDA, and at 3.3 V:
//!
//! | Button | Switch | Level | At 3.3 V |
//! |---|---|---|---|
//! | released | off | 1 | 3.300 V |
//! | released | on | 0.979 | 3.231 V |
//! | pressed | off | 0.500 | 1.650 V |
//! | pressed | on | 0.495 | 1.633 V |
//!
//! Levels are compared as fractions of the measured VDDA, so the supply cancels out.
//!
//! The switch is 70 mV apart while the button is released and 17 mV while it is pressed. So it is read only while the
//! button is released, from the mean of [`SWITCH_READINGS`] readings that agree within [`SETTLED_SPREAD`]. While
//! the button is held the last position stays, and a change made meanwhile is reported after the release. When the
//! button is held since boot the position is unknown (`None`) until the release.
//!
//! A press and a release sweep the input through the level of "switch on". Such a reading differs from its neighbours,
//! so it moves the button's state only and never the switch's.

/// Time the button's level must last to be accepted: at least two ADC updates, one per ~15 ms.
pub const DEBOUNCE_MS: u32 = 40;
/// Time a level that fits no state must last to be reported as a fault. Shorter ones are transitions.
pub const FAULT_DEBOUNCE_MS: u32 = 500;
/// Readings averaged for the switch.
pub const SWITCH_READINGS: usize = 4;

const PULL_UP_OHM: u32 = 10_000;
const BUTTON_OHM: u32 = 10_000;
const SWITCH_OHM: u32 = 470_000;

/// Fractions of VDDA are in 1/65536.
const ONE: u32 = 1 << 16;

/// Level of a pull-down of `ohm`.
const fn level(ohm: u32) -> u32 {
    let sum = (PULL_UP_OHM + ohm) as u64;
    ((((ohm as u64) << 16) + sum / 2) / sum) as u32
}

const SWITCH_ON: u32 = level(SWITCH_OHM);
/// Halfway between switch off and on, 3.266 V at 3.3 V.
const SWITCH_THRESHOLD: u32 = (ONE + SWITCH_ON) / 2;
/// Readings for the switch may differ by a quarter of the gap between off and on, 17 mV at 3.3 V.
const SETTLED_SPREAD: u32 = (ONE - SWITCH_ON) / 4;
/// Lowest level of a released button: as far below "on" as "off" is above it, 3.163 V at 3.3 V.
const RELEASED_MIN: u32 = SWITCH_ON - (ONE - SWITCH_ON);
/// Levels of a pressed button, 1.45 V to 1.85 V at 3.3 V: the switch, 1 % resistors, a worn contact.
const PRESSED_MIN: u32 = level(BUTTON_OHM) * 88 / 100;
const PRESSED_MAX: u32 = level(BUTTON_OHM) * 112 / 100;

/// Position of the slide switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Switch {
    On,
    Off,
}

/// State of the push button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Button {
    Pressed,
    Released,
}

/// One ADC update of PA7.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reading {
    pub pin_mv: u16,
    pub vdda_mv: u16,
    /// When it was taken, ms since boot (wraps). Also tells a new reading from one already seen.
    pub t_ms: u32,
}

/// What the inputs are. `None`: not known yet, or the voltage fits no state.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct State {
    pub button: Option<Button>,
    pub switch: Option<Switch>,
}

/// A button edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum ButtonEvent {
    Pressed,
    /// `held_ms` is `None` when the button was held since boot: that release ends no press.
    Released {
        held_ms: Option<u32>,
    },
}

/// Changes one reading brought. The first known state after boot is not a change.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Events {
    pub button: Option<ButtonEvent>,
    pub switch: Option<Switch>,
}

/// What one reading says about the button.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Band {
    Pressed,
    Released,
    /// In between, or below a pressed button: a transition, or a fault when it lasts.
    None,
}

impl Band {
    fn of(level: u32) -> Self {
        match level {
            RELEASED_MIN.. => Band::Released,
            PRESSED_MIN..=PRESSED_MAX => Band::Pressed,
            _ => Band::None,
        }
    }
}

/// Decodes the readings of PA7 in the order they were taken.
#[derive(Debug)]
pub struct Decoder {
    state: State,
    /// Last known ones, kept through a fault: a change across it is still an edge.
    last_button: Option<Button>,
    last_switch: Option<Switch>,
    pressed_at: Option<u32>,
    band: Band,
    band_since: u32,
    /// Levels of the released button since its band began, newest last; the first `filled` are valid.
    levels: [u32; SWITCH_READINGS],
    filled: usize,
    last_t_ms: Option<u32>,
}

impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    pub const fn new() -> Self {
        Self {
            state: State {
                button: None,
                switch: None,
            },
            last_button: None,
            last_switch: None,
            pressed_at: None,
            band: Band::None,
            band_since: 0,
            levels: [0; SWITCH_READINGS],
            filled: 0,
            last_t_ms: None,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    /// Takes the latest reading at `now_ms`; one seen before changes nothing. `None` while the ADC has none, which
    /// counts as a level that fits no state.
    pub fn on_reading(&mut self, reading: Option<Reading>, now_ms: u32) -> Events {
        let (band, level, t_ms) = match reading {
            Some(r) if self.last_t_ms == Some(r.t_ms) => return Events::default(),
            Some(r) => {
                let level = (u32::from(r.pin_mv) << 16)
                    .checked_div(u32::from(r.vdda_mv))
                    .unwrap_or(0);
                (Band::of(level), level, r.t_ms)
            }
            None => (Band::None, 0, now_ms),
        };
        self.last_t_ms = reading.map(|r| r.t_ms);

        if band != self.band {
            // this reading may have seen the edge itself: it isn't used for the switch
            self.band = band;
            self.band_since = t_ms;
            self.filled = 0;
        } else if band == Band::Released {
            self.push_level(level);
        }

        let lasted = t_ms.wrapping_sub(self.band_since);
        let mut events = Events::default();
        match band {
            Band::None if lasted >= FAULT_DEBOUNCE_MS => self.state = State::default(),
            Band::Pressed if lasted >= DEBOUNCE_MS => {
                events.button = self.set_button(Button::Pressed, t_ms);
            }
            Band::Released if lasted >= DEBOUNCE_MS => {
                events.button = self.set_button(Button::Released, t_ms);
                events.switch = self.settled_switch().and_then(|s| self.set_switch(s));
            }
            _ => {}
        }
        events
    }

    fn push_level(&mut self, level: u32) {
        if self.filled < SWITCH_READINGS {
            self.levels[self.filled] = level;
            self.filled += 1;
        } else {
            self.levels.rotate_left(1);
            self.levels[SWITCH_READINGS - 1] = level;
        }
    }

    /// The switch position the last readings agree on.
    fn settled_switch(&self) -> Option<Switch> {
        if self.filled < SWITCH_READINGS {
            return None;
        }
        let (mut min, mut max, mut sum) = (u32::MAX, 0, 0);
        for &l in &self.levels {
            min = min.min(l);
            max = max.max(l);
            sum += l;
        }
        if max - min > SETTLED_SPREAD {
            return None;
        }
        Some(if sum / SWITCH_READINGS as u32 > SWITCH_THRESHOLD {
            Switch::Off
        } else {
            Switch::On
        })
    }

    fn set_switch(&mut self, switch: Switch) -> Option<Switch> {
        self.state.switch = Some(switch);
        let changed = self
            .last_switch
            .replace(switch)
            .is_some_and(|l| l != switch);
        changed.then_some(switch)
    }

    fn set_button(&mut self, button: Button, t_ms: u32) -> Option<ButtonEvent> {
        self.state.button = Some(button);
        let last = self.last_button.replace(button);
        match (last, button) {
            (Some(Button::Released), Button::Pressed) => {
                self.pressed_at = Some(t_ms);
                Some(ButtonEvent::Pressed)
            }
            (Some(Button::Pressed), Button::Released) => Some(ButtonEvent::Released {
                held_ms: self.pressed_at.take().map(|at| t_ms.wrapping_sub(at)),
            }),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    /// ADC update period, ms.
    const UPDATE_MS: u32 = 15;
    /// R217 with C207, ms.
    const TAU_MS: f64 = 1.0;

    /// The input on a simulated board, sampled as the firmware does: a mean over the update.
    struct Bench {
        decoder: Decoder,
        vdda: f64,
        pull_up: f64,
        button_ohm: f64,
        switch_ohm: f64,
        offset_mv: f64,
        v: f64,
        /// Tenths of a ms.
        t: u32,
        events: Vec<Events>,
    }

    impl Bench {
        fn new() -> Self {
            Self {
                decoder: Decoder::new(),
                vdda: 3300.0,
                pull_up: 10e3,
                button_ohm: 10e3,
                switch_ohm: 470e3,
                offset_mv: 0.0,
                v: 3300.0,
                t: 0,
                events: Vec::new(),
            }
        }

        fn target(&self, pressed: bool, on: bool) -> f64 {
            let mut g = 0.0;
            if pressed {
                g += 1.0 / self.button_ohm;
            }
            if on {
                g += 1.0 / self.switch_ohm;
            }
            self.vdda / (1.0 + self.pull_up * g)
        }

        /// Holds the inputs for `ms`.
        fn hold(&mut self, pressed: bool, on: bool, ms: u32) -> State {
            let target = self.target(pressed, on);
            self.drive(ms, |_| target)
        }

        /// Runs `ms` with the pin heading for `target(tenth of a ms)`.
        fn drive(&mut self, ms: u32, target: impl Fn(u32) -> f64) -> State {
            let mut sum = 0.0;
            for i in 0..ms * 10 {
                self.v += (target(i) - self.v) * (1.0 - (-0.1 / TAU_MS).exp());
                sum += self.v;
                self.t += 1;
                if self.t.is_multiple_of(UPDATE_MS * 10) {
                    let n = f64::from((i + 1).min(UPDATE_MS * 10));
                    let mv = (sum / n + self.offset_mv).clamp(0.0, self.vdda);
                    self.read(mv);
                    sum = 0.0;
                }
            }
            self.decoder.state()
        }

        fn read(&mut self, mv: f64) {
            let t_ms = self.t / 10;
            let reading = Reading {
                pin_mv: mv.round() as u16,
                vdda_mv: self.vdda.round() as u16,
                t_ms,
            };
            let e = self.decoder.on_reading(Some(reading), t_ms);
            if e != Events::default() {
                self.events.push(e);
            }
        }

        fn switch_events(&self) -> Vec<Switch> {
            self.events.iter().filter_map(|e| e.switch).collect()
        }

        fn button_events(&self) -> Vec<ButtonEvent> {
            self.events.iter().filter_map(|e| e.button).collect()
        }
    }

    fn state(button: Button, switch: Switch) -> State {
        State {
            button: Some(button),
            switch: Some(switch),
        }
    }

    #[test]
    fn levels_are_those_of_the_board() {
        let mv = |l: u32| (l * 3300) >> 16;
        assert_eq!(mv(SWITCH_ON), 3231);
        assert_eq!(mv(SWITCH_THRESHOLD), 3265);
        assert_eq!(mv(RELEASED_MIN), 3162);
        assert_eq!((mv(PRESSED_MIN), mv(PRESSED_MAX)), (1451, 1847));
    }

    #[test]
    fn every_state_over_tolerance_and_vdda() {
        for vdda in [3000.0, 3135.0, 3300.0, 3465.0, 3600.0] {
            for up in [0.98, 1.0, 1.02] {
                for down in [0.98, 1.0, 1.02] {
                    for offset_mv in [-5.0, 0.0, 5.0] {
                        for (sw, on) in [(Switch::On, true), (Switch::Off, false)] {
                            let mut b = Bench::new();
                            b.vdda = vdda;
                            b.v = vdda;
                            b.pull_up *= up;
                            b.button_ohm *= down;
                            b.switch_ohm *= down;
                            b.offset_mv = offset_mv;
                            let what = (vdda, up, down, offset_mv, sw);
                            let released = b.hold(false, on, 200);
                            assert_eq!(released, state(Button::Released, sw), "{what:?}");
                            let pressed = b.hold(true, on, 200);
                            assert_eq!(pressed, state(Button::Pressed, sw), "{what:?}");
                            b.hold(false, on, 200);
                            assert!(b.switch_events().is_empty(), "{what:?}");
                            assert_eq!(b.button_events().len(), 2, "{what:?}");
                        }
                    }
                }
            }
        }
    }

    /// Presses sweep through the level of "on" at every phase of the ADC updates and at every length.
    #[test]
    fn presses_never_move_the_switch() {
        for on in [false, true] {
            for phase in 0..UPDATE_MS {
                for held in 1..120 {
                    let mut b = Bench::new();
                    b.hold(false, on, 150 + phase);
                    b.hold(true, on, held);
                    b.hold(false, on, 150);
                    assert!(b.switch_events().is_empty(), "{on} {phase} {held}");
                    let presses = b.button_events().len();
                    assert!(matches!(presses, 0 | 2), "{on} {phase} {held}");
                    if held >= 75 {
                        assert_eq!(presses, 2, "{on} {phase} {held}");
                    }
                }
            }
        }
    }

    /// A finger can move the voltage slower than the filter does.
    #[test]
    fn a_slow_sweep_never_moves_the_switch() {
        for ms in [5, 20, 50, 100, 200] {
            let mut b = Bench::new();
            b.hold(false, false, 150);
            let (high, low) = (b.target(false, false), b.target(true, false));
            let ramp = move |i: u32| f64::from(i) / f64::from(ms * 10) * (high - low);
            b.drive(ms, |i| high - ramp(i));
            b.hold(true, false, 100);
            b.drive(ms, |i| low + ramp(i));
            b.hold(false, false, 150);
            assert!(b.switch_events().is_empty(), "{ms} ms");
            assert_eq!(b.button_events().len(), 2, "{ms} ms");
        }
    }

    #[test]
    fn contact_bounce_is_one_change() {
        let mut b = Bench::new();
        b.hold(false, false, 150);
        for i in 0..20 {
            b.hold(false, i % 2 == 0, 3);
        }
        b.hold(false, true, 150);
        assert_eq!(b.switch_events(), [Switch::On]);
        for i in 0..10 {
            b.hold(i % 2 == 0, true, 2);
        }
        b.hold(true, true, 150);
        assert_eq!(b.button_events(), [ButtonEvent::Pressed]);
    }

    #[test]
    fn switch_moved_while_held_is_reported_after_the_release() {
        let mut b = Bench::new();
        b.hold(false, false, 150);
        b.hold(true, false, 100);
        assert_eq!(
            b.hold(true, true, 300),
            state(Button::Pressed, Switch::Off),
            "keeps the last position"
        );
        assert!(b.switch_events().is_empty());
        assert_eq!(
            b.hold(false, true, 150),
            state(Button::Released, Switch::On)
        );
        assert_eq!(b.switch_events(), [Switch::On]);
    }

    #[test]
    fn held_since_boot_leaves_the_switch_unknown() {
        for (on, sw) in [(false, Switch::Off), (true, Switch::On)] {
            let mut b = Bench::new();
            b.v = b.target(true, on);
            let held = b.hold(true, on, 500);
            assert_eq!(held.button, Some(Button::Pressed));
            assert_eq!(held.switch, None);
            assert_eq!(b.hold(false, on, 150), state(Button::Released, sw));
            assert!(b.switch_events().is_empty(), "first position, no change");
            assert_eq!(b.button_events(), [ButtonEvent::Released { held_ms: None }]);
        }
    }

    #[test]
    fn press_reports_the_time_held() {
        let mut b = Bench::new();
        b.hold(false, false, 150);
        b.hold(true, false, 300);
        b.hold(false, false, 150);
        assert_eq!(
            b.button_events(),
            [
                ButtonEvent::Pressed,
                ButtonEvent::Released { held_ms: Some(300) }
            ]
        );
    }

    #[test]
    fn a_lasting_fault_makes_both_unknown() {
        for mv in [0.0, 1000.0, 2500.0] {
            let mut b = Bench::new();
            b.hold(false, true, 150);
            assert_eq!(b.drive(400, |_| mv).switch, Some(Switch::On), "{mv} mV");
            assert_eq!(b.drive(300, |_| mv), State::default(), "{mv} mV");
            // the change across the fault is still reported
            b.hold(false, false, 150);
            assert_eq!(b.switch_events(), [Switch::Off], "{mv} mV");
        }
    }

    #[test]
    fn no_readings_is_a_fault_too() {
        let mut b = Bench::new();
        b.hold(false, true, 150);
        for t in 0..60 {
            b.decoder.on_reading(None, 150 + t * 10);
        }
        assert_eq!(b.decoder.state(), State::default());
        let dead = Reading {
            pin_mv: 0,
            vdda_mv: 0,
            t_ms: 2000,
        };
        assert_eq!(
            b.decoder.on_reading(Some(dead), 2000),
            Events::default(),
            "no division by zero"
        );
    }

    /// The task polls faster than the ADC updates: one reading seen twice must not count twice.
    #[test]
    fn a_repeated_reading_counts_once() {
        let mut d = Decoder::new();
        for now in 0..400 {
            let r = Reading {
                pin_mv: 3300,
                vdda_mv: 3300,
                t_ms: 7,
            };
            d.on_reading(Some(r), now);
        }
        assert_eq!(d.state(), State::default());
    }
}
