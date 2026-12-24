//! The SBU path (FW-97): what connects the plug's SBU lines to the MCU or the hub. The order it is switched in is
//! `portwright_board::sbu::path`, unit-tested on the host; this module drives the pins and the I/O expander's outputs.
//!
//! A function claims the SBU pins first (`src/pins.rs`), then asks for a [`Route`] ([`set_route`]) and waits until it
//! is there ([`ready`]). [`release`] gives both back. No request waits for the expander: [`poll`] moves the path on,
//! from VIO's task, every ADC update and every step of the expander's task.
//!
//! Who drives what:
//! - This module owns the direction pins, `MCU_PU_EN` and the mode of a pin behind a translator while its line
//!   transmits. A function gives the level or the peripheral with its [`Source`].
//! - The function sets the pins of the open-drain side, and the pins behind the translators while they receive. It
//!   never makes one of the latter an output: the translator drives it.
//!
//! In reset and in the ROM the pins are analog and 10K hold both direction pins high, so nothing is driven. A watchdog
//! reset is one of them: it pulls NRST low, which resets the expander too. The panic and HardFault handlers go back
//! there first ([`safe_state`]).

use core::cell::RefCell;
use core::marker::PhantomData;
use core::ops::RangeInclusive;

use cnt::cnt;
use embassy_stm32::pac::gpio::{Gpio, vals};
use embassy_stm32::pac::{GPIOA, GPIOB};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Instant, Timer};
use portwright_api::{Cause, McuPin, SwdPort};
use portwright_board::i2c::Bus;
use portwright_board::pins::{Denied, Holder, PinWrite};
use portwright_board::sbu;
use portwright_board::sbu::path::{DEADLINE_MS, Direction, Drive, Inputs, Lines, Path, Status};
use portwright_board::sbu::turn;
use wire_weaver::prelude::*;

pub use portwright_board::sbu::path::Route;

use crate::expander::ExpanderDown;
use crate::{board, expander, i2c, pins, plug_gpio, sbu_uart, swd, vio, ww};

/// MCU_PU_EN, PB12: driven high the MCU-side pull-ups are on, high-Z they are off.
const MCU_PU_EN: usize = 12;
/// HCLK cycles between a translator's change of direction and the MCU driving its side ([`turn::TURN_ROUND_NS`]).
const TURN_ROUND_CYCLES: u32 = (crate::HCLK_HZ / 1_000_000 * turn::TURN_ROUND_NS).div_ceil(1_000);
/// OSPEEDR of a transmitting pin: 15 MHz (DS13560), for up to 8 Mbaud and SWCLK.
const TRANSMIT_SPEED: vals::Ospeedr = vals::Ospeedr::from_bits(1);

/// What a transmitting line sends.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// The pin's output register.
    Output,
    /// A peripheral that idles high, by its alternate function.
    Alternate(u8),
}

struct State {
    path: Path,
    source: Source,
    /// A break: the lines on [`Source::Alternate`] are low.
    held_low: bool,
    /// What the direction pins do now.
    lines: Lines,
    /// The path waits for something, [`poll`] is due.
    waiting: bool,
    /// An SWD session runs on the header, whose lines share the pull-ups on the MCU's side.
    header_swd: bool,
}

static STATE: Mutex<CriticalSectionRawMutex, RefCell<State>> = Mutex::new(RefCell::new(State {
    path: Path::new(),
    source: Source::Output,
    held_low: false,
    lines: Lines::RECEIVE,
    waiting: false,
    header_swd: false,
}));

/// One line's translator.
#[derive(Clone, Copy)]
struct Translator {
    /// The MCU's side.
    pin: McuPin,
    dir: McuPin,
}

const SBU1: Translator = Translator {
    pin: sbu::SBU1_PP,
    dir: sbu::SBU1_DIR,
};
const SBU2: Translator = Translator {
    pin: sbu::SBU2_PP,
    dir: sbu::SBU2_DIR,
};

