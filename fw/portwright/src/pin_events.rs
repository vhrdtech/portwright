//! Edges of the bank pins (`gpio[].pin[].event`, API-15): the EXTI lines and their interrupts. What the pending bits
//! mean, the queue and the limit on interrupts are `portwright_board::pin_events`, unit-tested on the host. Not run on
//! a board yet.
//!
//! [`init`] sets the port and both triggers of the six lines once; from then on only IMR1 opens and closes a line.
//! A trigger written later could lose an edge: one that comes "during writing of the register" sets no pending bit
//! (RM0444 rev 6, 13.5.1 and 13.5.2). A masked line latches nothing (13.3.1). ES0548 rev 4 has no entry for EXTI.
//!
//! The handlers run at P3, below everything else that interrupts: the power cut, USB, DMA and the time driver (P0), the
//! PD executor (P1) and CAN (P2). The over-current cut itself is hardware (`src/pwr_cut.rs`). An edge's time is read in
//! the handler after its pending bit, so it is late by the entry, by whatever runs at a higher priority, by critical
//! sections and by up to three other lines of the same vector. How long that is has not been measured.
//!
//! The vectors are defined here and embassy's `ExtiInput` needs them bound to its own handler, so a second user of
//! these interrupts does not link. A line someone opens through the registers is refused by [`open`].

use core::cell::RefCell;

use cnt::cnt;
use embassy_stm32::interrupt;
use embassy_stm32::interrupt::{InterruptExt, Priority};
use embassy_stm32::pac::{EXTI, GPIOB};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::Instant;
use portwright_api::{GpioPort, McuPin};
use portwright_board::pin_events::{EXTI_LINES, LINE_MASK, LINES, Line, Pending, Sources, Taken};

/// Port B in EXTI_EXTICRx (RM0444 rev 6, 13.5.7).
const PORT_B: u8 = 1;

/// EXTI_EXTICR1..4 with the port of our lines, 8 bits a line. They are 0 (port A) from reset, and nothing else writes
/// them.
const EXTICR: [u32; 4] = {
    let mut registers = [0; 4];
    let mut n = 0;
    while n < 16 {
        if LINE_MASK & (1 << n) != 0 {
            registers[n / 4] |= (PORT_B as u32) << (8 * (n % 4));
        }
        n += 1;
    }
    registers
};

static STATE: Mutex<CriticalSectionRawMutex, RefCell<[Line; LINES]>> =
    Mutex::new(RefCell::new([const { Line::new() }; LINES]));

/// Another function has the EXTI line of the pin.
pub struct LineTaken;

/// Connects the lines to port B and sets their triggers, every line still closed.
pub fn init() {
    critical_section::with(|_| {
        for (register, ports) in EXTICR.into_iter().enumerate() {
            EXTI.exticr(register).write(|w| w.0 = ports);
        }
        EXTI.rtsr(0).modify(|w| w.0 |= LINE_MASK);
        EXTI.ftsr(0).modify(|w| w.0 |= LINE_MASK);
    });
    // embassy enables the three at start, at P0
    interrupt::EXTI0_1.set_priority(Priority::P3);
    interrupt::EXTI2_3.set_priority(Priority::P3);
    interrupt::EXTI4_15.set_priority(Priority::P3);
}

fn now_us() -> u32 {
    Instant::now().as_micros() as u32
}

/// The rising and the falling pending bits. Inside a critical section.
fn pending() -> (u32, u32) {
    (EXTI.rpr(0).read().0, EXTI.fpr(0).read().0)
}

/// Clears pending bits by writing ones, only those given.
fn clear(rise: u32, fall: u32) {
    EXTI.rpr(0).write(|w| w.0 = rise);
    EXTI.fpr(0).write(|w| w.0 = fall);
}

fn is_high(bit: u32) -> bool {
    GPIOB.idr().read().0 & bit != 0
}

