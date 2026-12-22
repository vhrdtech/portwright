//! VIO (FW-81): the supply of the plug SBU lines and the header's H1..H3, from the DAC (PA4) through an op-amp follower,
//! with the charge pump for its supply (PA6) and the discharge switch on the I/O expander. The order, the limits and the
//! supervision are `portwright_board::vio`, unit-tested on the host; this module drives the pins.
//!
//! No request waits: [`set`] starts a change and [`level`] answers `Busy` until VIO is there. [`vio_task`], every ADC
//! update and every step of the expander's task move it on ([`poll`]), and the SBU path behind it (`src/sbu_path.rs`).
//!
//! VIO is off, with `VIO_SP` low, before the first [`set`] or [`start`] (the setting `vio_at_boot`, FW-110), after a
//! fault, and from the first lines of the panic and HardFault handlers on ([`safe_state`]). In reset and in the ROM
//! both pins are analog and R905 / R901 hold them low; NRST resets the expander, which discharges VIO.
//!
//! A target that feeds VIO (through a pull-up on a line; VIO is on no connector) does not move it while it is on: the
//! follower sinks 20 mA. More than that raises VIO until the next ADC update switches it off. While it is off the
//! body diodes of Q902..Q904 block that way.

use core::cell::RefCell;

use cnt::cnt;
use defmt::{info, unwrap, warn};
use embassy_futures::select::select;
use embassy_stm32::Peri;
use embassy_stm32::gpio::OutputType;
use embassy_stm32::pac::{self, gpio::vals::Moder};
use embassy_stm32::peripherals::{DAC1, PA4};
use embassy_stm32::time::khz;
use embassy_stm32::timer::low_level::CountingMode;
use embassy_stm32::timer::simple_pwm::{PwmPin, SimplePwm};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Instant, Timer};
use portwright_api::Cause;
use portwright_board::vio::dac::Code;
use portwright_board::vio::sequence::{
    DEADLINE_MS, Drive, Fault, Inputs, Reading, Sequence, Status,
};
use wire_weaver::prelude::*;

use crate::expander::{self, ExpanderDown};
use crate::{adc, board, sbu_path};

/// How long [`start`] waits for the I/O expander: the end of the hub's reset pulse, 31 ms, and one retry after 100 ms
/// (`portwright_board::expander`).
const EXPANDER_WAIT_MS: u32 = 200;
const EXPANDER_POLL_MS: u32 = 5;

/// The charge pump's clock: io_protection s27 simulated 100 kHz to 1 MHz and names 500 kHz at 50 %.
const PUMP_KHZ: u32 = 500;

/// The longest [`settled`] waits, ms. The sequence is there or gives up before: it has a deadline for the discharge
/// and one for a reading.
const SETTLED_MS: u32 = 2 * DEADLINE_MS + 100;

const VIO_SP: usize = 4;
const CP_PWM: usize = 6;

struct Vio {
    sequence: Sequence,
    dac: Option<Code>,
    sampled: bool,
    /// Driven through the registers so that [`safe_state`] can too.
    _sp: Peri<'static, PA4>,
}

static VIO: Mutex<CriticalSectionRawMutex, RefCell<Option<Vio>>> = Mutex::new(RefCell::new(None));

/// [`set`] was called, or the SBU path waits for something.
static WAKE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Takes the pins, holds `VIO_SP` low and starts the pump, which runs from here on (notes_b153b.md N15).
pub fn init(r: board::VioResources) {
    // no reset, and only bits of channel 1 below: channel 2 is the threshold of the over-current cut (FW-76)
    critical_section::with(embassy_stm32::rcc::enable_with_cs::<DAC1>);
    dac_off();
    let mut pump = SimplePwm::new(
        r.pump_tim,
        Some(PwmPin::new(r.pump, OutputType::PushPull)),
        None,
        None,
        None,
        khz(PUMP_KHZ),
        CountingMode::EdgeAlignedUp,
    );
    {
        let mut ch1 = pump.ch1();
        ch1.set_duty_cycle_percent(50);
        ch1.enable();
    }
    // never dropped, which would stop it
    core::mem::forget(pump);
    let vio = Vio {
        sequence: Sequence::new(now_ms()),
        dac: None,
        sampled: false,
        _sp: r.sp,
    };
    VIO.lock(|v| v.replace(Some(vio)));
}

fn now_ms() -> u32 {
    Instant::now().as_millis() as u32 // wraps, as `Inputs::now_ms` allows
}

/// The DAC off and `VIO_SP` low: with the DAC on, even code 0 leaves up to 0.2 V (DS13560 table 66).
fn dac_off() {
    critical_section::with(|_| {
        // low once the DAC lets go of the pin
        pac::GPIOA.bsrr().write(|w| w.set_br(VIO_SP, true));
        pac::GPIOA
            .moder()
            .modify(|w| w.set_moder(VIO_SP, Moder::Output));
        pac::DAC1.cr().modify(|w| w.set_en(0, false));
    });
}

/// The DAC on `VIO_SP`, buffered: MODE 000, its reset value, so ES0548 2.7.1 (MODE programmed before the first data
/// write) does not apply.
fn dac_on(code: Code) {
    pac::DAC1.dhr12r(0).write(|w| w.set_dhr(code.bits()));
    critical_section::with(|_| {
        pac::GPIOA
            .moder()
            .modify(|w| w.set_moder(VIO_SP, Moder::Analog));
        pac::DAC1.cr().modify(|w| w.set_en(0, true));
    });
}