/// The two ports of the path's pins.
const fn port(p: McuPin) -> Gpio {
    match p.port {
        portwright_api::GpioPort::A => GPIOA,
        _ => GPIOB,
    }
}

pub fn write_level(p: McuPin, high: bool) {
    let n = p.pin as usize;
    port(p).bsrr().write(|w| {
        if high {
            w.set_bs(n, true);
        } else {
            w.set_br(n, true);
        }
    });
}

/// Inside a critical section, as every change of a mode register here.
fn set_mode(p: McuPin, mode: vals::Moder) {
    port(p)
        .moder()
        .modify(|w| w.set_moder(p.pin as usize, mode));
}

fn set_pull(p: McuPin, pull: vals::Pupdr) {
    port(p)
        .pupdr()
        .modify(|w| w.set_pupdr(p.pin as usize, pull));
}

impl Translator {
    /// The line receives: [`turn::receive`], the pull off.
    fn receive(self) {
        turn::receive(&mut Turn {
            line: self,
            source: Source::Output,
            held_low: false,
        });
    }

    /// The line transmits from `source`: [`turn::transmit`], a pull keeping the MCU's side at its level meanwhile.
    fn transmit(self, source: Source, held_low: bool) {
        let n = self.pin.pin as usize;
        let high = match source {
            Source::Output => port(self.pin).odr().read().odr(n) == vals::Odr::High,
            Source::Alternate(_) => !held_low,
        };
        let pull = if high {
            vals::Pupdr::PullUp
        } else {
            vals::Pupdr::PullDown
        };
        set_pull(self.pin, pull);
        port(self.pin)
            .otyper()
            .modify(|w| w.set_ot(n, vals::Ot::PushPull));
        turn::transmit(&mut Turn {
            line: self,
            source,
            held_low,
        });
    }

    /// The MCU's side of a transmitting line on its source.
    fn drive(self, source: Source, held_low: bool) {
        let n = self.pin.pin as usize;
        port(self.pin)
            .ospeedr()
            .modify(|w| w.set_ospeedr(n, TRANSMIT_SPEED));
        match source {
            Source::Output => set_mode(self.pin, vals::Moder::Output),
            Source::Alternate(_) if held_low => {
                write_level(self.pin, false);
                set_mode(self.pin, vals::Moder::Output);
            }
            Source::Alternate(af) => {
                port(self.pin).afr(n / 8).modify(|w| w.set_afr(n % 8, af));
                set_mode(self.pin, vals::Moder::Alternate);
            }
        }
    }
}

/// A line that turns round for the path's step.
struct Turn {
    line: Translator,
    source: Source,
    held_low: bool,
}

impl turn::Translator for Turn {
    fn mcu_lets_go(&mut self) {
        set_mode(self.line.pin, vals::Moder::Input);
        set_pull(self.line.pin, vals::Pupdr::Floating);
    }

    fn mcu_drives(&mut self) {
        self.line.drive(self.source, self.held_low);
    }

    fn set_direction(&mut self, to: Direction) {
        write_level(self.line.dir, to == Direction::Receive);
    }

    fn wait_disabled(&mut self) {
        cortex_m::asm::delay(TURN_ROUND_CYCLES);
    }
}

/// SWDIO of a running SWD session, which turns round inside a transfer and transmits again, low, when it is dropped.
/// On the plug it exists only while the path allows that ([`Path::swd_may_turn`]). Everything that moves the path runs
/// in thread mode, as its owner does, so nothing changes the path while it lives: never hold it across an await.
pub struct Swdio {
    pin: McuPin,
    /// The translator's direction pin. The header has no translator.
    dir: Option<McuPin>,
    receives: bool,
    /// Not `Send`: it stays on the thread that asked.
    _thread: PhantomData<*const ()>,
}

