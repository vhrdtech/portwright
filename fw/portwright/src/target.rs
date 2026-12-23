//! The target's signal level on the plug's SBU lines (FW-109): `vio.detect` ([detect]), and the look `uart[0]` takes
//! before it drives ([at_vio]). What a reading means is `portwright_board::vio::target`, unit-tested on the host.
//!
//! The ADC reads the lines on the open-drain side of the SBU path (`src/sbu_path.rs`), which passes up to about VIO.
//! The path is on the plug UART's quiet route ([sbu_uart::quiet_route]): both translators receive, the pull-ups are
//! off. The first reading is against the MCU's pull-downs and tells which lines the target holds. Only those go
//! analog for the readings of their level, where the pulls are off (RM0444 Rev 6 p. 236, 7.3.13): the others would
//! float.

use core::cell::Cell;
use core::sync::atomic::{AtomicBool, Ordering};

use cnt::cnt;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Instant, Timer};
use portwright_api::{Cause, TargetState};
use portwright_board::pins::{Denied, Holder, MODE_ANALOG, PinWrite};
use portwright_board::sbu;
use portwright_board::vio::sequence::READING_MS;
use portwright_board::vio::target::{DETECT_VIO_MV, Lines, Progress, Steady, Target};
use wire_weaver::prelude::*;

use crate::adc::{self, ChannelSet};
use crate::{pins, sbu_path, sbu_uart, uart, vio, ww};

/// The longest a measurement takes, ms: two changes of the ADC's inputs and every reading of [Steady].
const MEASURE_MS: u32 = 300;
/// The functions on the header lines at VIO that a change of VIO would disturb. `uart[1]` stops instead.
const HEADER: [Holder; 5] = [
    Holder::HeaderSwd,
    Holder::HeaderI2c,
    Holder::HeaderGpioH1H2,
    Holder::HeaderGpioH3,
    Holder::HeaderCan,
];

/// The last measurement, `vio.target`.
static TARGET: Mutex<CriticalSectionRawMutex, Cell<Target>> =
    Mutex::new(Cell::new(Target::NOT_MEASURED));
/// A measurement runs: the ADC keeps the SBU lines although a function has them.
static MEASURING: AtomicBool = AtomicBool::new(false);

/// Whether the ADC samples the SBU lines for a measurement.
pub fn measuring() -> bool {
    MEASURING.load(Ordering::Relaxed)
}

/// The last measurement.
pub fn last() -> Target {
    TARGET.lock(Cell::get)
}

fn publish(target: Target) {
    defmt::info!("target level: {} mV of {}", target.level_mv, target.lines);
    let changed = TARGET.lock(|t| t.replace(target) != target);
    if changed {
        ww::OBSERVE.mark_changed_vio_target();
    }
}

/// Forgets the last measurement: a new session of `uart[0]` says nothing about the target before it measured.
pub fn forget() {
    publish(Target::NOT_MEASURED);
}

/// Ms since boot.
pub fn now_ms() -> u32 {
    Instant::now().as_millis() as u32 // wraps, only differences are used
}

/// The ADC on the SBU lines; it and the pull-downs go back when this is dropped.
struct Sensing {
    /// The channels before, or what `adc.read` asked for since.
    back: ChannelSet,
    start_ms: u32,
    /// The time of the last reading taken.
    seen_ms: u32,
}

impl Sensing {
    fn start() -> Self {
        MEASURING.store(true, Ordering::Relaxed);
        let back = adc::channels();
        adc::set_channels(ChannelSet::Full);
        let start_ms = now_ms();
        Self {
            back,
            start_ms,
            seen_ms: start_ms,
        }
    }

    /// `adc.read` may have asked for a smaller set, which the full one contains.
    fn keep(&mut self) {
        let set = adc::channels();
        if set != ChannelSet::Full {
            self.back = set;
            adc::set_channels(ChannelSet::Full);
        }
    }

    /// The next reading that began after `from_ms`, `None` when the ADC gives none in time.
    async fn reading(&mut self, from_ms: u32) -> Option<Lines> {
        loop {
            Timer::after_millis(2).await;
            self.keep();
            if now_ms().wrapping_sub(self.start_ms) >= MEASURE_MS {
                cnt!(target_level_no_reading: u32, warn);
                return None;
            }
            let Some((lines, t_ms)) = adc::latest().and_then(|r| Some((r.sbu_peak?, r.t_ms)))
            else {
                continue;
            };
            if t_ms != self.seen_ms && t_ms.wrapping_sub(from_ms) as i32 >= READING_MS as i32 {
                self.seen_ms = t_ms;
                return Some(lines);
            }
        }
    }
}

