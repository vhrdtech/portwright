//! Edges of the bank pins (`gpio[].pin[].event`, API-15): which EXTI line a pin has, what an interrupt's pending bits
//! say happened, the queue to the server and the limit on how often a line may interrupt. The registers are
//! `fw/portwright/src/pin_events.rs`; the mock runs the same [`Line`].
//!
//! # Lines
//!
//! An EXTI line serves one pin number of all ports (RM0444 rev 6, 13.3.3). The six pins are PB8, PB9 (SBU1, SBU2),
//! PB1, PB3, PB4 and PB5 (H0..H3): lines 8, 9, 1, 3, 4 and 5, one each. Nothing else on the board uses a GPIO line: the
//! button (PA7, line 7) is read by the ADC, SWD and I2C are polled or have interrupts of their own. The wake-ups of the
//! UARTs, I2C, UCPD and USB are the direct lines 22 to 36 (table 65), which no pin shares.
//!
//! # What is counted
//!
//! EXTI keeps one pending bit per direction and no overrun flag. A line's two directions alternate, so two pending bits
//! are at least two edges, and their order follows from the level before. Both directions interrupt whatever the host
//! asked for, to keep that level known. Edges closer together than the interrupt takes to read the bits can merge into
//! the ones already pending: a pair that merged leaves no trace and is not counted.
//!
//! An edge that finds the queue full, or the line's share of interrupts used up ([`INTERRUPTS_MAX`] in
//! [`WINDOW_US`]), is dropped and closes the line. A closed line latches nothing, so what passes until it opens again is
//! unknown. [`Taken::Lost`] is therefore a lower bound: that many edges were dropped for certain.
//!
//! # Why a signal cannot starve the device
//!
//! Each interrupt spends the line's share, whatever it finds. Six lines can interrupt 6 * [`INTERRUPTS_MAX`] times in
//! [`WINDOW_US`], and a line opens again only after the server took its whole queue.

use crate::gpio::Bank;
use crate::pins::port_index;
use crate::ring::Ring;
use portwright_api::{GpioPort, McuPin};
use ww_gpio::{IoPinEnabledEvents, IoPinEvent};
use ww_si::{Prefix, Second, ww_numeric::NumericValue};

/// Pins with events: both banks' pins, the plug's first.
pub const LINES: usize = 6;
/// Edges a line keeps for the server.
pub const QUEUE_LEN: usize = 32;
/// Interrupts of a line in one [`WINDOW_US`], before it closes for the rest of it.
pub const INTERRUPTS_MAX: u8 = 64;
/// The time over which a line's interrupts are counted.
pub const WINDOW_US: u32 = 10_000;

const PINS: [McuPin; LINES] = {
    let (plug, header) = (Bank::Plug.pins(), Bank::Header.pins());
    [
        plug[0].mcu,
        plug[1].mcu,
        header[0].mcu,
        header[1].mcu,
        header[2].mcu,
        header[3].mcu,
    ]
};

/// The EXTI lines of the pins, one bit each. The build fails when two pins share a line or one is not on port B.
pub const LINE_MASK: u32 = {
    let mut mask = 0;
    let mut i = 0;
    while i < LINES {
        assert!(
            port_index(PINS[i].port) == port_index(GpioPort::B),
            "the EXTI port selection is port B for all"
        );
        assert!(mask & (1 << PINS[i].pin) == 0, "two pins on one EXTI line");
        mask |= 1 << PINS[i].pin;
        i += 1;
    }
    mask
};

/// The index of a bank's pin among the [`LINES`], `None` past the bank's end.
pub fn index(bank: Bank, pin: usize) -> Option<usize> {
    let first = match bank {
        Bank::Plug => 0,
        Bank::Header => Bank::Plug.pins().len(),
    };
    (pin < bank.pins().len()).then_some(first + pin)
}

/// The bank and the pin of `index`, as `gpio[].pin[]` counts them.
pub const fn at(index: usize) -> (u32, u32) {
    let plug = Bank::Plug.pins().len();
    if index < plug {
        (0, index as u32)
    } else {
        (1, (index - plug) as u32)
    }
}

