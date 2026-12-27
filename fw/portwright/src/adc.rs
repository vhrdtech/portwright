//! Continuous ADC1 sampling into a DMA ring buffer, converted to mV / °C and published via [`latest`].
//!
//! Inputs, selected by [`ChannelSet`]:
//! - [`ChannelSet::Base`]: PA3, PA5 (the plug's VBUS), PA7, PB0, Vtemp, Vrefint
//! - [`ChannelSet::Extended`]: the above and the header's H0
//! - [`ChannelSet::Full`]: the above, the plug's SBU1 and SBU2 and VIO
//!
//! While VIO is on it is in every set, for its supervision ([`sample_vio`], `src/vio.rs`).
//!
//! The pins of the board's own circuits are in [`AdcBoardInputs`]. The sampling never writes a pin's mode: H0
//! and the SBU pins belong to other functions too, so `adc.read` puts them in analog mode under the claim table's
//! lock (`crate::pins::sense_sbu`, `sense_h0`). When a function takes the SBU pins, the task leaves
//! [`ChannelSet::Full`], so the converter does not load a running bus.
//!
//! Averaging is done in hardware (oversampling), and each update uses the newest sequence of a DMA half buffer.
//! Software averaging over the whole half buffer is left commented out in [`run`].
//!
//! Before use the ADC is calibrated [`CAL_ITERATIONS`] times and the averaged calibration factor is written
//! back, as done by `HAL_ADCEx_Calibration_Start` for STM32G0.
//!
//! Conversion (RM0444 "Calculating the actual VDDA voltage using the internal reference voltage"):
//! - VDDA = VREFINT_CAL_VREF * VREFINT_CAL / VREFINT_DATA, VREFINT_CAL from the factory (read at VDDA = 3.0 V)
//! - Vch = VDDA * ADC_DATA / FULL_SCALE
//! - T: the line through the factory readings TS_CAL1 (30 °C) and TS_CAL2 (130 °C), `portwright_board::die_temperature`
//! - VBUS_IN, the plug's VBUS and the current are corrected with the board's calibration ([`set_calibration`], FW-9)

use core::cell::Cell;
use core::num::{NonZeroU32, NonZeroUsize};
use core::sync::atomic::{AtomicU32, Ordering};

use defmt::{info, unwrap, warn};
use embassy_stm32::adc::{
    Adc, AdcChannel, BorrowedAdcChannel, Clock, Config as AdcConfig, Oversampling,
    OversamplingRatio, Prescaler, SampleTime, VREF_CALIB_MV,
};
use embassy_stm32::peripherals::{ADC1, DMA1_CH1};
use embassy_stm32::{Peri, pac, rcc};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Duration, Instant, block_for};
use portwright_board::calibration::Calibration;
use portwright_board::die_temperature;
use portwright_board::power::{
    HoldWatch, PlugAbove, RATING_MV, REVERSE_MARGIN_DEFAULT_MV, divider_code_x16,
    plug_above_receptacle,
};
use portwright_board::vio::target::Lines;
use static_cell::StaticCell;

use crate::board::AdcBoardInputs;
use crate::{AdcResources, Irqs};