impl Drop for Sensing {
    fn drop(&mut self) {
        sbu_uart::pull_down();
        adc::set_channels(self.back);
        MEASURING.store(false, Ordering::Relaxed);
    }
}

/// Reads the lines the target holds until they are steady, `Err` with the last reading when they do not get there.
/// `None` without a reading of the ADC. The path is ready and on the quiet route with its pull-downs, which hold the
/// lines again on return.
async fn measure() -> Option<Result<Lines, Lines>> {
    let mut sensing = Sensing::start();
    let pulled = sensing.reading(sensing.start_ms).await?;
    let held = pulled.held();
    if held == [false; 2] {
        return Some(Ok(pulled));
    }
    for (line, held) in [sbu::SBU1, sbu::SBU2].into_iter().zip(held) {
        if held {
            let analog = PinWrite {
                output: None,
                open_drain: false,
                pull: 0,
                af: None,
                mode: MODE_ANALOG,
            };
            sbu_path::write_pin(line, analog);
        }
    }
    let from_ms = now_ms();
    let mut steady = Steady::new();
    loop {
        let lines = sensing.reading(from_ms).await?;
        match steady.add(lines) {
            Progress::More => {}
            Progress::Steady => return Some(Ok(lines)),
            Progress::Changing => return Some(Err(lines)),
        }
    }
}

/// What the target is for `uart[0]` with VIO at `vio_mv`, measured on the quiet route: at [TargetState::BelowVio] the
/// port must not drive. `None` when the path is not there or the ADC gives no reading: nothing is known then.
pub async fn at_vio(vio_mv: u16) -> Option<TargetState> {
    sbu_path::ready().await.ok()?;
    let target = measure().await.map(|lines| Target::at_vio(lines, vio_mv));
    publish(target.unwrap_or(Target::NOT_MEASURED));
    target.map(|t| t.state)
}

/// `vio.detect`: finds the target's level at VIO 3.3 V and leaves VIO at it; without a level VIO goes back.
///
/// It runs in the server task, so no request takes the header lines or changes VIO meanwhile, and holds the SBU lines
/// as the plug UART, so no debug probe session starts on them.
pub async fn detect() -> Result<Target, CommonError<'static, Cause>> {
    let holder = pins::sbu_holder().or_else(|| HEADER.into_iter().find(|h| pins::holds(*h)));
    if let Some(by) = holder {
        cnt!(target_detect_in_use: u32);
        return Err(ww::common_error(Denied::InUse(by)));
    }
    let before = match vio::level() {
        Err(CommonError::Busy) => return Err(CommonError::Busy),
        // off after a fault, or off
        Err(_) | Ok(0) => None,
        Ok(mv) => Some(mv),
    };
    pins::claim(Holder::SbuUart).map_err(ww::common_error)?;
    // H1 is on VIO as well: it does not send at 3.3 V
    uart::suspend().await;
    sbu_uart::quiet_route();
    let found = find().await;
    sbu_path::release(Holder::SbuUart);
    let is_found = matches!(&found, Ok(t) if t.state == TargetState::Found);
    if !is_found && vio::set(before).is_err() {
        cnt!(target_vio_not_restored: u32, warn);
    }
    if vio::settled().await.is_err() {
        cnt!(target_vio_not_settled: u32, warn);
    }
    uart::resume();
    if let Ok(target) = &found {
        publish(*target);
    }
    found
}

/// The measurement of [detect], on the quiet route. VIO stays where the last step put it.
async fn find() -> Result<Target, CommonError<'static, Cause>> {
    if vio::line_mv() != 0 {
        // the pull-ups are off before VIO goes up
        sbu_path::ready().await?;
    }
    bring_vio(DETECT_VIO_MV).await?;
    let target = measure()
        .await
        .map_or(Target::NOT_MEASURED, Target::measured);
    if let Some(level_mv) = target.level_mv {
        bring_vio(level_mv).await?;
    }
    Ok(target)
}

/// VIO at `mv` and the path ready with it.
async fn bring_vio(mv: u16) -> Result<(), CommonError<'static, Cause>> {
    if vio::line_mv() != mv {
        vio::set(Some(mv)).map_err(ww::expander_down)?;
        vio::settled().await?;
    }
    sbu_path::ready().await
}