/// SWDIO on SBU1 (`on_sbu1`, a swapped cable) or SBU2, `None` while the path is not a ready SWD session's.
pub fn swdio(on_sbu1: bool) -> Option<Swdio> {
    let line = if on_sbu1 { SBU1 } else { SBU2 };
    // built only then: a drop drives the pin
    with(|s| s.path.swd_may_turn()).then(|| Swdio::new(line.pin, Some(line.dir)))
}

impl Swdio {
    /// An output so far. A drop drives `pin`: only for a session that has it.
    pub fn new(pin: McuPin, dir: Option<McuPin>) -> Self {
        Self {
            pin,
            dir,
            receives: false,
            _thread: PhantomData,
        }
    }

    /// The target may drive SWDIO.
    #[inline]
    pub fn receive(&mut self) {
        if !self.receives {
            turn::receive(self);
            self.receives = true;
        }
    }

    /// The host drives SWDIO, starting at `high`.
    #[inline]
    pub fn transmit(&mut self, high: bool) {
        write_level(self.pin, high);
        if self.receives {
            turn::transmit(self);
            self.receives = false;
        }
    }
}

impl Drop for Swdio {
    fn drop(&mut self) {
        self.transmit(false);
    }
}

impl turn::Translator for Swdio {
    fn mcu_lets_go(&mut self) {
        critical_section::with(|_| set_mode(self.pin, vals::Moder::Input));
    }

    fn mcu_drives(&mut self) {
        critical_section::with(|_| set_mode(self.pin, vals::Moder::Output));
    }

    #[inline(always)]
    fn set_direction(&mut self, to: Direction) {
        if let Some(dir) = self.dir {
            write_level(dir, to == Direction::Receive);
        }
    }

    fn wait_disabled(&mut self) {
        if self.dir.is_some() {
            cortex_m::asm::delay(TURN_ROUND_CYCLES);
        }
    }
}

impl State {
    /// Moves the path on and drives the board: lines receive, then the expander, then lines transmit. When to do it
    /// again.
    fn step(&mut self) -> Option<u32> {
        let drive = self.path.step(Inputs {
            now_ms: now_ms(),
            vio_mv: vio::line_mv(),
            holder: pins::sbu_holder(),
            expander: expander::sbu_outputs(),
        });
        self.apply(&drive);
        // its task sleeps while nothing is awaited
        if drive.again_ms.is_some() && !self.waiting {
            vio::wake();
        }
        self.waiting = drive.again_ms.is_some();
        drive.again_ms
    }

    fn apply(&mut self, drive: &Drive) {
        let was = self.lines;
        let lines = [
            (SBU1, was.sbu1, drive.lines.sbu1),
            (SBU2, was.sbu2, drive.lines.sbu2),
        ];
        for (translator, was, to) in &lines {
            if *was == Direction::Transmit && *to == Direction::Receive {
                translator.receive();
            }
        }
        expander::set_sbu(drive.expander, drive.adc_may_open);
        let header = self.header_swd && turn::header_pull_ups(vio::line_mv());
        mcu_pull_ups(drive.mcu_pull_ups || header);
        for (translator, was, to) in &lines {
            if *was == Direction::Receive && *to == Direction::Transmit {
                translator.transmit(self.source, self.held_low);
            }
        }
        self.lines = drive.lines;
    }

    /// The translators of the lines that transmit.
    fn transmitting(&self) -> impl Iterator<Item = Translator> {
        [(SBU1, self.lines.sbu1), (SBU2, self.lines.sbu2)]
            .into_iter()
            .filter(|(_, d)| *d == Direction::Transmit)
            .map(|(t, _)| t)
    }

    fn receive_all(&mut self) {
        for t in self.transmitting() {
            t.receive();
        }
        self.lines = Lines::RECEIVE;
    }

    fn transmits(&self, p: McuPin) -> bool {
        self.transmitting().any(|t| t.pin == p)
    }
}

fn mcu_pull_ups(on: bool) {
    if on {
        GPIOB.bsrr().write(|w| w.set_bs(MCU_PU_EN, true));
    }
    let mode = if on {
        vals::Moder::Output
    } else {
        vals::Moder::Analog
    };
    GPIOB.moder().modify(|w| w.set_moder(MCU_PU_EN, mode));
}

