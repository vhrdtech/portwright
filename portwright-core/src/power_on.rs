//! Switching plug VBUS on and waiting until the guard has judged the load (CLI-87): a limit trips one ADC update or
//! more after the switch-on, so the state read right after it says `On` for a load that is about to be cut.

use std::time::Duration;

use portwright_api::{GuardTrip, VbusMode, VbusState};
use ww_si::{Ampere, Second};

use crate::client::observe::{Observer, PowerMeterUpdate};
use crate::levels::{Meter, Plug};
use crate::meter_readings::MeterReadings;
use crate::{Error, Result};

/// How long after the trip delay the state is read: five ADC updates of 15 ms. A trip comes one to two updates after
/// the delay, and the switch takes about 2 ms to turn on.
const JUDGED_AFTER: Duration = Duration::from_millis(75);
/// How old a batch of the readings may get before the dongle sends it.
const BATCH_AGE: Duration = Duration::from_millis(10);
/// How much longer than the span the readings may take to arrive.
const LATE: Duration = Duration::from_secs(2);

/// The shortest `plug.vbus_off_after` (`portwright_board::off_after::OFF_AFTER_MIN`).
pub const OFF_AFTER_MIN: Duration = Duration::from_secs(1);
/// The longest `plug.vbus_off_after` (`portwright_board::off_after::OFF_AFTER_MAX`).
pub const OFF_AFTER_MAX: Duration = Duration::from_secs(24 * 60 * 60);

/// Plug VBUS once the guard has judged the load.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub state: VbusState,
    /// The highest current read since the switch-on, when it was cut for its current or power. `None` when the
    /// readings did not catch it, as with a firmware without `meter-samples`.
    pub peak: Option<Ampere>,
}

impl Judged {
    /// A state nothing was read for.
    fn unread(state: VbusState) -> Self {
        Judged { state, peak: None }
    }
}

/// What [Plug::with_off_after] did.
#[derive(Clone, Debug, PartialEq)]
pub struct OffAfterSet<T> {
    /// The answer of the switch-on.
    pub answer: T,
    /// The time an earlier write had left, when no new one was asked for and it was ended.
    pub ended: Option<Duration>,
}

impl Plug<'_> {
    /// Sets `plug.vbus_off_after` to `off_after`, then runs `switch_on`: with a time, the plug is never on without a
    /// limit, and `None` ends a time set earlier. When the switch-on fails, the time from before is put back. A
    /// firmware before the property takes `None` and answers a time with [Error::Unimplemented], with nothing
    /// switched on.
    pub async fn with_off_after<T>(
        &self,
        off_after: Option<Duration>,
        switch_on: impl Future<Output = Result<T>>,
    ) -> Result<OffAfterSet<T>> {
        let before = match self.vbus_off_after().await {
            Err(e) if e.is_unimplemented() && off_after.is_none() => None,
            before => before?,
        };
        let is_changed = off_after.is_some() || before.is_some();
        if is_changed {
            self.set_vbus_off_after(off_after).await?;
        }
        match switch_on.await {
            Ok(answer) => Ok(OffAfterSet {
                answer,
                ended: before.filter(|_| off_after.is_none()),
            }),
            Err(e) => {
                if is_changed {
                    // shorter than the range when it was about to run out
                    let before = before.map(|left| left.max(OFF_AFTER_MIN));
                    // the switch-on's own error says more than a link that is gone by now
                    _ = self.set_vbus_off_after(before).await;
                }
                Err(e)
            }
        }
    }

    /// Sets `mode` and answers the state once the guard has judged the load: the mode's trip delay and about 100 ms
    /// later. A load that draws more only after that trips unseen, as [Plug::vbus] then tells.
    pub async fn switch_on(&self, mode: VbusMode) -> Result<Judged> {
        // opened before the switch-on: the inrush is over within milliseconds
        let readings = samples(&Meter::new(self.c)).await?;
        self.set_vbus_mode(mode.clone()).await?;
        self.judged(&mode, readings).await
    }

    /// [Plug::vbus_cycle], answered once the guard has judged the load after the on edge, as [Plug::switch_on].
    pub async fn cycle_judged(
        &self,
        off: Second,
        release_sbu: bool,
        after: Option<Second>,
    ) -> Result<Judged> {
        let state = self.vbus_cycle(off, release_sbu, after).await?;
        if state != VbusState::On {
            return Ok(Judged::unread(state));
        }
        // not opened before the cycle: the samples of up to 60 s would queue on the host
        let readings = samples(&Meter::new(self.c)).await?;
        let mode = self.vbus_mode().await?;
        self.judged(&mode, readings).await
    }

    async fn judged(
        &self,
        mode: &VbusMode,
        readings: Option<Observer<PowerMeterUpdate>>,
    ) -> Result<Judged> {
        let span = trip_delay(mode) + JUDGED_AFTER;
        let highest_a = match readings {
            Some(observer) => tokio::time::timeout(span + LATE, highest_current_a(observer, span))
                .await
                .map_err(|_| Error::Timeout("meter samples after the switch-on".to_owned()))??,
            None => {
                tokio::time::sleep(span).await;
                None
            }
        };
        let state = self.vbus().await?;
        Ok(Judged {
            state,
            peak: highest_a
                .filter(|a| explains(state, mode, *a))
                .map(portwright_api_host::vbus::milliamps),
        })
    }
}

