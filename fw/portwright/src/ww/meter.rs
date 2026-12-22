//! `meter`: the power meter in SI units (`PowerMeter`, API-12), from the ADC task's windowed readings
//! (`src/adc.rs`). Values are integers: V and A in milli, W in milli, J and C in milli, °C in milli.

use super::{Context, ServerState};
use crate::adc::{self, Readings};
use cnt::cnt;
use defmt::info;
use embassy_time::{Duration, Instant, Timer};
use portable_atomic::{AtomicU32, Ordering};
use portwright_api::Cause;
use portwright_api::{DieTemperature, MeterError};
use portwright_api::{MeterCalibration, MeterDeadband, MeterReading, MeterTotals};
use portwright_board::calibration::{self, Calibration};
use wire_weaver::CommonError;
use wire_weaver::prelude::*;
use ww_si::ww_numeric::NumericValue;
use ww_si::{Ampere, Coulomb, Fixed, Joule, Point, Prefix, Second, Volt};

/// `reading` is not marked changed more often than the ADC updates it; `totals` change all the time, so they are
/// marked this often while observed.
const TOTALS_PERIOD: Duration = Duration::from_secs(1);
/// Die temperature moves slowly: a change of this much (0.01 °C) counts.
const TEMPERATURE_DEADBAND_CDEG: i32 = 50;
/// How long a read waits for the first ADC update after boot or a channel set switch.
const FIRST_READING_WAIT: Duration = Duration::from_millis(100);

/// `meter.deadband` in mV and mA: what counts as a change of `reading`, read by the ADC task ([MeterMarks]).
static DEADBAND_MV: AtomicU32 = AtomicU32::new(0);
static DEADBAND_MA: AtomicU32 = AtomicU32::new(0);

/// Starts with `deadband` (`device.settings.meter_deadband`), the default when it isn't a valid one.
pub(super) fn init_deadband(deadband: &MeterDeadband) {
    let (mv, ma) = deadband_of(deadband)
        .or_else(|| deadband_of(&crate::settings::default_deadband()))
        .unwrap_or((0, 0));
    set_deadband(mv, ma);
}

pub(super) fn set_deadband(mv: u32, ma: u32) {
    DEADBAND_MV.store(mv, Ordering::Relaxed);
    DEADBAND_MA.store(ma, Ordering::Relaxed);
}

/// What was last announced to `OnChange` observers of `meter`, kept by the ADC task: each update that moved beyond
/// the deadband marks `reading` changed through the observe signal (SRV-25), which wakes the server task, so an idle
/// DUT costs no wake and no link. `totals` are marked every [`TOTALS_PERIOD`].
pub struct MeterMarks {
    marked_mv: i32,
    marked_ma: i32,
    marked_cdeg: i32,
    marked_totals_at: Instant,
    updated_at: Option<Instant>,
}

impl MeterMarks {
    pub const fn new() -> Self {
        MeterMarks {
            marked_mv: 0,
            marked_ma: 0,
            marked_cdeg: 0,
            marked_totals_at: Instant::MIN,
            updated_at: None,
        }
    }

    /// The ADC task's new readings `r`, taken at `now`. The time since the ones before, `None` for the first.
    pub fn update(&mut self, r: &Readings, now: Instant) -> Option<Duration> {
        let signal = &super::OBSERVE;
        let mv = r.input_voltage_mv as i32;
        let ma = r.input_current_ma as i32;
        if (mv - self.marked_mv).unsigned_abs() >= DEADBAND_MV.load(Ordering::Relaxed).max(1)
            || (ma - self.marked_ma).unsigned_abs() >= DEADBAND_MA.load(Ordering::Relaxed).max(1)
        {
            self.marked_mv = mv;
            self.marked_ma = ma;
            signal.mark_changed_meter_reading();
        }
        let cdeg = r.temp_cdeg as i32;
        if (cdeg - self.marked_cdeg).abs() >= TEMPERATURE_DEADBAND_CDEG {
            self.marked_cdeg = cdeg;
            signal.mark_changed_meter_temperature();
        }
        if now.duration_since(self.marked_totals_at) >= TOTALS_PERIOD {
            self.marked_totals_at = now;
            signal.mark_changed_meter_totals();
        }
        let last = self.updated_at.replace(now)?;
        Some(now.duration_since(last))
    }
}

/// The latest ADC update, waiting for the first one after boot or a change of the inputs.
pub(super) async fn readings() -> Option<Readings> {
    let deadline = Instant::now() + FIRST_READING_WAIT;
    loop {
        if let Some(r) = adc::latest() {
            return Some(r);
        }
        if Instant::now() >= deadline {
            return None;
        }
        Timer::after(Duration::from_millis(2)).await;
    }
}

