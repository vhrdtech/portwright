//! The edges on GPIO pins with their device time (`gpio[].pin[].event`, API-15): `pw gpio watch` and Python's
//! `pin.events()`. One [PinWatch] has the streams of all its pins, so its events come in the order of the edges.

use std::future::poll_fn;
use std::task::Poll;

use wire_weaver_client::{CallError, PositionedStream, StreamError, StreamEvent};
use ww_gpio::{IoPinEnabledEventsOwned, IoPinEvent};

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
    /// The level changed. `t_s` is the dongle's time in s since it started, `None` when it sends none.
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
    /// Taken from the stream and not given to the caller yet.
    next: Option<PinChange>,
    is_over: bool,
}

impl Watched {
    /// Keeps what `event` says. A lost link is an error of the whole watch.
    fn keep(&mut self, event: StreamEvent<IoPinEvent>) -> Result<(), StreamError> {
        self.next = match event {
            StreamEvent::Item { t, value, .. } => match value {
                IoPinEvent::RisingEdge | IoPinEvent::FallingEdge => Some(PinChange::Edge {
                    is_rising: matches!(value, IoPinEvent::RisingEdge),
                    t_s: t.map(|t| t.to_f64()),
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
    fn fill(&mut self) -> Result<(), StreamError> {
        while self.next.is_none()
            && !self.is_over
            && let Some(event) = self.stream.try_recv_event()?
        {
            self.keep(event)?;
        }
        Ok(())
    }

    /// Waits for the stream and keeps what it gives.
    async fn wait(&mut self) -> Result<(), StreamError> {
        let event = self.stream.recv_event().await?;
        self.keep(event)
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
}

/// The receiver of [Dongle::watch_pins]. Its error is a link that went down, or a watch whose pins have all ended.
pub type PinWatch = Paced<Watching>;

impl Watching {
    /// The earliest change that is on this host already.
    fn take_queued(&mut self) -> Result<Option<PinEvent>, StreamError> {
        for watched in &mut self.pins {
            watched.fill()?;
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
            if let Some(event) = self.take_queued()? {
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
        self.inner_mut().take_queued()
    }
}

impl Dongle {
    /// The edges on `pins` from now on. A pin gives them in every mode but analog, an output its own ones. A pin of
    /// another function, one in analog mode or a plug pin without VIO is refused, and then none is watched.
    pub async fn watch_pins(&self, pins: &[PinAt], edges: Edges) -> crate::Result<PinWatch> {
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
                next: None,
                is_over: false,
            });
        }
        Ok(Paced::new(Watching { pins: watched }, &self.client))
    }
}