/// The EXTI line of `index`: the pin's number on port B.
pub fn exti_line(index: usize) -> Option<u8> {
    PINS.get(index).map(|p| p.pin)
}

/// The index of the pin on `line` of port B.
pub fn on_line(line: u8) -> Option<usize> {
    PINS.iter().position(|p| p.pin == line)
}

/// The edges a host asked for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Sources {
    rising: bool,
    falling: bool,
}

/// Why a stream cannot open with the sources asked for.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SourcesError {
    /// A custom source: the pins have none.
    Custom,
    /// No source at all.
    Nothing,
}

impl Sources {
    /// Reads `enabled` of `gpio[].pin[].event`.
    pub fn from_api(enabled: &IoPinEnabledEvents<'_>) -> Result<Self, SourcesError> {
        if enabled.custom.iter().next().is_some() {
            return Err(SourcesError::Custom);
        }
        if !enabled.rising && !enabled.falling {
            return Err(SourcesError::Nothing);
        }
        Ok(Sources {
            rising: enabled.rising,
            falling: enabled.falling,
        })
    }

    const fn has(self, rising: bool) -> bool {
        if rising { self.rising } else { self.falling }
    }
}

/// One edge.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Edge {
    /// us since boot when the interrupt ran, wraps. The edge was before it.
    pub at_us: u32,
    pub rising: bool,
}

impl Edge {
    pub const fn to_api(self) -> IoPinEvent {
        if self.rising {
            IoPinEvent::RisingEdge
        } else {
            IoPinEvent::FallingEdge
        }
    }

    /// The device time of the edge.
    pub fn time(self) -> Second {
        Second::from_parts(Prefix::Micro, NumericValue::U32(self.at_us))
    }
}

/// What an interrupt read for one line.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Pending {
    pub rise: bool,
    pub fall: bool,
    /// The pin's level when nothing was pending any more after the bits were cleared, else `None`.
    pub settled: Option<bool>,
}

/// What the server takes from a line, in the order it happened.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Taken {
    Edge(Edge),
    /// At least this many edges were dropped here.
    Lost(u32),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum State {
    /// No stream, or the pin left its bank: the queue may still hold edges from before.
    Off,
    Open,
    /// Closed by the limit, until the queue is empty and the window over.
    Limited,
}

/// The events of one pin.
#[derive(Clone, Debug)]
pub struct Line {
    queue: Ring<Edge, QUEUE_LEN>,
    state: State,
    sources: Sources,
    /// The level after the last edge.
    high: bool,
    /// Edges dropped after those in the queue.
    lost: u32,
    window_start_us: u32,
    interrupts: u8,
}

impl Line {
    pub const fn new() -> Self {
        Line {
            queue: Ring::new(Edge {
                at_us: 0,
                rising: false,
            }),
            state: State::Off,
            sources: Sources {
                rising: false,
                falling: false,
            },
            high: false,
            lost: 0,
            window_start_us: 0,
            interrupts: 0,
        }
    }

    /// Starts over for a new stream, with the pin at `high` when its EXTI line opened.
    pub fn open(&mut self, sources: Sources, high: bool, now_us: u32) {
        while self.queue.pop().is_some() {}
        self.lost = 0;
        self.sources = sources;
        self.resume(high, now_us);
    }

    fn resume(&mut self, high: bool, now_us: u32) {
        self.state = State::Open;
        self.high = high;
        self.window_start_us = now_us;
        self.interrupts = 0;
    }

    /// The pin gives no events any more. Edges from before stay for the server.
    pub fn close(&mut self) {
        self.state = State::Off;
    }

    /// A stream runs on this pin, open or limited.
    pub fn is_on(&self) -> bool {
        self.state != State::Off
    }

    /// The level after the last edge.
    pub fn is_high(&self) -> bool {
        self.high
    }

