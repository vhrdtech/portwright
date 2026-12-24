//! The edges on GPIO pins with their device time (`gpio[].pin[].event`, API-15): `pw gpio watch` and Python's
//! `pin.events()`. One [PinWatch] has the streams of all its pins, so its events come in the order of the edges.

use std::future::poll_fn;
use std::task::Poll;
use std::time::Instant;

use wire_weaver_client::{CallError, PositionedStream, StreamError, StreamEvent};
use ww_gpio::{IoPinEnabledEventsOwned, IoPinEvent};

use crate::device_time::DeviceClock;
use crate::levels::Side;
use crate::paced::{Paced, Receive};
use crate::{Dongle, Error, names};

/// Which edges a watch reports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edges {
    Rising,
    Falling,
    #[default]
    Both,
}

/// A pin of a bank, by its index there.
pub type PinAt = (Side, u32);

/// What happened on a watched pin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PinChange {
    /// The level changed. `t_s` is the dongle's time in s as [DeviceClock] counts it, `None` when it
    /// sends none.
    Edge { is_rising: bool, t_s: Option<f64> },
    /// At least this many edges before the next one did not arrive: they came faster than the dongle takes them.
    Lost(u64),
    /// No more edges from this pin: it left the bank (analog mode, another function, `release_io`), or it is on the
    /// plug and VIO went off.
    Ended,
}

/// A [PinChange] and its pin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PinEvent {
    pub pin: PinAt,
    pub change: PinChange,
}

/// The stream of one pin.
struct Watched {
    pin: PinAt,
    stream: PositionedStream<IoPinEvent>,
    /// Came while the watch waited, not looked at yet.
    arrived: Option<StreamEvent<IoPinEvent>>,
    /// Taken from the stream and not given to the caller yet.
    next: Option<PinChange>,
    is_over: bool,
}

impl Watched {
    /// Keeps what `event`, taken at `taken_at`, says. A lost link is an error of the whole watch.
    fn keep(
        &mut self,
        event: StreamEvent<IoPinEvent>,
        clock: &mut DeviceClock,
        taken_at: Instant,
    ) -> Result<(), StreamError> {
        self.next = match event {
            StreamEvent::Item { t, value, .. } => match value {
                IoPinEvent::RisingEdge | IoPinEvent::FallingEdge => Some(PinChange::Edge {
                    is_rising: matches!(value, IoPinEvent::RisingEdge),
                    t_s: t.and_then(|t| clock.time_s_at(&t, taken_at)),
                }),
                // never asked for
                _ => None,
            },
            StreamEvent::Gap { units, .. } => Some(PinChange::Lost(units)),
            StreamEvent::Closed => Some(PinChange::Ended),
            StreamEvent::Disconnected => return Err(StreamError::Closed),
            _ => None,
        };
        self.is_over |= self.next == Some(PinChange::Ended);
        Ok(())
    }

    /// Takes the next change that is on this host already.
    fn fill(&mut self, clock: &mut DeviceClock, taken_at: Instant) -> Result<(), StreamError> {
        while self.next.is_none() && !self.is_over {
            let event = match self.arrived.take() {
                Some(event) => event,
                None => match self.stream.try_recv_event()? {
                    Some(event) => event,
                    None => break,
                },
            };
            self.keep(event, clock, taken_at)?;
        }
        Ok(())
    }

    /// Waits for the stream and leaves what it gives to [Self::fill].
    async fn wait(&mut self) -> Result<(), StreamError> {
        self.arrived = Some(self.stream.recv_event().await?);
        Ok(())
    }

    /// Changes without a time go first: a loss is from before the edge that follows it.
    fn time_s(&self) -> Option<f64> {
        match self.next? {
            PinChange::Edge { t_s, .. } => Some(t_s.unwrap_or(0.0)),
            PinChange::Lost(_) => Some(0.0),
            PinChange::Ended => Some(f64::INFINITY),
        }
    }
}

/// Edges of several pins, see [Dongle::watch_pins].
pub struct Watching {
    pins: Vec<Watched>,
    /// One for all pins: their streams count the turns of the 32-bit times each on its own.
    clock: DeviceClock,
}

/// The receiver of [Dongle::watch_pins]. Its error is a link that went down, or a watch whose pins have all ended.
/// Edges left in it for more than 35 min get a wrong time, see [DeviceClock]; waiting for one can take any time.
pub type PinWatch = Paced<Watching>;

impl Watching {
    /// The earliest change that is on this host already, taken at `taken_at`.
    fn take_queued(&mut self, taken_at: Instant) -> Result<Option<PinEvent>, StreamError> {
        for watched in &mut self.pins {
            watched.fill(&mut self.clock, taken_at)?;
        }
        let with_time = self
            .pins
            .iter_mut()
            .filter_map(|w| Some((w.time_s()?, w)))
            .min_by(|(a, _), (b, _)| a.total_cmp(b));
        Ok(with_time.and_then(|(_, w)| {
            Some(PinEvent {
                pin: w.pin,
                change: w.next.take()?,
            })
        }))
    }
}