/// A value of any integer encoding in units of `prefix`, `None` for what an integer can't hold.
fn to_prefixed(value: &NumericValue, from: Prefix, to: Prefix) -> Option<i32> {
    let v = i32::try_from(value.to_i128()?).ok()?;
    // a binary or full-scale prefix is no power of ten: not a meter unit
    let (from, to) = (from.pow10()?, to.pow10()?);
    let mut v = v;
    for _ in 0..(from - to).max(0) {
        v = v.checked_mul(10)?;
    }
    for _ in 0..(to - from).max(0) {
        v /= 10;
    }
    Some(v)
}

/// A `meter.window` in µs, `None` outside of what the ADC can average (see FEATURES.md FW-3).
pub(super) fn window_us_of(window: &Second) -> Option<u32> {
    to_prefixed(&window.value, window.prefix, Prefix::Micro)
        .filter(|us| *us >= adc::WINDOW_MIN_US as i32 && *us <= adc::WINDOW_MAX_US as i32)
        .map(|us| us as u32)
}

/// A `meter.deadband` in mV and mA, `None` unless both are non-negative integers there.
pub(super) fn deadband_of(deadband: &MeterDeadband) -> Option<(u32, u32)> {
    let mv = to_prefixed(
        &deadband.voltage.value,
        deadband.voltage.prefix,
        Prefix::Milli,
    )?;
    let ma = to_prefixed(
        &deadband.current.value,
        deadband.current.prefix,
        Prefix::Milli,
    )?;
    (mv >= 0 && ma >= 0).then_some((mv as u32, ma as u32))
}

/// The error of a `meter.window` outside what the ADC can average.
pub(super) fn window_error() -> MeterError {
    MeterError::WindowRange {
        min: ww_si::Micros::new(adc::WINDOW_MIN_US),
        max: ww_si::Micros::new(adc::WINDOW_MAX_US),
    }
}

impl ServerState {
    // portwright_api::PowerMeter at meter

    pub(super) async fn get_meter_reading(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<MeterReading, CommonError<'_, Cause>> {
        let Some(r) = readings().await else {
            return GetError(CommonError::Timeout);
        };
        Value(reading_of(&r))
    }

    pub(super) async fn get_meter_temperature(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<DieTemperature, CommonError<'_, Cause>> {
        let Some(r) = readings().await else {
            return GetError(CommonError::Timeout);
        };
        Value(temperature_of(&r))
    }

    pub(super) fn get_meter_totals(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<MeterTotals, CommonError<'_, Cause>> {
        Value(totals_of(&adc::totals()))
    }

    // --8<-- [start:reset_totals]
    pub(super) fn meter_reset_totals(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<()> {
        adc::reset_totals();
        crate::ww::OBSERVE.mark_changed_meter_totals();
        Ready(())
    }
    // --8<-- [end:reset_totals]

    pub(super) fn set_meter_window(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: Second,
    ) -> SetResult<wire_weaver::Error<'_, MeterError, Cause>> {
        let Some(us) = window_us_of(&value) else {
            return SetError(window_error().into());
        };
        adc::set_window_us(us);
        Set
    }

    pub(super) fn get_meter_window(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<Second, wire_weaver::Error<'_, MeterError, Cause>> {
        Value(Second::micro(adc::window_us() as i32))
    }

    pub(super) fn set_meter_deadband(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: MeterDeadband,
    ) -> SetResult<wire_weaver::Error<'_, MeterError, Cause>> {
        let Some((mv, ma)) = deadband_of(&value) else {
            return SetError(MeterError::DeadbandInvalid.into());
        };
        set_deadband(mv, ma);
        Set
    }

    pub(super) fn get_meter_deadband(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<MeterDeadband, wire_weaver::Error<'_, MeterError, Cause>> {
        Value(MeterDeadband {
            voltage: Volt::milli(DEADBAND_MV.load(Ordering::Relaxed) as i32),
            current: Ampere::milli(DEADBAND_MA.load(Ordering::Relaxed) as i32),
        })
    }

    pub(super) fn get_meter_calibration(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<MeterCalibration, CommonError<'_, Cause>> {
        Value(Calibration::to_api(adc::calibration()))
    }

    pub(super) async fn meter_store_calibration(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        calibration: MeterCalibration,
        replace: bool,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, MeterError, Cause>>> {
        // the store, not what the readings use: they are nominal also with a record that is not usable
        let has_record = crate::settings::has_calibration_record(self.store).await;
        let new = match calibration::to_store(has_record, &calibration, replace) {
            Ok(new) => new,
            Err(e) => {
                cnt!(meter_calibration_refused: u32);
                return Ready(Err(e.into()));
            }
        };
        if let Err(code) = crate::settings::store_calibration(self.store, new).await {
            return Ready(Err(wire_weaver::Error::Common(CommonError::Fault { code })));
        }
        self.settings_maintain = true;
        if has_record {
            cnt!(meter_calibration_replaced: u32);
            info!("meter: calibration replaced, was {}", adc::calibration());
        }
        info!("meter: calibration stored, {}", new);
        adc::set_calibration(new);
        Ready(Ok(()))
    }

    pub(super) async fn get_meter_vbus_plug(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<Volt, CommonError<'_, Cause>> {
        let Some(r) = readings().await else {
            return GetError(CommonError::Timeout);
        };
        Value(Volt::milli(r.vbus_plug_mv as i32))
    }
}

