//! HSI16 against HSI48, as raw counts (for FW-36). HSI48 / 1024 goes to MCO, which no pin has, and from there to
//! TIM17's input (TISEL 3: `TIM_TIM17_TI1_MCO` in ST's driver). TIM17 counts the 64 MHz made from HSI16 and captures
//! every eighth edge, so 8 * 1024 periods of HSI48 are 32768 / 3 counts when both are exact.
//!
//! With SOF the CRS keeps HSI48 on the host's clock, and the error is HSI16's. Without SOF it is the difference of two
//! free oscillators: the flag in the record says which.

use core::cell::Cell;
use core::sync::atomic::{AtomicU8, Ordering};

use defmt::info;
use embassy_stm32::pac::timer::vals::{CcmrInputCcs, FilterValue};
use embassy_stm32::pac::{CRS, RCC, TIM17};
use embassy_stm32::peripherals;
use embassy_stm32::rcc;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Instant, TICK_HZ, Timer};

use crate::adc;
use crate::hub::SMBUS_BLOCK_MAX;

/// Counts of TIM17 in one tick of the time driver: both come from the PLL, so they never drift apart.
const COUNTS_PER_TICK: u64 = crate::HCLK_HZ as u64 / TICK_HZ;
/// Three capture periods in counts of an exact clock.
const COUNTS_PER_3_PERIODS: u64 = 32768;
/// The first gate: short enough that an error of 2 % does not miscount its periods.
const COARSE_MS: u64 = 4;
const GATE_MS: u64 = 1000;
/// Trim steps either way of the reset value: 0.2 to 0.4 % each (DS13560 rev 6, table 44).
const TRIM_SPAN: u8 = 2;

const LAYOUT: u8 = 1;
const FLAG_SOF: u8 = 1;
const FLAG_SYNC_WARN: u8 = 2;
const FLAG_SYNC_ERROR: u8 = 4;

type Record = [u8; SMBUS_BLOCK_MAX];
type Shared<T> = Mutex<CriticalSectionRawMutex, Cell<T>>;

static LAST: Shared<Record> = Mutex::new(Cell::new([0; SMBUS_BLOCK_MAX]));
static LAST_WITHOUT_SOF: Shared<Record> = Mutex::new(Cell::new([0; SMBUS_BLOCK_MAX]));

const NO_TRIM: u8 = u8::MAX;
/// HSITRIM as the reset left it, once the task runs.
static RESET_TRIM: AtomicU8 = AtomicU8::new(NO_TRIM);
/// Written between two gates.
static WANTED_TRIM: AtomicU8 = AtomicU8::new(NO_TRIM);

/// The last measurement, all zero before the first. Little endian:
///
/// | Bytes | What |
/// |---|---|
/// | 0 | layout, 1 |
/// | 1 | flags since the record before: 1 SOF seen, 2 sync warning, 4 sync error or missed |
/// | 2..4 | number of the record |
/// | 4..8 | counts of 64 MHz in the gate |
/// | 8..12 | capture periods in the gate, 8192 of HSI48 each |
/// | 12..16 | error of HSI16 in 0.01 ppm, signed |
/// | 16, 17 | HSICAL, HSITRIM |
/// | 18..20 | HSI48CAL |
/// | 20, 21 | CRS TRIM, FEDIR |
/// | 22..24 | CRS FECAP |
/// | 24..26 | die temperature in 0.01 °C, signed |
/// | 26..28 | 0 |
/// | 28..32 | uptime in ms |
pub fn record() -> Record {
    LAST.lock(Cell::get)
}

pub fn record_without_sof() -> Record {
    LAST_WITHOUT_SOF.lock(Cell::get)
}

/// Asks for a trim, `false` when it is more than [`TRIM_SPAN`] steps away or the task does not run yet.
pub fn set_trim(trim: u8) -> bool {
    let reset = RESET_TRIM.load(Ordering::Relaxed);
    let is_near = reset != NO_TRIM && trim.abs_diff(reset) <= TRIM_SPAN;
    if is_near {
        WANTED_TRIM.store(trim, Ordering::Relaxed);
    }
    is_near
}

fn start_counter() {
    use embassy_stm32::pac::rcc::vals::{Mcopre, Mcosel};
    RCC.cfgr().modify(|w| {
        w.set_mco1pre(Mcopre::Div1024);
        w.set_mco1sel(Mcosel::Hsi48);
    });
    rcc::enable_and_reset::<peripherals::TIM17>();
    TIM17.tisel().write(|w| w.set_tisel(0, 3));
    TIM17.arr().write(|w| w.set_arr(u16::MAX));
    TIM17.ccmr_input(0).write(|w| {
        w.set_ccs(0, CcmrInputCcs::Ti4);
        w.set_icf(0, FilterValue::NoFilter);
        w.set_icpsc(0, 3);
    });
    TIM17.ccer().write(|w| w.set_cce(0, true));
    TIM17.cr1().write(|w| w.set_cen(true));
}