impl Receive for Watching {
    type Event = PinEvent;

    /// Cancel-safe: what a stream gave is kept in it.
    async fn recv_event(&mut self) -> Result<PinEvent, StreamError> {
        loop {
            if let Some(event) = self.take_queued(Instant::now())? {
                return Ok(event);
            }
            let mut waits: Vec<_> = self
                .pins
                .iter_mut()
                .filter(|w| !w.is_over)
                .map(|w| Box::pin(w.wait()))
                .collect();
            if waits.is_empty() {
                return Err(StreamError::Closed);
            }
            poll_fn(|cx| {
                let mut polled = waits.iter_mut().map(|w| w.as_mut().poll(cx));
                polled.find(Poll::is_ready).unwrap_or(Poll::Pending)
            })
            .await?;
        }
    }
}

impl Paced<Watching> {
    /// The next change if one is on this host already, without waiting.
    pub fn try_recv_event(&mut self) -> Result<Option<PinEvent>, StreamError> {
        self.inner_mut().take_queued(Instant::now())
    }
}

impl Dongle {
    /// The edges on `pins` from now on. A pin gives them in every mode but analog, an output its own ones. A pin of
    /// another function, one in analog mode or a plug pin without VIO is refused, and then none is watched.
    pub async fn watch_pins(&self, pins: &[PinAt], edges: Edges) -> crate::Result<PinWatch> {
        let clock = self.device().clock().await?;
        let mut watched: Vec<Watched> = Vec::with_capacity(pins.len());
        for &pin in pins {
            if watched.iter().any(|w| w.pin == pin) {
                continue;
            }
            let (side, index) = pin;
            let enabled = IoPinEnabledEventsOwned {
                rising: edges != Edges::Falling,
                falling: edges != Edges::Rising,
                custom: Vec::new(),
            };
            let call = self.gpio(side).raw().pin(index).event(enabled).call().await;
            let item = format!("{} Pin::event", names::gpio_pin(pin));
            let opened = call.map_err(|e| Error::client(&item, e))?;
            let ((), stream) = opened.map_err(|e| Error::call(&item, CallError::Device(e)))?;
            watched.push(Watched {
                pin,
                stream,
                arrived: None,
                next: None,
                is_over: false,
            });
        }
        let pins = watched;
        Ok(Paced::new(Watching { pins, clock }, &self.client))
    }
}

#[cfg(all(test, feature = "mock"))]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::mock::{Bank, MockDevice, MockDeviceExt as _, MockState};

    /// The host's clock is moved by hand here, as the mock's is: both pins are quiet for 40 min, longer than half a
    /// turn of the 32-bit clock, and H1 for 80 min, longer than a whole one.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn quiet_pins_keep_the_full_time() {
        const QUIET: Duration = Duration::from_secs(40 * 60);
        let mut state = MockState::default();
        state.set_uptime(Duration::from_secs(5 * 60 * 60));
        let mock = MockDevice::start_with("core/pin-watch-quiet", state);
        let dongle = mock.open().await.unwrap();
        let pins = [(Side::Header, 0), (Side::Header, 1)];
        for (side, pin) in pins {
            let mode = ww_gpio::Mode::Input;
            dongle.gpio(side).set_mode(pin, mode, None).await.unwrap();
        }
        let start_s = dongle.device().now().await.unwrap().to_f64();
        let mut watch = dongle.watch_pins(&pins, Edges::Both).await.unwrap();
        let opened_at = Instant::now();
        mock.with(|s| {
            let quiet_us = QUIET.as_micros() as u64;
            s.play_pin(Bank::Header, 0, true, &[quiet_us, 2 * quiet_us]);
            s.play_pin(Bank::Header, 1, true, &[2 * quiet_us]);
        })
        .await;
        let pacer = crate::mock::pacer(mock.path()).expect("the mock runs");
        for (quiet, driven) in [(QUIET, &pins[..1]), (2 * QUIET, &pins[..])] {
            pacer.ask(pacer.sent()).await.expect("the mock runs");
            // the answer comes after the edges
            dongle.device().now().await.unwrap();
            for &at in driven {
                let event = watch.inner_mut().take_queued(opened_at + quiet).unwrap();
                let Some(PinEvent {
                    pin,
                    change: PinChange::Edge { t_s: Some(t_s), .. },
                }) = event
                else {
                    panic!("an edge with its time is on this host, not {event:?}");
                };
                assert_eq!(pin, at);
                let late_s = t_s - start_s - quiet.as_secs_f64();
                assert!((0.0..1.0).contains(&late_s), "{pin:?}: {late_s} s off");
            }
        }
    }
}