fn reading_of(r: &Readings) -> MeterReading {
    reading_from(r.input_voltage_mv as i32, r.input_current_ma as i32)
}

fn reading_from(mv: i32, ma: i32) -> MeterReading {
    MeterReading {
        vbus_in: Volt::milli(mv),
        current: Ampere::milli(ma),
    }
}

fn temperature_of(r: &Readings) -> DieTemperature {
    // 0.01 °C -> thousandths of a degree above 0 °C
    Point::new(Fixed::new(r.temp_cdeg as i32 * 10))
}

fn totals_of(t: &adc::Totals) -> MeterTotals {
    let now_ms = Instant::now().as_millis() as u32;
    MeterTotals {
        charge: Coulomb::milli(t.charge_mc),
        energy: Joule::milli(t.energy_mj),
        peak_current: Ampere::milli(t.peak_ma as i32),
        since: Second::milli(now_ms.wrapping_sub(t.since_ms) as i32),
    }
}

/// Feeds `meter.reading` samples (API-39) from the ADC task: rows into the observe cells `poll_properties` reads
/// (`METER_SAMPLES` in `ww/mod.rs`). With the host's `every` 0 each ADC sequence is a row; with an `every`, the
/// cells' gate takes one row per interval and each row is the mean of every sequence since the row before (API-71,
/// `portwright_board::meter`).
/// Without the feature `meter-samples` there are no cells: never taken, so no host is ever sampling.
pub struct MeterSamples {
    #[cfg(feature = "meter-samples")]
    clients: [ClientSamples; super::CLIENTS],
}

/// One client's cells and the mean of its interval between samples.
#[cfg(feature = "meter-samples")]
struct ClientSamples {
    writer: super::server_impl::RootMeterWriter<'static, { super::METER_SAMPLES_RING }>,
    mean: portwright_board::meter::IntervalMean,
}

impl MeterSamples {
    /// The one writer of the cells, `None` once taken.
    #[cfg(not(feature = "meter-samples"))]
    pub fn take() -> Option<Self> {
        None
    }

    /// The one writer of the cells, `None` once taken.
    #[cfg(feature = "meter-samples")]
    pub fn take() -> Option<Self> {
        let clients = super::METER_SAMPLES.each_ref().map(|cells| {
            cells.writer().map(|w| ClientSamples {
                writer: w.with_wake(super::OBSERVE.as_wake()),
                mean: portwright_board::meter::IntervalMean::new(),
            })
        });
        clients.iter().all(Option::is_some).then(|| MeterSamples {
            clients: clients.map(|c| defmt::unwrap!(c)),
        })
    }

    /// Whether a host observes `meter.reading` in `Samples` mode: without one, rows aren't worth computing, and the
    /// mean of an interval left open starts over.
    pub fn is_sampling(&mut self) -> bool {
        #[cfg(feature = "meter-samples")]
        {
            let mut any = false;
            for c in &mut self.clients {
                if c.writer.is_sampling() {
                    any = true;
                } else {
                    c.mean.clear();
                }
            }
            any
        }
        #[cfg(not(feature = "meter-samples"))]
        false
    }

    /// One sequence's VBUS_IN and current, taken at `t_us` (the device's µs clock, wrapping).
    #[cfg_attr(
        not(feature = "meter-samples"),
        expect(unused_variables, reason = "no cells to write without the feature")
    )]
    pub fn push(&mut self, t_us: u32, mv: i32, ma: i32) {
        #[cfg(feature = "meter-samples")]
        for c in self.clients.iter_mut().filter(|c| c.writer.is_sampling()) {
            let (mv, ma) = c.mean.add(mv, ma);
            c.writer.reading(reading_from(mv, ma));
            if c.writer.commit(Second::micro(t_us)) {
                c.mean.clear();
            }
        }
    }
}