/// ADC clock = ADCSEL clock (PLL P, 32 MHz, set in main) / PRESC = 32 MHz.
/// Must stay <= [`ADC_CLOCK_MAX_HZ`], checked at startup.
const PRESC: Prescaler = Prescaler::Div1;
const ADC_CLOCK_MAX_HZ: u32 = 35_000_000;
/// Vtemp and Vrefint: >= 5 us (ts_temp) and >= 4 us (ts_vrefint), checked at startup.
/// 160.5 cycles = 5.02 us at 32 MHz. 79.5 cycles only reach 5 us up to 15.9 MHz, and 160.5 (the longest) up to
/// 32.1 MHz, so the ADC clock must not exceed 32.1 MHz.
const SAMPLE_TIME_INTERNAL: SampleTime = SampleTime::Cycles1605;
const INTERNAL_SAMPLE_MIN_NS: u32 = 5_000;
/// External pins. 79.5 cycles = 2.48 us at 32 MHz. 39.5 cycles (1.23 us) was too short for PA7 (button switch,
/// read ~20 mV low), so keep this unless all sources on the external inputs are low impedance.
const SAMPLE_TIME_EXTERNAL: SampleTime = SampleTime::Cycles795;
/// Hardware oversampling: 32 conversions summed and shifted right by 1, so each DMA value is the channel
/// average in 1/16 LSB (<= 65520, the 16 bit data register limit), the unit the conversions below work in.
/// Conversion = sample time + 12.5 cycles, so at 32 MHz one oversampled channel takes 173 us (internal) or
/// 92 us (external): one sequence every 714 us (Base, ~1.4 kHz), and longer with more inputs ([`Sequence::us`]).
const OVERSAMPLING: Oversampling = Oversampling::new(OversamplingRatio::X32, 1);
const INTERNAL_US: u32 = 173;
const EXTERNAL_US: u32 = 92;
/// Averaged calibration runs.
const CAL_ITERATIONS: u32 = 8;
/// DMA ring buffer length in samples. A set uses the part of it whose halves hold whole sequences ([`Sequence::per_half`]),
/// giving one [`Readings`] update per 14.3 ms (Base) at 32 MHz.
const DMA_BUF_LEN: usize = 240;
const HALF_LEN_MAX: usize = DMA_BUF_LEN / 2;
/// 12 bit.
const FULL_SCALE: u32 = 4095;
/// Vtemp raw data at 30 °C and at 130 °C, VDDA = VREF_CALIB_MV (DS13560 rev 6, table 5).
const TS_CAL1_ADDR: *const u16 = 0x1FFF_75A8 as *const u16;
const TS_CAL2_ADDR: *const u16 = 0x1FFF_75CA as *const u16;
const _: () = assert!(VREF_CALIB_MV == die_temperature::CAL_VREF_MV);
/// Clamp for the computed VDDA (spec max is 3.6 V). Keeps the integer math below from overflowing.
const VDDA_MAX_MV: u32 = 5000;
/// Bidirectional current sense on PB0: shunt in mOhm, amplifier gain, output referenced to VDDA / 2.
/// I = (V - VDDA / 2) / (gain * shunt), here 1 mV = 4 mA, saturated range about +-6.6A or +-7.2 A if considering 3.6V.
const SHUNT_MOHM: i32 = 5;
const CURRENT_AMP_GAIN: i32 = 50;
/// Voltage divider in front of PA3 and of PA5, Vin = Vpin * (top + bottom) / bottom (x7.17, up to ~25.8 V at 3.6 V).
const PA3_R_TOP_OHM: u32 = 10_000;
const PA3_R_BOT_OHM: u32 = 1_620;
/// Default averaging window of the meter reading (API-12 `meter.window`).
pub const DEFAULT_WINDOW_US: u32 = 10_000;
#[cfg(feature = "debug-adc")]
const LOG_PERIOD: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
pub enum ChannelSet {
    /// PA3, PA5, PA7, PB0, Vtemp, Vrefint: what the guard and the meter need, always sampled
    Base,
    /// The base set and H0
    Extended,
    /// The extended set, SBU1, SBU2 and VIO
    Full,
}

/// Latest converted values, from the newest sequence of a DMA half buffer.
#[derive(Clone, Copy, Default, defmt::Format)]
pub struct Readings {
    pub vdda_mv: u16,
    /// Die temperature in 0.01 °C.
    pub temp_cdeg: i16,
    /// Measured on PA3 at the input of its divider ([`PA3_R_TOP_OHM`], [`PA3_R_BOT_OHM`]).
    pub input_voltage_mv: u16,
    /// PA7
    pub button_switch_mv: u16,
    /// Current through the shunt sensed on PB0 ([`SHUNT_MOHM`], [`CURRENT_AMP_GAIN`]), positive when the
    /// DUT is charged (computer to DUT), negative when the DUT feeds the computer.
    pub input_current_ma: i16,
    /// Highest [`Readings::input_voltage_mv`] of all sequences in the half buffer, for the VBUS guard
    /// (`src/power.rs`): a short rise between two updates isn't missed.
    pub peak_input_voltage_mv: u16,
    /// [`Readings::input_current_ma`] of the biggest magnitude in the half buffer, either sign.
    pub peak_input_current_ma: i16,
    /// Plug VBUS behind U601 (FW-99), measured on PA5.
    pub vbus_plug_mv: u16,
    /// Highest [`Readings::vbus_plug_mv`] of all sequences in the half buffer.
    pub peak_vbus_plug_mv: u16,
    /// The receptacle's or the plug's VBUS stayed above `portwright_board::power::RATING_MV` (FW-98).
    pub above_rating: bool,
    /// Plug VBUS stayed above the receptacle's by more than [`set_reverse_margin_mv`] (FW-112): both voltages of the
    /// newest sequence that shows it.
    pub plug_above: Option<PlugAbove>,
    /// The header's H0, `None` with [`ChannelSet::Base`]. H1..H3 are not on ADC capable pins.
    pub h0_mv: Option<u16>,
    /// The plug's SBU1 and SBU2 nets (FW-99), `None` unless [`ChannelSet::Full`] runs.
    pub sbu1_mv: Option<u16>,
    pub sbu2_mv: Option<u16>,
    /// The highest voltages of both SBU nets in the half buffer: the idle level of a line that talks (FW-109).
    pub sbu_peak: Option<Lines>,
    /// VIO, `None` unless it is on ([`sample_vio`]) or [`ChannelSet::Full`] runs.
    pub vio_mv: Option<u16>,
    /// The converter codes the values above come from (12 bit, averaged), for `adc.read`'s `raw`.
    pub raw: Raw,
    /// Boot-relative time of the update, ms.
    pub t_ms: u32,
}

