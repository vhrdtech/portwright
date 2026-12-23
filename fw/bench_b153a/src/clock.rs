//! HSI16 against HSI48, as raw counts, with HSITRIM untouched or under the release's CAN trim (FW-36). HSI48 / 1024
//! goes to MCO, which no pin has, and from there to TIM17's input (TISEL 3: `TIM_TIM17_TI1_MCO` in ST's driver). TIM17
//! counts the 64 MHz made from HSI16 and captures every eighth edge, so 8 * 1024 periods of HSI48 are 32768 / 3 counts
//! when both are exact.
//!
//! With SOF the CRS keeps HSI48 near the host's clock, but leaves an error below its limit (FELIM, some 700 ppm) alone.
//! So the record has both errors: HSI16's against HSI48, and HSI48's against SOF, the mean of the CRS's readings in the
//! gate. Their sum is HSI16's error against the host. Without SOF only the first one means something: the difference of
//! two free oscillators.
//!
//! The gate is filled with readings made as the release's trim makes them, from the same functions and over the same
//! time. Their spread is the noise that the trim decides on.
//!
//! The trim is the release's `src/can/trim.rs`, off until [`start_release_trim`]. It measures with TIM14 and its
//! own short gate, so TIM17's records are a second opinion on what it holds.

use core::cell::Cell;
use core::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use defmt::{info, unwrap};
use embassy_executor::Spawner;
use embassy_stm32::Peri;
use embassy_stm32::pac::timer::vals::{CcmrInputCcs, FilterValue};
use embassy_stm32::pac::{CRS, RCC, TIM17, USB};
use embassy_stm32::peripherals;
use embassy_stm32::rcc;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, TICK_HZ, Timer};
use portwright_board::can::trim::{self, Clock, hsi48_ppm, relative_ppm};

use crate::adc;
use crate::hub::SMBUS_BLOCK_MAX;

/// Counts of TIM17 in one tick of the time driver: both come from the PLL, so they never drift apart.
const COUNTS_PER_TICK: u64 = crate::HCLK_HZ as u64 / TICK_HZ;
/// Three capture periods in counts of an exact clock.
const COUNTS_PER_3_PERIODS: u64 = 32768;
/// The first gate: short enough that an error of 2 % does not miscount its periods.
const COARSE_MS: u64 = 4;
const GATE_MS: u64 = 1000;
/// `MEASURE_US` of the release's `src/can/trim.rs`.
const READING_US: u64 = 1_365;
/// Trim steps either way of the reset value: 0.2 to 0.4 % each (DS13560 rev 6, table 44).
const TRIM_SPAN: u8 = 2;

const LAYOUT: u8 = 2;
const FLAG_SOF: u8 = 1;
const FLAG_SYNC_WARN: u8 = 2;
const FLAG_SYNC_ERROR: u8 = 4;
const FLAG_TRIMMED: u8 = 8;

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
/// | 0 | layout, 2 |
/// | 1 | flags: 1 SOF seen in the gate, 2 sync warning, 4 sync error (with the trim: since its last reading), 8 HSITRIM changed in the gate |
/// | 2..4 | number of the record |
/// | 4..8 | counts of 64 MHz in the gate |
/// | 8..12 | capture periods in the gate, 8192 of HSI48 each |
/// | 12..16 | error of HSI16 against HSI48 in 0.01 ppm, signed |
/// | 16, 17 | HSICAL, HSITRIM |
/// | 18..20 | HSI48CAL |
/// | 20, 21 | CRS TRIM, how often it changed in the gate (255: or more) |
/// | 22..24 | mean error of HSI48 against SOF in 0.1 ppm, signed; no meaning without SOF |
/// | 24..26 | die temperature in 0.01 °C, signed |
/// | 26 | the release's trim: 0 not started, 1 clock lost, 2 held, 3 locked |
/// | 27 | standard deviation of single readings of HSI16 against SOF, in 4 ppm (255: or more) |
/// | 28..32 | uptime in ms |
pub fn record() -> Record {
    LAST.lock(Cell::get)
}

pub fn record_without_sof() -> Record {
    LAST_WITHOUT_SOF.lock(Cell::get)
}

static START_TRIM: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static IS_TRIMMING: AtomicBool = AtomicBool::new(false);

/// Starts the release's trim. Only a reset ends it, as in the release.
pub fn start_release_trim() {
    START_TRIM.signal(());
}

#[embassy_executor::task]
pub async fn release_trim_task(spawner: Spawner, tim14: Peri<'static, peripherals::TIM14>) {
    START_TRIM.wait().await;
    IS_TRIMMING.store(true, Ordering::Relaxed);
    info!("clock: the release's trim starts");
    spawner.spawn(unwrap!(crate::can_trim::trim_task(tim14)));
}