/// VIO off from the panic and HardFault handlers: the DAC off, `VIO_SP` and `CP_PWM` low. Only register writes, which do
/// nothing before the clocks of the DAC and the port are on.
pub fn safe_state() {
    dac_off();
    pac::GPIOA.bsrr().write(|w| w.set_br(CP_PWM, true));
    pac::GPIOA
        .moder()
        .modify(|w| w.set_moder(CP_PWM, Moder::Output));
}

impl Vio {
    /// The DAC goes down before the discharge goes on: `Drive::dac` first.
    fn apply(&mut self, drive: Drive) {
        if drive.dac != self.dac {
            self.dac = drive.dac;
            match drive.dac {
                Some(code) => dac_on(code),
                None => dac_off(),
            }
        }
        expander::set_vio_discharge(drive.discharge);
        if drive.sample != self.sampled {
            self.sampled = drive.sample;
            adc::sample_vio(drive.sample);
            if !drive.sample {
                expander::sense_sbu(false);
            }
        }
    }
}

/// Runs the sequence, after `change`, and reports what became of VIO. Returns when to call [`poll`] again.
fn run(change: impl FnOnce(&mut Sequence, u32)) -> Option<u32> {
    let (before, after, again_ms) = VIO.lock(|v| {
        let mut v = v.borrow_mut();
        // init() runs before the tasks that call in here are spawned
        let v = unwrap!(v.as_mut());
        let now_ms = now_ms();
        let before = v.sequence.status();
        change(&mut v.sequence, now_ms);
        let drive = v.sequence.step(Inputs {
            now_ms,
            discharge: expander::vio_discharge(),
            reading: adc::latest().and_then(|r| {
                Some(Reading {
                    vio_mv: r.vio_mv?,
                    vdda_mv: r.vdda_mv,
                    t_ms: r.t_ms,
                })
            }),
        });
        v.apply(drive);
        (before, v.sequence.status(), drive.again_ms)
    });
    if after != before {
        report(after);
    }
    again_ms
}

fn report(status: Status) {
    match status {
        Status::Changing => return,
        Status::Failed(fault) => {
            cnt!(vio_faults: u32, warn);
            warn!("VIO off: {}", fault);
        }
        Status::Off | Status::On(_) => info!("VIO: {}", status),
    }
    crate::ww::OBSERVE.mark_changed_vio_level();
    crate::ww::OBSERVE.mark_changed_sbu_level();
}

/// Moves VIO and the SBU path on, and switches them off when they may not stay on. Returns when to call it again.
pub fn poll() -> Option<u32> {
    let vio = run(|_, _| ());
    let path = sbu_path::poll();
    match (vio, path) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

/// [`vio_task`] calls [`poll`] at once.
pub fn wake() {
    WAKE.signal(());
}

/// Starts to bring VIO to `level_mv`, or switches it off (`None`). Refused while the expander, which has the discharge
/// switch, does not answer.
pub fn set(level_mv: Option<u16>) -> Result<(), ExpanderDown> {
    if level_mv.is_some() {
        expander::check_up()?;
    }
    run(|sequence, now_ms| sequence.set(level_mv, now_ms));
    // the lines let go of a level that is about to change
    sbu_path::poll();
    wake();
    Ok(())
}

/// Starts to bring VIO to the level of the setting `vio_at_boot`, once the I/O expander answered. Without an answer VIO
/// stays off, and [`level`] says so.
pub async fn start(level_mv: u16) {
    for _ in 0..EXPANDER_WAIT_MS / EXPANDER_POLL_MS {
        if expander::vio_discharge().is_some() {
            break;
        }
        Timer::after_millis(EXPANDER_POLL_MS.into()).await;
    }
    let expander_lost = expander::after_forced_reset();
    run(|sequence, now_ms| sequence.start(level_mv, expander_lost, now_ms));
    wake();
}

fn status() -> Status {
    VIO.lock(|v| {
        v.borrow()
            .as_ref()
            .map_or(Status::Off, |v| v.sequence.status())
    })
}

/// The level VIO is at in mV, 0 while it is off; `Busy` while it changes, and after a fault its error until the next
/// [`set`].
pub fn level() -> Result<u16, CommonError<'static, Cause>> {
    match status() {
        Status::Off => Ok(0),
        Status::On(mv) => Ok(mv),
        Status::Changing => Err(CommonError::Busy),
        Status::Failed(Fault::Expander) => Err(CommonError::Refused {
            reason: Detail::Typed(Cause::ExpanderBus),
        }),
        Status::Failed(_) => Err(no_power()),
    }
}

/// [`level`] once VIO does not change any more: at its level, off, or given up.
pub async fn settled() -> Result<u16, CommonError<'static, Cause>> {
    for _ in 0..SETTLED_MS {
        match level() {
            Err(CommonError::Busy) => Timer::after_millis(1).await,
            done => return done,
        }
    }
    Err(CommonError::Busy)
}

/// The level the lines on VIO have, mV: 0 unless VIO is on and settled.
pub fn line_mv() -> u16 {
    level().unwrap_or(0)
}

/// Refuses while VIO is not on and settled.
pub fn check_on() -> Result<(), CommonError<'static, Cause>> {
    match line_mv() {
        0 => Err(no_power()),
        _ => Ok(()),
    }
}

fn no_power() -> CommonError<'static, Cause> {
    CommonError::NoPower {
        rail: Detail::Typed(Cause::Vio),
    }
}

/// Keeps the deadlines of VIO and the SBU path, also when the ADC and the expander's task are silent.
#[embassy_executor::task]
pub async fn vio_task() {
    loop {
        match poll() {
            Some(ms) => {
                select(Timer::after_millis(ms.into()), WAKE.wait()).await;
            }
            None => WAKE.wait().await,
        }
    }
}