/// 12 bit codes, averaged like the values. An input that is not in the sequence is 0.
#[derive(Clone, Copy, Default, defmt::Format)]
pub struct Raw {
    pub vref: u16,
    pub temp: u16,
    pub input_voltage: u16,
    pub button_switch: u16,
    pub input_current: u16,
    pub h0: u16,
    pub vbus_plug: u16,
    pub sbu1: u16,
    pub sbu2: u16,
}

/// Charge, energy and peak current since `since`, integrated over every update (API-12 `meter.totals`).
/// Kept in mC and mJ with the sub-unit remainder in nC / pJ, so no 64-bit division runs in the ADC task.
#[derive(Clone, Copy, Default, defmt::Format)]
pub struct Totals {
    /// Net charge towards the DUT, mC.
    pub charge_mc: i32,
    charge_rem_nc: i32,
    /// Net energy towards the DUT, mJ.
    pub energy_mj: i32,
    energy_rem_pj: i64,
    /// Largest current seen, in magnitude, signed like `input_current_ma`.
    pub peak_ma: i16,
    /// Start of the totals, ms since boot.
    pub since_ms: u32,
}

impl Totals {
    fn add(&mut self, current_ma: i32, power_uw: i32, dt_us: u32) {
        // mA x us = nC, uW x us = pJ
        self.charge_rem_nc += current_ma * dt_us as i32;
        let carry = self.charge_rem_nc / 1_000_000;
        self.charge_rem_nc -= carry * 1_000_000;
        self.charge_mc = self.charge_mc.saturating_add(carry);

        self.energy_rem_pj += power_uw as i64 * dt_us as i64;
        let carry = (self.energy_rem_pj / 1_000_000_000) as i32;
        self.energy_rem_pj -= carry as i64 * 1_000_000_000;
        self.energy_mj = self.energy_mj.saturating_add(carry);

        if current_ma.unsigned_abs() > self.peak_ma.unsigned_abs() as u32 {
            self.peak_ma = current_ma as i16;
        }
    }
}

static TOTALS: Mutex<CriticalSectionRawMutex, Cell<Totals>> = Mutex::new(Cell::new(Totals {
    charge_mc: 0,
    charge_rem_nc: 0,
    energy_mj: 0,
    energy_rem_pj: 0,
    peak_ma: 0,
    since_ms: 0,
}));

/// Totals since boot or the last [`reset_totals`].
pub fn totals() -> Totals {
    TOTALS.lock(Cell::get)
}

/// Starts the totals from zero now.
pub fn reset_totals() {
    let now_ms = Instant::now().as_millis() as u32;
    TOTALS.lock(|t| {
        t.set(Totals {
            since_ms: now_ms,
            ..Totals::default()
        })
    });
}

static WINDOW_US: AtomicU32 = AtomicU32::new(DEFAULT_WINDOW_US);

const BASE: &Sequence = Sequence::of(ChannelSet::Base, false);

/// Longest averaging window: one DMA half buffer of the quickest set.
pub const WINDOW_MAX_US: u32 = BASE.per_half.get() * BASE.us.get();
/// Shortest: one sequence of the base set and one more input. A set with a longer sequence averages one.
pub const WINDOW_MIN_US: u32 = BASE.us.get() + EXTERNAL_US;

/// Averaging window of [`Readings`], in us; the ADC task takes it at the next update.
pub fn set_window_us(us: u32) {
    WINDOW_US.store(us, Ordering::Relaxed);
}

pub fn window_us() -> u32 {
    WINDOW_US.load(Ordering::Relaxed)
}

static REVERSE_MARGIN_MV: AtomicU32 = AtomicU32::new(REVERSE_MARGIN_DEFAULT_MV as u32);

/// The margin of [`Readings::plug_above`], in mV; the ADC task takes it at the next update.
pub fn set_reverse_margin_mv(mv: i32) {
    REVERSE_MARGIN_MV.store(mv.unsigned_abs(), Ordering::Relaxed);
}

static LATEST: Mutex<CriticalSectionRawMutex, Cell<Option<Readings>>> = Mutex::new(Cell::new(None));

/// `meter.calibration`, `None` on a board without one and until the settings are open.
static CALIBRATION: Mutex<CriticalSectionRawMutex, Cell<Option<Calibration>>> =
    Mutex::new(Cell::new(None));

/// The board's calibration, `None` while readings are nominal.
pub fn calibration() -> Option<Calibration> {
    CALIBRATION.lock(Cell::get)
}

/// Corrects the readings with `calibration` from the next update on.
pub fn set_calibration(calibration: Calibration) {
    CALIBRATION.lock(|c| c.set(Some(calibration)));
}

/// Most recent readings, `None` until the first DMA half buffer has been converted.
pub fn latest() -> Option<Readings> {
    LATEST.lock(Cell::get)
}