/// Closes the line and forgets what is pending. Inside a critical section.
fn mask(bit: u32) {
    EXTI.imr(0).modify(|w| w.0 &= !bit);
    clear(bit, bit);
}

/// Opens the line and answers the level its first edge starts from. Inside a critical section.
fn unmask(bit: u32) -> bool {
    clear(bit, bit);
    EXTI.imr(0).modify(|w| w.0 |= bit);
    let high = is_high(bit);
    let (rise, fall) = pending();
    // an edge that is pending already is the interrupt's: the level before it
    match (rise & bit != 0, fall & bit != 0) {
        (true, false) => false,
        (false, true) => true,
        _ => high,
    }
}

/// Runs `f` on the events of pin `index` and its EXTI line, `None` past the last pin.
fn with_line<R>(index: usize, f: impl FnOnce(&mut Line, u8) -> R) -> Option<R> {
    let n = *EXTI_LINES.get(index)?;
    STATE.lock(|s| Some(f(s.borrow_mut().get_mut(index)?, n)))
}

/// Starts the events of pin `index` (`portwright_board::pin_events::index`), over again when they run already.
pub fn open(index: usize, sources: Sources) -> Result<(), LineTaken> {
    let is_open = with_line(index, |line, n| {
        let (bit, register) = (1 << n, usize::from(n / 4));
        // open while no stream has it: another function's
        let foreign = EXTI.imr(0).read().0 & bit != 0 && !line.is_on();
        let moved = EXTICR.get(register) != Some(&EXTI.exticr(register).read().0);
        if foreign || moved {
            cnt!(pin_event_line_taken: u32, warn);
            return false;
        }
        mask(bit);
        let high = unmask(bit);
        line.open(sources, high, now_us());
        true
    });
    if is_open == Some(true) {
        Ok(())
    } else {
        Err(LineTaken)
    }
}

/// Ends the events of pin `index`: edges from before stay for [`take`].
pub fn close(index: usize) {
    with_line(index, |line, n| {
        if line.is_on() {
            mask(1 << n);
            line.close();
        }
    });
}

/// `p` leaves its bank: call it before the pin's mode changes, so the stream gets no edge of another function.
pub fn leave(p: McuPin) {
    if p.port == GpioPort::B
        && let Some(index) = EXTI_LINES.iter().position(|n| *n == p.pin)
    {
        close(index);
    }
}

/// What the server does next for a pin.
pub enum Next {
    Send(Taken),
    /// Nothing waits.
    Idle,
    /// The pin gives no events any more and everything before is taken.
    Ended,
}

pub fn take(index: usize) -> Next {
    with_line(index, |line, n| {
        match line.take(now_us(), || unmask(1 << n)) {
            Some(taken) => Next::Send(taken),
            None if line.is_on() => Next::Idle,
            None => Next::Ended,
        }
    })
    .unwrap_or(Next::Ended)
}

/// The lines of one vector, each in a critical section of its own.
fn on_interrupt(vector: u32) {
    for index in 0..LINES {
        with_line(index, |line, n| {
            let bit = 1 << n;
            let (rise, fall) = pending();
            let (rise, fall) = (rise & bit & vector, fall & bit & vector);
            if rise | fall == 0 {
                return;
            }
            clear(rise, fall);
            let high = is_high(bit);
            let (again_rise, again_fall) = pending();
            let settled = ((again_rise | again_fall) & bit == 0).then_some(high);
            let found = Pending {
                rise: rise != 0,
                fall: fall != 0,
                settled,
            };
            // read last: no edge is later than its time
            if !line.interrupt(now_us(), found) {
                mask(bit);
                cnt!(pin_event_limited: u32);
            }
        });
    }
    crate::ww::OBSERVE.wake();
}

#[interrupt]
fn EXTI0_1() {
    on_interrupt(0x0003);
}

#[interrupt]
fn EXTI2_3() {
    on_interrupt(0x000c);
}

#[interrupt]
fn EXTI4_15() {
    on_interrupt(0xfff0);
}