fn now_ms() -> u32 {
    Instant::now().as_millis() as u32 // wraps, as `Inputs::now_ms` allows
}

fn with<R>(f: impl FnOnce(&mut State) -> R) -> R {
    STATE.lock(|s| f(&mut s.borrow_mut()))
}

/// Takes the pins and drives both direction pins to receive, as their pull-ups do at a reset.
pub fn init(_pins: board::SbuResources) {
    critical_section::with(|_| directions_receive());
}

fn directions_receive() {
    for p in [sbu::SBU1_DIR, sbu::SBU2_DIR] {
        write_level(p, true);
        set_mode(p, vals::Moder::Output);
    }
}

/// Switches the pull-ups on the MCU's side for an SWD session on the header, as far as VIO needs them. The plug's SBU
/// path keeps them when it needs them itself.
pub fn header_swd(on: bool) {
    with(|s| {
        s.header_swd = on;
        s.step();
    });
}

/// Nothing on the SBU lines and on H1 to H3, from the panic and HardFault handlers: every pin of the path and of the
/// header at VIO analog, then both translators receive. The expander keeps its outputs until the reset that follows.
/// Only register writes, which do nothing before the clocks of the ports are on.
pub fn safe_state() {
    critical_section::with(|_| {
        pins_analog(6..=11);
        pins_analog(3..=5);
        GPIOB
            .moder()
            .modify(|w| w.set_moder(MCU_PU_EN, vals::Moder::Analog));
        directions_receive();
    });
}

/// Pins of port B analog without a pull: PB6 to PB11 are the MCU's on both sides of the path. Inside a critical section.
pub fn pins_analog(pins: RangeInclusive<usize>) {
    GPIOB.moder().modify(|w| {
        for n in pins.clone() {
            w.set_moder(n, vals::Moder::Analog);
        }
    });
    GPIOB.pupdr().modify(|w| {
        for n in pins {
            w.set_pupdr(n, vals::Pupdr::Floating);
        }
    });
}

/// Moves the path on: when VIO, the claim table or the expander changed, or after the time it returns, in ms.
pub fn poll() -> Option<u32> {
    with(State::step)
}

/// Asks for `route` for `holder`, which has the SBU pins; a transmitting line sends `source`. A line that no longer
/// transmits receives on return.
pub fn set_route(holder: Holder, route: Route, source: Source) {
    with(|s| {
        s.held_low = false;
        if s.source != source {
            s.source = source;
            // turned round again below, onto the new source
            s.receive_all();
        }
        s.path.set_route(holder, route);
        s.step();
    });
}

/// `holder` is done with the lines: nothing drives them, the pins are analog and the claim ends. Does nothing when
/// another function has them.
pub fn release(holder: Holder) {
    if pins::sbu_holder() != Some(holder) {
        return;
    }
    with(|s| {
        s.held_low = false;
        s.path.release();
        // before the translators turn: an edge of that is not the target's
        crate::pin_events::leave(sbu::SBU1_PP);
        crate::pin_events::leave(sbu::SBU2_PP);
        s.step();
        pins_analog(6..=11);
    });
    pins::release(holder);
}

/// Ends a break ([`Source::Alternate`]) or starts one: a transmitting line is low meanwhile.
pub fn hold_low(on: bool) {
    with(|s| {
        s.held_low = on;
        for t in s.transmitting() {
            t.drive(s.source, on);
        }
    });
}

/// Writes `p`, one of the pins behind the translators or on the open-drain side. A line that transmits takes the
/// output level only: its mode is the path's.
pub fn write_pin(p: McuPin, write: PinWrite) {
    with(|s| {
        if !s.transmits(p) {
            pins::write(p, write);
        } else if let Some(high) = write.output {
            write_level(p, high);
        }
    });
}