/// What the converter samples. The external ones come first: [`AdcInputs`] is indexed by them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Input {
    Pa3,
    Pa7,
    Pb0,
    H0,
    VbusPlug,
    Vio,
    Sbu1,
    Sbu2,
    Temp,
    Vrefint,
}

const EXTERNAL_INPUTS: usize = Input::Temp as usize;
const INPUTS: usize = Input::Vrefint as usize + 1;

impl Input {
    const fn is_internal(self) -> bool {
        matches!(self, Input::Temp | Input::Vrefint)
    }

    fn sample_time(self) -> SampleTime {
        if self.is_internal() {
            SAMPLE_TIME_INTERNAL
        } else {
            SAMPLE_TIME_EXTERNAL
        }
    }
}

/// Sample time in half ADC clock cycles.
fn sample_half_cycles(t: SampleTime) -> u32 {
    match t {
        SampleTime::Cycles15 => 3,
        SampleTime::Cycles35 => 7,
        SampleTime::Cycles75 => 15,
        SampleTime::Cycles125 => 25,
        SampleTime::Cycles195 => 39,
        SampleTime::Cycles395 => 79,
        SampleTime::Cycles795 => 159,
        _ => 321,
    }
}

/// What one round of the converter samples: the inputs of a set, and the place of each one in the round. Made by the
/// compiler, so a list without an input that every set needs does not build.
struct Sequence {
    order: &'static [Input],
    /// The length of `order`.
    len: NonZeroUsize,
    /// One round takes this long (see [`OVERSAMPLING`]): sets how many of them make a window.
    us: NonZeroU32,
    /// Rounds in a DMA half buffer.
    per_half: NonZeroU32,
    pa3: usize,
    pa7: usize,
    pb0: usize,
    vbus_plug: usize,
    temp: usize,
    vrefint: usize,
    h0: Option<usize>,
    vio: Option<usize>,
    sbu1: Option<usize>,
    sbu2: Option<usize>,
}

impl Sequence {
    // With CHSELRMOD = 0 the G0 always scans enabled channels in ascending channel number order (SCANDIR = 0),
    // whatever the order passed to embassy, so the lists below are in that order (checked at startup).
    const fn of(set: ChannelSet, vio: bool) -> &'static Self {
        use Input::*;
        match (set, vio) {
            // channels 3, 5, 7, 8, 12, 13
            (ChannelSet::Base, false) => {
                const { &Self::new(&[Pa3, VbusPlug, Pa7, Pb0, Temp, Vrefint]) }
            }
            // and channel 0
            (ChannelSet::Base, true) => {
                const { &Self::new(&[Vio, Pa3, VbusPlug, Pa7, Pb0, Temp, Vrefint]) }
            }
            // channels 3, 5, 7, 8, 9, 12, 13
            (ChannelSet::Extended, false) => {
                const { &Self::new(&[Pa3, VbusPlug, Pa7, Pb0, H0, Temp, Vrefint]) }
            }
            // and channel 0
            (ChannelSet::Extended, true) => {
                const { &Self::new(&[Vio, Pa3, VbusPlug, Pa7, Pb0, H0, Temp, Vrefint]) }
            }
            // channels 0, 3, 5, 7, 8, 9, 11, 12, 13, 15
            (ChannelSet::Full, _) => {
                const { &Self::new(&[Vio, Pa3, VbusPlug, Pa7, Pb0, H0, Sbu1, Temp, Vrefint, Sbu2]) }
            }
        }
    }

    const fn new(order: &'static [Input]) -> Self {
        assert!(order.len() <= INPUTS, "an input is in the list twice");
        let len = NonZeroUsize::new(order.len()).expect("an empty list");
        let mut us = 0;
        let mut i = 0;
        while i < order.len() {
            us += if order[i].is_internal() {
                INTERNAL_US
            } else {
                EXTERNAL_US
            };
            i += 1;
        }
        Self {
            order,
            len,
            us: NonZeroU32::new(us).expect("a round takes time"),
            per_half: NonZeroU32::new((HALF_LEN_MAX / order.len()) as u32)
                .expect("a half buffer holds a round"),
            pa3: always(order, Input::Pa3),
            pa7: always(order, Input::Pa7),
            pb0: always(order, Input::Pb0),
            vbus_plug: always(order, Input::VbusPlug),
            temp: always(order, Input::Temp),
            vrefint: always(order, Input::Vrefint),
            h0: place(order, Input::H0),
            vio: place(order, Input::Vio),
            sbu1: place(order, Input::Sbu1),
            sbu2: place(order, Input::Sbu2),
        }
    }

    /// Samples in a DMA half buffer: whole rounds only.
    const fn half_len(&self) -> usize {
        self.per_half.get() as usize * self.len.get()
    }

    /// The codes of the input at `place`, one of each round in `samples`, oldest first.
    fn column(&self, samples: &[u16], place: usize) -> impl Iterator<Item = u32> {
        let codes = samples.iter().skip(place).step_by(self.len.get());
        codes.map(|&code| u32::from(code))
    }
}