    /// Takes in what the interrupt at `at_us` found. `false`: the EXTI line must close now.
    #[must_use]
    pub fn interrupt(&mut self, at_us: u32, pending: Pending) -> bool {
        if self.state != State::Open {
            return false;
        }
        if at_us.wrapping_sub(self.window_start_us) >= WINDOW_US {
            self.window_start_us = at_us;
            self.interrupts = 0;
        }
        self.interrupts = self.interrupts.saturating_add(1);
        let over = self.interrupts > INTERRUPTS_MAX;
        // An edge toward the level the line has already: the last interrupt saw it in `settled`, or the edge before it
        // came between the two reads and is still pending. The next interrupt counts both then.
        let away = if self.high {
            pending.fall
        } else {
            pending.rise
        };
        if away {
            self.edge(at_us, over);
            if pending.rise && pending.fall {
                self.edge(at_us, over);
            }
        }
        if pending.settled.is_some_and(|high| high != self.high) {
            self.edge(at_us, over);
        }
        // the two directions alternate, so one of the two interrupts past the share had an edge the host asked for, or
        // its bits hid one: closed either way
        if self.interrupts >= INTERRUPTS_MAX + 2 && self.state == State::Open {
            self.lose();
        }
        self.state == State::Open
    }

    fn lose(&mut self) {
        self.lost = self.lost.saturating_add(1);
        self.state = State::Limited;
    }

    /// The level changed. With `drop`, or no room, the edge is lost and the line closes.
    fn edge(&mut self, at_us: u32, drop: bool) {
        self.high = !self.high;
        if !self.sources.has(self.high) {
            return;
        }
        if drop || self.state == State::Limited || self.queue.len() == QUEUE_LEN {
            self.lose();
            return;
        }
        self.queue.push(Edge {
            at_us,
            rising: self.high,
        });
    }

    /// The next thing for the server. A limited line whose queue is empty opens again once its window is over:
    /// `unmask` opens the EXTI line and answers the pin's level.
    pub fn take(&mut self, now_us: u32, unmask: impl FnOnce() -> bool) -> Option<Taken> {
        if let Some((edge, _)) = self.queue.pop() {
            return Some(Taken::Edge(edge));
        }
        if self.lost > 0 {
            return Some(Taken::Lost(core::mem::take(&mut self.lost)));
        }
        if self.state != State::Limited || now_us.wrapping_sub(self.window_start_us) < WINDOW_US {
            return None;
        }
        let was_high = self.high;
        self.resume(unmask(), now_us);
        // another level than before: one more edge for certain
        (self.high != was_high && self.sources.has(self.high)).then_some(Taken::Lost(1))
    }
}

impl Default for Line {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    extern crate std;

    use super::*;
    use std::string::{String, ToString};
    use std::vec::Vec;

    const BOTH: Sources = Sources {
        rising: true,
        falling: true,
    };
    const RISING: Sources = Sources {
        rising: true,
        falling: false,
    };

    fn open(sources: Sources, high: bool) -> Line {
        let mut line = Line::new();
        line.open(sources, high, 0);
        line
    }

    fn pending(rise: bool, fall: bool, settled: Option<bool>) -> Pending {
        Pending {
            rise,
            fall,
            settled,
        }
    }

    /// One clean edge away from the line's level.
    fn toggle(line: &mut Line, at_us: u32) -> bool {
        let high = !line.is_high();
        line.interrupt(at_us, pending(high, !high, Some(high)))
    }

    /// Everything the server gets without the line opening again: `r` / `f`, and the edges lost.
    fn drain(line: &mut Line, now_us: u32) -> (String, u32) {
        let (mut edges, mut lost) = (String::new(), 0);
        while let Some(taken) = line.take(now_us, || panic!("the line must stay closed")) {
            match taken {
                Taken::Edge(e) => edges.push(if e.rising { 'r' } else { 'f' }),
                Taken::Lost(n) => lost += n,
            }
        }
        (edges, lost)
    }