/// Asks for a trim, `false` when it is more than [`TRIM_SPAN`] steps away, the task does not run yet, or the release's
/// trim has the register.
pub fn set_trim(trim: u8) -> bool {
    let reset = RESET_TRIM.load(Ordering::Relaxed);
    let is_free = reset != NO_TRIM && !IS_TRIMMING.load(Ordering::Relaxed);
    let is_taken = is_free && trim.abs_diff(reset) <= TRIM_SPAN;
    if is_taken {
        WANTED_TRIM.store(trim, Ordering::Relaxed);
    }
    is_taken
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
pub async fn clock_task(_tim17: Peri<'static, peripherals::TIM17>) {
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
        // the trim clears these flags itself, and a reading of its own is lost when someone else does
        if !IS_TRIMMING.load(Ordering::Relaxed) {
            CRS.icr().write(|w| {
                w.set_syncokc(true);
                w.set_syncwarnc(true);
                w.set_errc(true);
                w.set_esyncc(true);
            });
        }
        let frame = USB.fnr().read().fn_();
        let start = counter.last_capture();
        Timer::after_millis(COARSE_MS).await;
        let coarse = counter.last_capture() - start;
        let known = (coarse, periods(coarse, (COUNTS_PER_3_PERIODS, 3)));
        let gate = gate().await;
        let counts = counter.last_capture() - start;
        // a coarse gate of n periods knows the clock to 1/10923/n, which the long gate cannot miscount by half
        let n = periods(counts, known);
        number = number.wrapping_add(1);
        // the frame number wraps after 2.048 s, the gate is half of that
        let has_sof = USB.fnr().read().fn_() != frame;
        publish(number, counts, n, has_sof, &gate);
    }
}

/// What the readings in a gate say.
struct Gate {
    /// Mean error of HSI48 against SOF in 0.1 ppm.
    hsi48_error: i16,
    /// Standard deviation of single readings of HSI16 against SOF, in 4 ppm.
    noise: u8,
    /// Changes of the CRS's TRIM.
    sync_steps: u8,
    /// HSITRIM changed.
    has_step: bool,
}

/// Fills [`GATE_MS`] with readings.
async fn gate() -> Gate {
    let end = Instant::now() + Duration::from_millis(GATE_MS);
    let hsi_trim = RCC.icscr().read().hsitrim();
    let mut sync_trim = CRS.cr().read().trim();
    let mut sync_steps: u8 = 0;
    let mut has_step = false;
    let mut hsi48_sum: i32 = 0;
    let mut syncs: i32 = 0;
    let mut sum: i64 = 0;
    let mut squares: i64 = 0;
    let mut readings: i64 = 0;
    while Instant::now() < end {
        let (first, at) = capture();
        Timer::after_micros(READING_US).await;
        let (second, until) = capture();
        // both fields hold until the next frame, also when the trim clears the flags beside them
        let sync = CRS.isr().read();
        let hsi48 = hsi48_ppm(sync.fecap(), sync.fedir());
        hsi48_sum += hsi48;
        syncs += 1;
        let elapsed_us = until.duration_since(at).as_micros() as u32;
        // `None` when another task held this one up
        if let Some(relative) = relative_ppm(first, second, trim::periods(elapsed_us)) {
            let error = i64::from(relative + hsi48);
            sum += error;
            squares += error * error;
            readings += 1;
        }
        has_step |= RCC.icscr().read().hsitrim() != hsi_trim;
        let now = CRS.cr().read().trim();
        if now != sync_trim {
            sync_trim = now;
            sync_steps = sync_steps.saturating_add(1);
        }
    }
    let readings = readings.max(1);
    let mean = sum / readings;
    let variance = (squares / readings - mean * mean).max(0) as u64;
    Gate {
        hsi48_error: (hsi48_sum * 10 / syncs.max(1)).clamp(i16::MIN.into(), i16::MAX.into()) as i16,
        noise: (variance.isqrt() / 4).min(u8::MAX.into()) as u8,
        sync_steps,
        has_step,
    }
}

/// The last capture and the time.
fn capture() -> (u16, Instant) {
    critical_section::with(|_| (TIM17.ccr(0).read().ccr(), Instant::now()))
}

/// The trim asked for since the last call. The M0+ has no atomic swap.
fn take_wanted_trim() -> Option<u8> {
    critical_section::with(|_| {
        let trim = WANTED_TRIM.load(Ordering::Relaxed);
        WANTED_TRIM.store(NO_TRIM, Ordering::Relaxed);
        // one asked for just before the release's trim started comes too late
        (trim != NO_TRIM && !IS_TRIMMING.load(Ordering::Relaxed)).then_some(trim)
    })
}

fn publish(number: u16, counts: u64, n: u64, has_sof: bool, gate: &Gate) {
    let exact = (n * COUNTS_PER_3_PERIODS) as i64;
    let error = (counts as i64 * 3 - exact) * 100_000_000 / exact;
    let isr = CRS.isr().read();
    let hsi = RCC.icscr().read();
    let mut flags = 0;
    if has_sof {
        flags |= FLAG_SOF;
    }
    if gate.has_step {
        flags |= FLAG_TRIMMED;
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
    r[21] = gate.sync_steps;
    r[22..24].copy_from_slice(&gate.hsi48_error.to_le_bytes());
    let temperature = adc::latest().map_or(i16::MIN, |a| a.temp_cdeg);
    r[24..26].copy_from_slice(&temperature.to_le_bytes());
    r[26] = match (
        IS_TRIMMING.load(Ordering::Relaxed),
        crate::can_trim::clock(),
    ) {
        (false, _) => 0,
        (true, Clock::Lost) => 1,
        (true, Clock::Held) => 2,
        (true, Clock::Locked) => 3,
    };
    r[27] = gate.noise;
    r[28..32].copy_from_slice(&(Instant::now().as_millis() as u32).to_le_bytes());
    LAST.lock(|l| l.set(r));
    if flags & FLAG_SOF == 0 {
        LAST_WITHOUT_SOF.lock(|l| l.set(r));
    }
}
