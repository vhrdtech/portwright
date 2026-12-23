//! Keeps HSI16 near the USB host's clock (FW-36): TIM14 measures it against HSI48, CRS says how far HSI48 is from the
//! start-of-frame, and `portwright_board::can::trim` decides on a step of `HSITRIM`.
//!
//! A step is 0.4 % at most, in steps apart from each other, and SYSCLK only comes nearer to 64 MHz. What runs from it:
//! - USARTs: 0.04 bit over a character of 10.
//! - UCPD: a step waits until neither PHY transmits, so no packet changes its bit rate. A receiver follows the edges.
//! - SWD, the expander's bus, the ADC (32 of 35 MHz) and TIM1, TIM2, TIM3, TIM4, TIM16, TIM17: a time off by 0.4 % less.
//!
//! USB runs from HSI48, which this does not touch.

use cnt::cnt;
use embassy_stm32::pac::rcc::vals::{Mcopre, Mcosel};
use embassy_stm32::pac::timer::vals::{CcmrInputCcs, FilterValue};
use embassy_stm32::pac::{CRS, RCC, TIM14};
use embassy_stm32::peripherals;
use embassy_stm32::{Peri, rcc};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Instant, Timer};
use portwright_board::can::trim::{Clock, Reading, Trim, hsi48_ppm, periods, relative_ppm};

use core::cell::Cell;

/// Between the two captures of a reading: 8 periods, and more than one start-of-frame.
const MEASURE_US: u64 = 1_365;
/// TI1SEL of `TIM14_TISEL`: MCO (RM0444 rev 6, 24.4.12).
const TI1_MCO: u8 = 3;

static CLOCK: Mutex<CriticalSectionRawMutex, Cell<Clock>> = Mutex::new(Cell::new(Clock::Lost));

/// What the CAN clock is good for now.
pub fn clock() -> Clock {
    CLOCK.lock(Cell::get)
}

#[embassy_executor::task]
pub async fn trim_task(tim14: Peri<'static, peripherals::TIM14>) {
    let _owned = tim14;
    capture_hsi48();
    let mut trim = Trim::new();
    let mut tried: Option<u8> = None;
    loop {
        Timer::after_millis(u64::from(trim.interval_ms())).await;
        // a step that waited for a PD packet goes first: the average behind it is still true
        if let Some(value) = tried.take()
            && !apply(value)
        {
            tried = Some(value);
            continue;
        }
        let error_ppm = measure().await;
        let icscr = RCC.icscr().read();
        let before = trim.clock();
        let step = trim.read(&Reading {
            now_ms: Instant::now().as_millis() as u32,
            error_ppm,
            die_cdeg: crate::adc::latest().map(|r| r.temp_cdeg),
            calibration: icscr.hsical(),
            trim: icscr.hsitrim(),
        });
        let now = trim.clock();
        if now != before {
            defmt::info!("CAN clock: {}, HSITRIM {}", now, icscr.hsitrim());
            if now == Clock::Lost {
                cnt!(can_clock_lost: u32);
            }
            CLOCK.lock(|c| c.set(now));
        }
        tried = step.filter(|value| !apply(*value));
    }
}

/// HSI48 / 1024 on MCO, which no pin shows, to TIM14's channel 1: every 8th edge captures the counter.
fn capture_hsi48() {
    RCC.cfgr().modify(|w| {
        w.set_mco1pre(Mcopre::Div1024);
        w.set_mco1sel(Mcosel::Hsi48);
    });
    rcc::enable_and_reset::<peripherals::TIM14>();
    TIM14.tisel().write(|w| w.set_tisel(0, TI1_MCO));
    TIM14.arr().write(|w| w.set_arr(u16::MAX));
    TIM14.ccmr_input(0).write(|w| {
        w.set_ccs(0, CcmrInputCcs::Ti4);
        w.set_icf(0, FilterValue::NoFilter);
        w.set_icpsc(0, 3);
    });
    TIM14.ccer().write(|w| w.set_cce(0, true));
    TIM14.cr1().write(|w| w.set_cen(true));
}

/// Error of HSI16 against the start-of-frame, `None` without one.
async fn measure() -> Option<i32> {
    // only a start-of-frame from here on counts
    CRS.icr().write(|w| {
        w.set_syncokc(true);
        w.set_syncwarnc(true);
        w.set_errc(true);
        w.set_esyncc(true);
    });
    let (first, at) = capture();
    Timer::after_micros(MEASURE_US).await;
    let (second, until) = capture();
    let sync = CRS.isr().read();
    if !(sync.syncokf() || sync.syncwarnf()) {
        return None;
    }
    let elapsed_us = until.duration_since(at).as_micros() as u32;
    let relative = relative_ppm(first, second, periods(elapsed_us));
    if relative.is_none() {
        // a task held this one up for more than a few periods: another reading follows
        cnt!(can_clock_late_readings: u32);
        return None;
    }
    Some(relative? + hsi48_ppm(sync.fecap(), sync.fedir()))
}

/// The last capture and the time.
fn capture() -> (u16, Instant) {
    critical_section::with(|_| (TIM14.ccr(0).read().ccr(), Instant::now()))
}

/// Writes `HSITRIM`, unless a PD packet is on its way out: `false`, for another try.
fn apply(value: u8) -> bool {
    critical_section::with(|_| {
        if crate::pd::phy::transmits() {
            return false;
        }
        RCC.icscr().modify(|w| w.set_hsitrim(value));
        cnt!(can_clock_steps: u32);
        true
    })
}