/// Every reading of the meter, `None` from a firmware that does not send them.
async fn samples(meter: &Meter<'_>) -> Result<Option<Observer<PowerMeterUpdate>>> {
    match meter.observe_samples(BATCH_AGE).await {
        Ok(observer) => Ok(Some(observer)),
        Err(Error::Unimplemented { .. }) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Reads for `span` of device time and answers the highest current, A.
async fn highest_current_a(
    observer: Observer<PowerMeterUpdate>,
    span: Duration,
) -> Result<Option<f64>> {
    let mut readings = MeterReadings::new(observer);
    let mut first_s = None;
    let mut highest_a = None;
    loop {
        let row = readings.next().await?;
        let t_s = row.t_s.ok_or_else(|| {
            Error::Link("the dongle sends meter samples without their times".to_owned())
        })?;
        let current_a = row.reading.current.to_f64();
        highest_a = Some(highest_a.map_or(current_a, |a: f64| a.max(current_a)));
        if t_s - *first_s.get_or_insert(t_s) >= span.as_secs_f64() {
            return Ok(highest_a);
        }
    }
}

fn trip_delay(mode: &VbusMode) -> Duration {
    match mode {
        VbusMode::Auto { trip_delay, .. } => Duration::from_millis(trip_delay.value.into()),
        _ => Duration::ZERO,
    }
}

/// Whether a highest reading of `current_a` is the peak that ended in `state`. Readings that began after the cut, or
/// missed it, stay below the limit.
fn explains(state: VbusState, mode: &VbusMode, current_a: f64) -> bool {
    let VbusState::Tripped(reason) = state else {
        return false;
    };
    match reason {
        GuardTrip::OverCurrent | GuardTrip::HardwareOverCurrent => match mode {
            VbusMode::Auto { max_current, .. } => current_a > max_current.to_f64(),
            _ => current_a > 0.0,
        },
        GuardTrip::OverPower => current_a > 0.0,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_api_host::vbus::{auto, force_on};

    #[test]
    fn a_peak_is_told_only_for_a_trip_it_explains() {
        let over_current = VbusState::Tripped(GuardTrip::OverCurrent);
        let mode = auto(5.5, 0.3);
        assert!(explains(over_current, &mode, 0.62));
        assert!(!explains(over_current, &mode, 0.02), "read after the cut");
        assert!(!explains(VbusState::On, &mode, 0.62), "within the delay");
        let over_voltage = VbusState::Tripped(GuardTrip::OverVoltage);
        assert!(!explains(over_voltage, &mode, 0.62));
        let comparator = VbusState::Tripped(GuardTrip::HardwareOverCurrent);
        assert!(explains(comparator, &force_on(5.5), 4.8));
        assert!(!explains(comparator, &force_on(5.5), 0.0));
    }
}
