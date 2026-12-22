//! The readings of an observed meter one at a time ([MeterReadings]), and a recording of a span ([Meter::record]).
//! An update carries one reading or a batch of samples; both come out alike, each with its device time.

use std::collections::VecDeque;
use std::time::Duration;

use portwright_api::MeterReading;
use ww_si::Second;

use crate::client::observe::{ObserveEvent, Observed, Observer, PowerMeterUpdate};
use crate::levels::Meter;
use crate::{Error, Result};

/// How old a batch of a recording's readings may get before the dongle sends it.
const RECORD_BATCH_AGE: Duration = Duration::from_millis(50);

/// A meter reading at its device time.
#[derive(Clone, Debug, PartialEq)]
pub struct TimedReading {
    pub reading: MeterReading,
    /// Device time, s; `None` when the update carried no time.
    pub t_s: Option<f64>,
}

/// What [MeterReadings::next_event] answers.
enum Next {
    Reading(TimedReading),
    /// The link went down. It comes back by itself; readings of the time between are not sent later.
    LinkDown,
}

/// The readings of an observed meter, one at a time.
pub struct MeterReadings {
    observer: Observer<PowerMeterUpdate>,
    /// Readings of a batch not handed out yet.
    pending: VecDeque<TimedReading>,
}

impl MeterReadings {
    /// The readings `observer` receives, as [Meter::observe] or [Meter::observe_samples] opened it.
    pub fn new(observer: Observer<PowerMeterUpdate>) -> Self {
        MeterReadings {
            observer,
            pending: VecDeque::new(),
        }
    }

    /// The next reading, waiting for it, also through a lost link. Cancel-safe: a dropped wait loses no reading.
    pub async fn next(&mut self) -> Result<TimedReading> {
        loop {
            if let Next::Reading(reading) = self.next_event().await? {
                return Ok(reading);
            }
        }
    }

    async fn next_event(&mut self) -> Result<Next> {
        loop {
            if let Some(reading) = self.pending.pop_front() {
                return Ok(Next::Reading(reading));
            }
            match self.observer.recv_event().await {
                Ok(ObserveEvent::Update(u)) => self.queue(u)?,
                Ok(ObserveEvent::Disconnected) => return Ok(Next::LinkDown),
                Ok(_) => {}
                Err(e) => return Err(Error::Link(format!("PowerMeter::observe: {e}"))),
            }
        }
    }

    fn queue(&mut self, update: Observed<PowerMeterUpdate>) -> Result<()> {
        let Some(batch) = update.value.reading else {
            return Ok(());
        };
        let rows = batch
            .into_samples(update.t, update.sample_times.as_deref())
            .map_err(|e| Error::Link(format!("meter samples: {e}")))?;
        self.pending
            .extend(rows.into_iter().map(|(reading, t)| TimedReading {
                reading,
                t_s: t.as_ref().map(Second::to_f64),
            }));
        Ok(())
    }
}

/// One row of a [Meter::record].
#[derive(Clone, Debug, PartialEq)]
pub struct RecordedReading {
    /// Device time since the first row, s.
    pub time_s: f64,
    pub reading: MeterReading,
}

impl Meter<'_> {
    /// Records `span` of device time: one reading per `every`, each the mean since the one before, or with `every`
    /// zero every sample (~1.4 kHz). The first row is at 0 s, the last before `span`. A link that goes down, or a
    /// dongle that restarts, ends the recording with an error: its clock no longer fits the rows before. Needs a
    /// firmware with `meter-samples`, as [Meter::observe_samples_every].
    pub async fn record(&self, span: Duration, every: Duration) -> Result<Vec<RecordedReading>> {
        let observer = self.observe_samples_every(every, RECORD_BATCH_AGE).await?;
        let mut readings = MeterReadings::new(observer);
        let mut rows = Vec::new();
        let mut first = None;
        let mut last = 0.0;
        loop {
            let Next::Reading(TimedReading { reading, t_s }) = readings.next_event().await? else {
                return Err(Error::Link(format!(
                    "the link went down {last:.1} s into the meter recording"
                )));
            };
            let t_s = t_s.ok_or_else(|| {
                Error::Link("the dongle sends meter samples without their times".to_owned())
            })?;
            let time_s = t_s - *first.get_or_insert(t_s);
            if time_s < last {
                return Err(Error::Link(format!(
                    "the dongle's clock went back {last:.1} s into the meter recording: did it restart?"
                )));
            }
            if time_s >= span.as_secs_f64() {
                return Ok(rows);
            }
            last = time_s;
            rows.push(RecordedReading { time_s, reading });
        }
    }
}