/// Where `input` is in `order`.
const fn place(order: &[Input], input: Input) -> Option<usize> {
    let mut i = 0;
    while i < order.len() {
        if order[i] as usize == input as usize {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Where an input that every set has is in `order`.
const fn always(order: &[Input], input: Input) -> usize {
    place(order, input).expect("an input that every set needs is not in the list")
}

// the guard gets its updates no later with VIO sampled: 13.7 ms apart instead of 14.3 ms
const _: () = {
    const VIO: &Sequence = Sequence::of(ChannelSet::Base, true);
    assert!(VIO.per_half.get() * VIO.us.get() <= WINDOW_MAX_US);
};

/// The external inputs, made once at boot: making a channel sets its pin analog, which must not happen to a pin that
/// another function took since.
struct AdcInputs([BorrowedAdcChannel<'static, ADC1>; EXTERNAL_INPUTS]);

/// Run the ADC calibration [`CAL_ITERATIONS`] times and apply the average of the resulting factors.
/// Needs the regulator on, ADEN = 0 and DMAEN = 0 (see [`disable`]). Leaves the ADC enabled.
fn calibrate() -> u8 {
    let r = pac::ADC1;
    let mut sum = 0u32;
    for _ in 0..CAL_ITERATIONS {
        r.cr().modify(|w| w.set_adcal(true));
        while r.cr().read().adcal() {}
        sum += r.calfact().read().calfact() as u32;
    }
    let factor = ((sum + CAL_ITERATIONS / 2) / CAL_ITERATIONS) as u8;

    // ADEN must not be set within 4 ADC clock cycles after ADCAL clears (64 us at 62.5 kHz, the slowest clock)
    block_for(Duration::from_micros(100));
    // CALFACT can only be written while ADEN = 1 and ADSTART = 0
    r.isr().write(|w| w.set_adrdy(true));
    r.cr().modify(|w| w.set_aden(true));
    while !r.isr().read().adrdy() {}
    r.calfact().write(|w| w.set_calfact(factor));
    factor
}

/// Turns the converter off (ADDIS), keeping the regulator on: `Adc::new_blocking` leaves it enabled, and CCR
/// (VREFEN, TSEN) and the calibration need ADEN = 0. Needs ADSTART = 0.
fn disable() {
    let r = pac::ADC1;
    if r.cr().read().aden() {
        r.cr().modify(|w| w.set_addis(true));
        while r.cr().read().aden() {}
        // G0: 2 ADC kernel clocks between disabling and the next kernel-side step (calibration, CALFACT), else the
        // ADC may freeze (efton.sk STM32 gotcha 221); 1 us covers it at any ADC clock above 2 MHz
        block_for(Duration::from_micros(1));
    }
}

/// What to sample: the set of `adc.read`, and VIO with it.
#[derive(Clone, Copy)]
struct Wanted {
    set: ChannelSet,
    vio: bool,
}

impl Wanted {
    const fn sequence(self) -> &'static Sequence {
        Sequence::of(self.set, self.vio)
    }
}

static WANTED: Mutex<CriticalSectionRawMutex, Cell<Wanted>> = Mutex::new(Cell::new(Wanted {
    set: ChannelSet::Base,
    vio: false,
}));

fn want(f: impl FnOnce(&mut Wanted)) {
    WANTED.lock(|w| {
        let mut wanted = w.get();
        f(&mut wanted);
        w.set(wanted);
    });
}

/// Samples VIO in every set while it is on. Adding or dropping it costs the gap of [`set_channels`], except with
/// [`ChannelSet::Full`].
pub fn sample_vio(on: bool) {
    want(|w| w.vio = on);
}

/// Switch the sampled channel set. The ADC is reinitialized and recalibrated, so [`latest`] returns `None`
/// for one DMA half buffer (~15 ms) after the switch, which follows the next update. No effect if `set` is already active.
pub fn set_channels(set: ChannelSet) {
    want(|w| w.set = set);
}

/// The channel set asked for last.
pub fn channels() -> ChannelSet {
    WANTED.lock(Cell::get).set
}

#[embassy_executor::task]
pub async fn adc_task(r: AdcResources, board: AdcBoardInputs) {
    static DMA_BUF: StaticCell<[u16; DMA_BUF_LEN]> = StaticCell::new();
    let dma_buf = DMA_BUF.init([0; DMA_BUF_LEN]);
    let AdcResources {
        mut adc,
        mut dma,
        pa3,
        pa7,
        pb0,
    } = r;
    // in the order of `Input`
    let mut inputs = AdcInputs([
        pa3.degrade_adc(),
        pa7.degrade_adc(),
        pb0.degrade_adc(),
        board.h0,
        board.vbus_plug,
        board.vio,
        board.sbu1,
        board.sbu2,
    ]);
    // meter.reading samples for hosts observing it in Samples mode (API-39); the task is spawned once
    let mut meter_samples = crate::ww::MeterSamples::take();
    // what observers of meter.reading / temperature / totals were last told (deadband, SRV-25)
    let mut meter_marks = crate::ww::MeterMarks::new();
    loop {
        run(
            adc.reborrow(),
            dma.reborrow(),
            &mut inputs,
            dma_buf,
            WANTED.lock(Cell::get),
            meter_samples.as_mut(),
            &mut meter_marks,
        )
        .await;
        // run() dropped the ring buffered ADC: ADC stopped and its clock disabled, DMA channel stopped
        LATEST.lock(|l| l.set(None));
    }
}

/// Samples `wanted` until other inputs are wanted ([`WANTED`]), which an update can want too: a function has the SBU
/// pins. Every call gives one update at least.
async fn run(
    adc: Peri<'_, ADC1>,
    dma: Peri<'_, DMA1_CH1>,
    inputs: &mut AdcInputs,
    dma_buf: &mut [u16; DMA_BUF_LEN],
    wanted: Wanted,
    mut meter_samples: Option<&mut crate::ww::MeterSamples>,
    meter_marks: &mut crate::ww::MeterMarks,
) {
    let adc_hz = rcc::frequency::<ADC1>().0 / PRESC.divisor();
    let internal_ns = sample_half_cycles(SAMPLE_TIME_INTERNAL) * 500_000 / (adc_hz / 1000);
    defmt::assert!(
        adc_hz <= ADC_CLOCK_MAX_HZ,
        "ADC clock {} Hz too high, raise PRESC",
        adc_hz
    );
    defmt::assert!(
        internal_ns >= INTERNAL_SAMPLE_MIN_NS,
        "Vtemp/Vrefint sample time {} ns too short, raise SAMPLE_TIME_INTERNAL",
        internal_ns
    );

    let mut config = AdcConfig::default();
    config.clock = Clock::Async(PRESC);
    config.oversampling = Some(OVERSAMPLING);
    // Calibrated once (single run) and enabled: turned off again for the internal channels and our calibration
    let mut adc = Adc::new_blocking(adc, config);
    disable();
    // CCR (VREFEN, TSEN) is only writable while ADEN = 0, so before calibrate() enables the ADC
    let mut vrefint = adc.enable_vrefint();
    let vrefint_cal = vrefint.calibrated_value() as u32;
    let mut temp = adc.enable_temperature();
    let ccr = pac::ADC1.ccr().read();
    defmt::assert!(ccr.vrefen() && ccr.tsen(), "ADC: VREFEN/TSEN not set");
    // SAFETY: factory calibration values in system memory, always readable
    let (ts_cal1, ts_cal2) =
        unsafe { (TS_CAL1_ADDR.read_volatile(), TS_CAL2_ADDR.read_volatile()) };
    let temperature = die_temperature::Line::new(ts_cal1, ts_cal2);
    let calfact = calibrate();
    info!(
        "ADC: {}, VIO {}, {} kHz, CALFACT {}, VREFINT_CAL {}, TS_CAL1 {}, TS_CAL2 {} (used: {})",
        wanted.set,
        wanted.vio,
        adc_hz / 1000,
        calfact,
        vrefint_cal,
        ts_cal1,
        ts_cal2,
        temperature.is_two_points()
    );

    let seq = wanted.sequence();
    let half_len = seq.half_len();
    // copies of the channels made at boot: no pin changes its mode here
    let mut channels: [Option<BorrowedAdcChannel<'_, ADC1>>; INPUTS] = [const { None }; INPUTS];
    for (slot, ch) in channels.iter_mut().zip(&mut inputs.0) {
        *slot = Some(ch.reborrow_adc());
    }
    channels[Input::Temp as usize] = Some(temp.reborrow_adc());
    channels[Input::Vrefint as usize] = Some(vrefint.reborrow_adc());
    let mut last_ch = None;
    let mut hw_channels = [0u8; INPUTS];
    let sequence = seq
        .order
        .iter()
        .zip(&mut hw_channels)
        .map(|(&input, slot)| {
            let ch = unwrap!(channels[input as usize].take());
            let hw = ch.get_hw_channel();
            defmt::assert!(
                last_ch < Some(hw),
                "ADC sequence must be in ascending channel order"
            );
            last_ch = Some(hw);
            *slot = hw;
            (ch, input.sample_time())
        });

    // Sample times per channel (SMPSEL) and CHSELR with its CCRDY handshake are set up by embassy
    let mut ring = adc.into_ring_buffered(dma, &mut dma_buf[..2 * half_len], Irqs, sequence, None);
    let smpr = pac::ADC1.smpr().read();
    for (&input, &hw) in seq.order.iter().zip(&hw_channels) {
        let slot = smpr.smpsel(hw as usize) as usize;
        defmt::assert!(
            smpr.smp(slot) == input.sample_time(),
            "ADC: channel {} has the wrong sample time",
            hw
        );
    }
    info!("ADC: SMPR {:#010x}", smpr.0);
    ring.start();

    let mut samples = [0u16; HALF_LEN_MAX];
    let samples = &mut samples[..half_len];
    let mut rating = HoldWatch::new();
    let mut reverse = HoldWatch::new();
    #[cfg(feature = "debug-adc")]
    let mut next_log = embassy_time::Instant::now();
    loop {
        let res = ring.read(samples).await;
        if res.is_err() {
            // consumer fell behind: drop the stale data, reads stay aligned to whole sequences
            cnt::cnt!(adc_overruns: u32, warn);
            warn!("ADC: DMA ring buffer overrun");
            // a halt of the core looks like this, and the next update is a half buffer away
            crate::power::check_halt();
            ring.clear();
            continue;
        }

        // The newest `n` sequences of the half buffer (the meter window, at least one), averaged on top of the
        // hardware oversampling: in 1/16 LSB (<= 65520)
        let n = NonZeroU32::new(window_us() / seq.us)
            .unwrap_or(NonZeroU32::MIN)
            .min(seq.per_half);
        let older = (seq.per_half.get() - n.get()) as usize;
        let avg_x16 = |place: usize| {
            let sum: u32 = seq.column(samples, place).skip(older).sum();
            (sum + n.get() / 2) / n
        };

        let vref_x16 = avg_x16(seq.vrefint).max(1);
        let vdda_mv =
            ((VREF_CALIB_MV * vrefint_cal * 16 + vref_x16 / 2) / vref_x16).min(VDDA_MAX_MV);
        let code_mv =
            |code_x16: u32| ((vdda_mv * code_x16 + FULL_SCALE * 8) / (FULL_SCALE * 16)) as u16;
        let mv = |place: usize| code_mv(avg_x16(place));
        // Scaled back through the divider from the 1/16 mV pin voltage to keep resolution
        let nominal_mv = |code_x16: u32| {
            let pin_x16 = vdda_mv * code_x16 / FULL_SCALE;
            let div = 16 * PA3_R_BOT_OHM;
            ((pin_x16 * (PA3_R_TOP_OHM + PA3_R_BOT_OHM) + div / 2) / div) as u16
        };
        let calibration = calibration().unwrap_or(Calibration::NOMINAL);
        let input_mv = |code_x16: u32| calibration.vbus_in_mv(nominal_mv(code_x16));
        let plug_mv = |code_x16: u32| calibration.vbus_plug_mv(nominal_mv(code_x16));
        let input_voltage_mv = input_mv(avg_x16(seq.pa3));
        // Offset from the VDDA / 2 reference in codes (ratiometric, so exact whatever VDDA is), then
        // mA = mV * 1000 / (gain * shunt_mOhm), from the 1/16 mV voltage to keep resolution
        // REF minus output: the amplifier output drops below REF when the DUT is charged (B153A INA181 IN+ on the
        // plug side of the shunt), and charging is positive
        let current_ma = |code_x16: u32, vbus_in_mv: u16| {
            let pb0_code_x16 = (FULL_SCALE * 8) as i32 - code_x16 as i32;
            let pb0_x16 = pb0_code_x16 * vdda_mv as i32 / FULL_SCALE as i32;
            let div = 16 * CURRENT_AMP_GAIN * SHUNT_MOHM;
            let half = if pb0_x16 < 0 { -div / 2 } else { div / 2 };
            let nominal_ma = ((pb0_x16 * 1000 + half) / div) as i16;
            calibration.current_ma(nominal_ma, vbus_in_mv)
        };
        let input_current_ma = current_ma(avg_x16(seq.pb0), input_voltage_mv);

        // Worst case of all sequences in the half buffer, for the guard: highest PA3 and PA5 code, PB0 code furthest from
        // the VDDA / 2 reference (codes only here, one conversion each at the end)
        let pa3_max = seq.column(samples, seq.pa3).fold(0, u32::max);
        let pa5_max = seq.column(samples, seq.vbus_plug).fold(0, u32::max);
        let pb0_min = seq.column(samples, seq.pb0).fold(u32::MAX, u32::min);
        let pb0_max = seq.column(samples, seq.pb0).fold(0, u32::max);
        let peak_mv = |place: usize| seq.column(samples, place).max().map(code_mv);
        let sbu_peak = seq
            .sbu1
            .and_then(peak_mv)
            .zip(seq.sbu2.and_then(peak_mv))
            .map(|(sbu1_mv, sbu2_mv)| Lines { sbu1_mv, sbu2_mv });
        // nominal codes: no calibration moves this cut or the reverse-power guard
        let vbus_code = |mv| divider_code_x16(mv, vdda_mv, PA3_R_TOP_OHM, PA3_R_BOT_OHM);
        let rating_code = vbus_code(RATING_MV as u32);
        // both VBUS of each round: the receptacle's, the plug's
        let both = || {
            let plug = seq.column(samples, seq.vbus_plug);
            seq.column(samples, seq.pa3).zip(plug)
        };
        let above_rating = rating
            .update(
                both().map(|(pa3, pa5)| (pa3.max(pa5) > rating_code).then_some(())),
                seq.us.get(),
            )
            .is_some();
        let margin_code = vbus_code(REVERSE_MARGIN_MV.load(Ordering::Relaxed));
        let plug_above = reverse
            .update(
                both().map(|(pa3, pa5)| {
                    plug_above_receptacle(pa5, pa3, margin_code).then_some((pa3, pa5))
                }),
                seq.us.get(),
            )
            .map(|(pa3, pa5)| PlugAbove {
                plug_mv: i32::from(plug_mv(pa5)),
                vbus_mv: i32::from(input_mv(pa3)),
            });
        let peak_input_voltage_mv = input_mv(pa3_max);
        let (i_low, i_high) = (
            current_ma(pb0_min, input_voltage_mv),
            current_ma(pb0_max, input_voltage_mv),
        );
        let peak_input_current_ma = if i_low.unsigned_abs() >= i_high.unsigned_abs() {
            i_low
        } else {
            i_high
        };

        let temp_cdeg = temperature.cdeg(avg_x16(seq.temp) as u16, vdda_mv);

        let code = |place: usize| ((avg_x16(place) + 8) / 16) as u16;
        let now = Instant::now();
        let now_ms = now.as_millis() as u32;
        let readings = Readings {
            raw: Raw {
                vref: code(seq.vrefint),
                temp: code(seq.temp),
                input_voltage: code(seq.pa3),
                button_switch: code(seq.pa7),
                input_current: code(seq.pb0),
                h0: seq.h0.map_or(0, code),
                vbus_plug: code(seq.vbus_plug),
                sbu1: seq.sbu1.map_or(0, code),
                sbu2: seq.sbu2.map_or(0, code),
            },
            t_ms: now_ms,
            vdda_mv: vdda_mv as u16,
            temp_cdeg,
            input_voltage_mv,
            button_switch_mv: mv(seq.pa7),
            input_current_ma,
            peak_input_voltage_mv,
            peak_input_current_ma,
            vbus_plug_mv: plug_mv(avg_x16(seq.vbus_plug)),
            peak_vbus_plug_mv: plug_mv(pa5_max),
            above_rating,
            plug_above,
            h0_mv: seq.h0.map(mv),
            sbu1_mv: seq.sbu1.map(mv),
            sbu2_mv: seq.sbu2.map(mv),
            sbu_peak,
            vio_mv: seq.vio.map(mv),
        };
        LATEST.lock(|l| l.set(Some(readings)));
        crate::power::on_adc();
        crate::vio::poll();
        let since_last = meter_marks.update(&readings, now);

        // meter.reading samples (API-39): every sequence of the half buffer, not averaged over `window` (rows of a
        // host's `every` are the mean of their interval, API-71), the newest one taken about now (the task's wake-up
        // after the DMA half transfer)
        if let Some(m) = meter_samples.as_mut()
            && m.is_sampling()
        {
            let now_us = now.as_micros() as u32;
            let rounds = seq
                .column(samples, seq.pa3)
                .zip(seq.column(samples, seq.pb0));
            for (k, (pa3, pb0)) in rounds.enumerate() {
                let newer = seq.per_half.get() - 1 - k as u32;
                let t_us = now_us.wrapping_sub(newer * seq.us.get());
                let vbus_in_mv = input_mv(pa3);
                m.push(t_us, vbus_in_mv as i32, current_ma(pb0, vbus_in_mv) as i32);
            }
        }

        // totals: this update's value over the time since the last one, also across a change of the inputs
        if let Some(dt) = since_last {
            let dt_us = dt.as_micros().min(100_000) as u32;
            let current_ma = input_current_ma as i32;
            // mV x mA = uW
            let power_uw = input_voltage_mv as i32 * current_ma;
            TOTALS.lock(|t| {
                let mut v = t.get();
                v.add(current_ma, power_uw, dt_us);
                t.set(v);
            });
        }

        if wanted.set == ChannelSet::Full
            && crate::pins::sbu_holder().is_some()
            && !crate::target::measuring()
        {
            crate::expander::sense_sbu(false);
            want(|w| w.set = ChannelSet::Extended);
        }

        #[cfg(feature = "debug-adc")]
        if embassy_time::Instant::now() >= next_log {
            next_log += LOG_PERIOD;
            defmt::debug!("ADC: {}", readings);
        }

        // only here, so every start gives the guard an update, however often VIO is switched
        if WANTED.lock(Cell::get).sequence().order != seq.order {
            return;
        }
    }
}