/// Both pins behind the translators to inputs, for [`levels`], unless their line transmits.
pub fn listen() {
    let input = PinWrite {
        output: None,
        open_drain: false,
        pull: 0,
        af: None,
        mode: portwright_board::pins::MODE_INPUT,
    };
    write_pin(sbu::SBU1_PP, input);
    write_pin(sbu::SBU2_PP, input);
}

/// The levels of SBU1 and SBU2 behind the translators: they mean something while the path is [`Status::Ready`].
pub fn levels() -> (bool, bool) {
    (is_high(sbu::SBU1_PP), is_high(sbu::SBU2_PP))
}

/// The level of a pin of port B, where the lines at VIO are.
pub fn is_high(p: McuPin) -> bool {
    GPIOB.idr().read().idr(p.pin as usize) == vals::Idr::High
}

pub fn status() -> Status {
    with(|s| s.path.status())
}

/// Why the path is not there now.
pub fn check() -> Result<(), CommonError<'static, Cause>> {
    match status() {
        Status::Idle | Status::Ready => Ok(()),
        Status::Changing => Err(CommonError::Busy),
        Status::NoVio => vio::check_on(),
        Status::NoExpander | Status::Failed => {
            cnt!(sbu_path_no_expander: u32);
            Err(ww::expander_down(ExpanderDown))
        }
    }
}

/// Waits until the path is as asked, or says why it is not: [`DEADLINE_MS`] for each half of a change at most.
pub async fn ready() -> Result<(), CommonError<'static, Cause>> {
    for _ in 0..2 * DEADLINE_MS {
        if status() != Status::Changing {
            break;
        }
        Timer::after_millis(1).await;
    }
    check()
}

fn check_expander() -> Result<(), CommonError<'static, Cause>> {
    expander::check_up().map_err(ww::expander_down)
}

/// Refuses while the path cannot come up: without VIO or the expander.
pub fn check_supplies() -> Result<(), CommonError<'static, Cause>> {
    vio::check_on()?;
    check_expander()
}

/// Switches the pull-ups to VIO (`sbu.pullups`), or says which function does not take them.
pub fn set_pull_ups(on: bool) -> Result<(), CommonError<'static, Cause>> {
    if on {
        check_supplies()?;
    }
    with(|s| {
        s.path.set_pull_ups(on, pins::sbu_holder())?;
        s.step();
        Ok(())
    })
    .map_err(|by| ww::common_error(Denied::InUse(by)))
}

/// The pull-ups as asked for.
pub fn pull_ups() -> bool {
    with(|s| s.path.pull_ups())
}

/// Puts the lines on the hub's port 4, U906, or takes them off it.
pub fn route_usb(on: bool) -> Result<(), CommonError<'static, Cause>> {
    if !on {
        release(Holder::SbuUsb);
        return Ok(());
    }
    check_expander()?;
    pins::claim(Holder::SbuUsb).map_err(ww::common_error)?;
    set_route(Holder::SbuUsb, Route::Usb, Source::Output);
    Ok(())
}

/// Stops every function on the SBU lines and switches the pull-ups off. Returns once nothing is connected to them, so
/// nothing there feeds a DUT that loses its power next.
pub async fn release_all() {
    sbu_uart::stop().await;
    i2c::release(Bus::Plug).await;
    // one on the header goes on: it has nothing on these lines
    swd::release(SwdPort::Plug).await;
    plug_gpio::release();
    #[cfg(feature = "can")]
    crate::can::port::stop(portwright_board::can::Port::Plug).await;
    release(Holder::SbuUsb);
    pins::release_sbu();
    with(|s| {
        // refused only for switching on
        if s.path.set_pull_ups(false, None).is_err() {
            cnt!(sbu_pull_ups_kept: u32, warn);
        }
        s.step();
    });
    if ready().await.is_err() {
        // an expander that does not answer has its outputs off, or resets the MCU
        cnt!(sbu_release_errors: u32, warn);
    }
}