    #[test]
    fn every_pin_has_a_line_of_its_own() {
        let lines: Vec<_> = (0..LINES).map(|i| exti_line(i).unwrap()).collect();
        assert_eq!(lines, [8, 9, 1, 3, 4, 5]);
        assert_eq!(LINE_MASK, 0b11_0011_1010);
        assert_eq!(exti_line(LINES), None);
        for i in 0..LINES {
            assert_eq!(on_line(exti_line(i).unwrap()), Some(i));
            let (bank, pin) = at(i);
            let bank = Bank::at(bank).unwrap();
            assert_eq!(index(bank, pin as usize), Some(i));
            assert_eq!(bank.pin(pin).unwrap().mcu, PINS[i]);
        }
        assert_eq!(on_line(7), None, "PA7 is the button's");
        assert_eq!(index(Bank::Plug, 2), None);
        assert_eq!(index(Bank::Header, 4), None);
    }

    #[test]
    fn sources_are_edges_only() {
        let api = |rising, falling, custom: &'static [ww_si::Index<ww_gpio::CustomEvent, u8>]| {
            Sources::from_api(&IoPinEnabledEvents {
                rising,
                falling,
                custom: shrink_wrap::RefVec::Slice { slice: custom },
            })
        };
        assert_eq!(api(true, true, &[]), Ok(BOTH));
        assert_eq!(api(true, false, &[]), Ok(RISING));
        assert_eq!(api(false, false, &[]), Err(SourcesError::Nothing));
        const CUSTOM: [ww_si::Index<ww_gpio::CustomEvent, u8>; 1] = [ww_si::Index::new(0)];
        assert_eq!(api(true, true, &CUSTOM), Err(SourcesError::Custom));
    }

    #[test]
    fn an_edge_carries_the_time_of_its_interrupt() {
        let mut line = open(BOTH, false);
        assert!(toggle(&mut line, 120));
        assert!(toggle(&mut line, 350));
        let mut take = || line.take(400, || panic!("open already"));
        assert_eq!(
            take(),
            Some(Taken::Edge(Edge {
                at_us: 120,
                rising: true
            }))
        );
        assert_eq!(
            take(),
            Some(Taken::Edge(Edge {
                at_us: 350,
                rising: false
            }))
        );
        assert_eq!(take(), None);
    }

    #[test]
    fn two_pending_bits_are_ordered_by_the_level_before() {
        for (high, edges) in [(false, "rf"), (true, "fr")] {
            let mut line = open(BOTH, high);
            assert!(line.interrupt(1, pending(true, true, Some(high))));
            assert_eq!(drain(&mut line, 2), (edges.to_string(), 0), "from {high}");
            assert_eq!(line.is_high(), high);
        }
    }

    #[test]
    fn a_level_the_bits_do_not_explain_is_one_more_edge() {
        // up, down, up: the second rise merged into the first one's bit
        let mut line = open(BOTH, false);
        assert!(line.interrupt(1, pending(true, true, Some(true))));
        assert_eq!(drain(&mut line, 2), ("rfr".to_string(), 0));
        // its own bit, set after the level was read: the same edge, not another
        assert!(line.interrupt(2, pending(true, false, Some(true))));
        assert_eq!(drain(&mut line, 3), (String::new(), 0));
        // with an edge pending again the level says nothing
        assert!(line.interrupt(4, pending(false, true, None)));
        assert_eq!(drain(&mut line, 5), ("f".to_string(), 0));
    }

    #[test]
    fn only_the_edges_asked_for_are_told() {
        let mut line = open(RISING, true);
        for t in 1..=5 {
            assert!(toggle(&mut line, t));
        }
        assert_eq!(drain(&mut line, 6), ("rr".to_string(), 0));
    }

    #[test]
    fn a_full_queue_closes_the_line() {
        let mut line = open(BOTH, false);
        for t in 0..QUEUE_LEN as u32 {
            assert!(toggle(&mut line, t));
        }
        assert!(!toggle(&mut line, 100));
        // one that was already on its way
        assert!(!toggle(&mut line, 101));
        let (edges, lost) = drain(&mut line, WINDOW_US - 1);
        assert_eq!(edges.len(), QUEUE_LEN);
        assert_eq!(lost, 1);
        // the window is over: open again, at the level before, so no more edges are known
        assert!(line.is_high(), "33 edges from low");
        assert_eq!(line.take(WINDOW_US, || true), None);
        assert!(toggle(&mut line, WINDOW_US + 1));
        assert_eq!(drain(&mut line, WINDOW_US + 2), ("f".to_string(), 0));
    }

    #[test]
    fn a_line_opens_again_only_with_an_empty_queue() {
        let mut line = open(BOTH, false);
        while toggle(&mut line, 1) {}
        let mut opened = 0;
        for _ in 0..QUEUE_LEN {
            let taken = line.take(5 * WINDOW_US, || {
                opened += 1;
                true
            });
            assert!(matches!(taken, Some(Taken::Edge(_))), "{taken:?}");
        }
        assert_eq!(opened, 0);
        assert_eq!(line.take(5 * WINDOW_US, || true), Some(Taken::Lost(1)));
        assert_eq!(line.take(5 * WINDOW_US, || false), Some(Taken::Lost(1)));
        assert_eq!(line.take(5 * WINDOW_US, || panic!("open")), None);
    }

    /// A line whose queue is taken at once still interrupts at most `INTERRUPTS_MAX` + 1 times in a window.
    #[test]
    fn a_fast_signal_gets_its_share_and_no_more() {
        for sources in [BOTH, RISING] {
            let mut line = open(sources, false);
            let (mut masked, mut interrupts, mut lost) = (false, 0_u32, 0);
            const WINDOWS: u32 = 20;
            for t in 0..WINDOWS * WINDOW_US {
                // an edge every us
                if !masked {
                    interrupts += 1;
                    masked = !toggle(&mut line, t);
                }
                while let Some(taken) = line.take(t, || {
                    masked = false;
                    t % 2 == 0
                }) {
                    if let Taken::Lost(n) = taken {
                        lost += n;
                    }
                }
            }
            // one more for a stream of one direction: the line closes at an edge the host asked for
            let max = WINDOWS * (u32::from(INTERRUPTS_MAX) + 2);
            assert!(interrupts <= max, "{interrupts} of at most {max}");
            assert!(interrupts >= WINDOWS * u32::from(INTERRUPTS_MAX));
            assert!(lost >= WINDOWS - 1, "each window tells a loss: {lost}");
        }
    }

    /// Bits that never explain an edge must not keep the line open.
    #[test]
    fn interrupts_without_an_edge_use_the_share_too() {
        let mut line = open(BOTH, true);
        let mut interrupts = 1;
        while line.interrupt(1, pending(true, false, None)) {
            interrupts += 1;
        }
        assert_eq!(interrupts, u32::from(INTERRUPTS_MAX) + 2);
        assert_eq!(drain(&mut line, 2), (String::new(), 1));
    }

    #[test]
    fn an_edge_between_the_two_reads_is_counted_by_the_next_interrupt() {
        // high; the fall and the rise came after the falling bit was read: only the rising one is seen first
        let mut line = open(BOTH, true);
        assert!(line.interrupt(1, pending(true, false, None)));
        assert!(line.interrupt(2, pending(false, true, Some(true))));
        assert_eq!(drain(&mut line, 3), ("fr".to_string(), 0));
    }

    #[test]
    fn a_slow_signal_loses_nothing() {
        let mut line = open(BOTH, false);
        for t in 1..=10_000_u32 {
            // 5 kHz edges, across the wrap of the time
            assert!(toggle(&mut line, (t * 200).wrapping_sub(500_000)));
            assert_eq!(drain(&mut line, 0).1, 0, "edge {t}");
        }
    }

    #[test]
    fn a_closed_pin_keeps_the_edges_from_before() {
        let mut line = open(BOTH, false);
        assert!(toggle(&mut line, 1));
        line.close();
        assert!(!line.is_on());
        assert!(!toggle(&mut line, 2));
        assert_eq!(drain(&mut line, 5 * WINDOW_US), ("r".to_string(), 0));
        // a new stream starts empty
        assert!(!toggle(&mut line, 3));
        line.open(BOTH, true, 4);
        assert!(line.is_on() && line.is_high());
        assert_eq!(drain(&mut line, 5), (String::new(), 0));
    }
}