/// Extends TIM17's 16 bits with the time driver's.
struct Extended {
    /// TIM17's count less the time driver's, modulo 2^16.
    offset: u16,
}

impl Extended {
    fn new() -> Self {
        let (ticks, count, _) = read();
        Self {
            offset: count.wrapping_sub((ticks * COUNTS_PER_TICK) as u16),
        }
    }

    /// The time of the last capture in counts.
    fn last_capture(&self) -> u64 {
        let (ticks, count, capture) = read();
        let coarse = ticks * COUNTS_PER_TICK;
        // off by a tick and the time between the reads at most
        let fine = count.wrapping_sub(self.offset).wrapping_sub(coarse as u16) as i16;
        let now = coarse.wrapping_add_signed(i64::from(fine));
        now - u64::from(count.wrapping_sub(capture))
    }
}

/// The time driver's ticks, TIM17's count and its last capture, read together.
fn read() -> (u64, u16, u16) {
    critical_section::with(|_| {
        let ticks = Instant::now().as_ticks();
        // the capture first: one between the two reads would be later than the count
        let capture = TIM17.ccr(0).read().ccr();
        (ticks, TIM17.cnt().read().cnt(), capture)
    })
}

/// How many periods `counts` are, for a clock with about the error of `known` (counts, periods).
fn periods(counts: u64, known: (u64, u64)) -> u64 {
    (counts * known.1 + known.0 / 2) / known.0
}

#[embassy_executor::task]
pub async fn clock_task(_r: crate::ClockResources) {
    start_counter();
    RESET_TRIM.store(RCC.icscr().read().hsitrim(), Ordering::Relaxed);
    Timer::after_millis(COARSE_MS).await;
    let counter = Extended::new();
    let mut number: u16 = 0;
    loop {
        if let Some(trim) = take_wanted_trim() {
            RCC.icscr().modify(|w| w.set_hsitrim(trim));
            info!("clock: HSITRIM {=u8}", trim);
            Timer::after_millis(COARSE_MS).await;
        }
        CRS.icr().write(|w| {
            w.set_syncokc(true);
            w.set_syncwarnc(true);
            w.set_errc(true);
            w.set_esyncc(true);
        });
        let start = counter.last_capture();
        Timer::after_millis(COARSE_MS).await;
        let coarse = counter.last_capture() - start;
        let known = (coarse, periods(coarse, (COUNTS_PER_3_PERIODS, 3)));
        Timer::after_millis(GATE_MS).await;
        let counts = counter.last_capture() - start;
        // a coarse gate of n periods knows the clock to 1/10923/n, which the long gate cannot miscount by half
        let n = periods(counts, known);
        number = number.wrapping_add(1);
        publish(number, counts, n);
    }
}

/// The trim asked for since the last call. The M0+ has no atomic swap.
fn take_wanted_trim() -> Option<u8> {
    critical_section::with(|_| {
        let trim = WANTED_TRIM.load(Ordering::Relaxed);
        WANTED_TRIM.store(NO_TRIM, Ordering::Relaxed);
        (trim != NO_TRIM).then_some(trim)
    })
}

fn publish(number: u16, counts: u64, n: u64) {
    let exact = (n * COUNTS_PER_3_PERIODS) as i64;
    let error = (counts as i64 * 3 - exact) * 100_000_000 / exact;
    let isr = CRS.isr().read();
    let hsi = RCC.icscr().read();
    let mut flags = 0;
    if isr.syncokf() || isr.syncwarnf() {
        flags |= FLAG_SOF;
    }
    if isr.syncwarnf() {
        flags |= FLAG_SYNC_WARN;
    }
    if isr.errf() {
        flags |= FLAG_SYNC_ERROR;
    }
    let mut r = [0; SMBUS_BLOCK_MAX];
    r[0] = LAYOUT;
    r[1] = flags;
    r[2..4].copy_from_slice(&number.to_le_bytes());
    r[4..8].copy_from_slice(&(counts as u32).to_le_bytes());
    r[8..12].copy_from_slice(&(n as u32).to_le_bytes());
    r[12..16].copy_from_slice(&(error as i32).to_le_bytes());
    r[16] = hsi.hsical();
    r[17] = hsi.hsitrim();
    r[18..20].copy_from_slice(&RCC.crrcr().read().hsi48cal().to_le_bytes());
    r[20] = CRS.cr().read().trim();
    r[21] = isr.fedir() as u8;
    r[22..24].copy_from_slice(&isr.fecap().to_le_bytes());
    let temperature = adc::latest().map_or(i16::MIN, |a| a.temp_cdeg);
    r[24..26].copy_from_slice(&temperature.to_le_bytes());
    r[28..32].copy_from_slice(&(Instant::now().as_millis() as u32).to_le_bytes());
    LAST.lock(|l| l.set(r));
    if flags & FLAG_SOF == 0 {
        LAST_WITHOUT_SOF.lock(|l| l.set(r));
    }
}
