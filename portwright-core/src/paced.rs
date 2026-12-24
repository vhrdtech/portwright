//! Receivers of observed levels and device streams. On a dongle they wait as wire_weaver_client's do; on a mock
//! (`mock`) a receiver with nothing queued moves the scene clock on to the next event (CORE-20), so the scene moves
//! only as the host takes readings, log lines and PD records, and the same requests give the same transcript on any
//! load.

use std::ops::Deref;

use wire_weaver::shrink_wrap::DeserializeShrinkWrapOwned;
use wire_weaver_client::observe::{LevelUpdate, ObserveEvent, Observed};
use wire_weaver_client::{ItemTime, PositionedStream, StreamError, StreamEvent};

use crate::client::PortwrightClient;

/// A receiver of events: an observer or a stream.
pub trait Receive {
    /// What one receive answers.
    type Event;

    /// The next event, waiting for it.
    fn recv_event(&mut self) -> impl Future<Output = Result<Self::Event, StreamError>> + Send;
}

impl<U, T> Receive for wire_weaver_client::observe::Observer<U, T>
where
    U: LevelUpdate + Send + Sync,
    T: Send + Sync + 'static,
    wire_weaver_client::observe::Observer<U, T>: Send,
{
    type Event = ObserveEvent<T>;

    fn recv_event(&mut self) -> impl Future<Output = Result<ObserveEvent<T>, StreamError>> + Send {
        wire_weaver_client::observe::Observer::recv_event(self)
    }
}

impl<T, Tf> Receive for PositionedStream<T, Tf>
where
    T: DeserializeShrinkWrapOwned + Send + Sync,
    Tf: ItemTime + Send + Sync,
    PositionedStream<T, Tf>: Send,
{
    type Event = StreamEvent<T, Tf>;

    fn recv_event(
        &mut self,
    ) -> impl Future<Output = Result<StreamEvent<T, Tf>, StreamError>> + Send {
        PositionedStream::recv_event(self)
    }
}

/// A receiver that paces a mock's scene clock. It derefs to the wire_weaver_client receiver it wraps, shared only:
/// every receive goes through it.
pub struct Paced<R> {
    inner: R,
    #[cfg(feature = "mock")]
    pace: Option<Pace>,
}

impl<R: Receive> Paced<R> {
    /// Wraps `inner`, a receiver opened through `c`.
    pub(crate) fn new(inner: R, c: &PortwrightClient) -> Self {
        #[cfg(not(feature = "mock"))]
        let _ = c;
        Paced {
            inner,
            #[cfg(feature = "mock")]
            pace: c.pace.clone(),
        }
    }

    /// The next event, waiting for it. Cancel-safe, as wire_weaver_client's.
    pub async fn recv_event(&mut self) -> Result<R::Event, StreamError> {
        #[cfg(feature = "mock")]
        if let Some(pace) = &self.pace
            && let Some(event) = pace.next(&mut self.inner).await
        {
            return event;
        }
        self.inner.recv_event().await
    }

    pub(crate) fn inner_mut(&mut self) -> &mut R {
        &mut self.inner
    }

    /// The wire_weaver_client receiver, which no longer paces a mock.
    pub fn into_inner(self) -> R {
        self.inner
    }
}

impl<R> Deref for Paced<R> {
    type Target = R;

    fn deref(&self) -> &R {
        &self.inner
    }
}

impl<T, Tf> Paced<PositionedStream<T, Tf>>
where
    T: DeserializeShrinkWrapOwned + Send + Sync,
    Tf: ItemTime + Send + Sync,
{
    /// The next event if one is queued on the host, without waiting and without moving a mock's clock.
    pub fn try_recv_event(&mut self) -> Result<Option<StreamEvent<T, Tf>>, StreamError> {
        self.inner.try_recv_event()
    }
}

impl<U, T> Paced<wire_weaver_client::observe::Observer<U, T>>
where
    wire_weaver_client::observe::Observer<U, T>: Receive<Event = ObserveEvent<T>>,
    U: LevelUpdate,
{
    /// The next update, skipping the other events.
    pub async fn recv(&mut self) -> Result<Observed<T>, StreamError> {
        loop {
            if let ObserveEvent::Update(u) = self.recv_event().await? {
                return Ok(u);
            }
        }
    }
}

/// The link to a mock's clock, and the client for the round trips that flush its events into the receivers.
#[cfg(feature = "mock")]
#[derive(Clone)]
pub(crate) struct Pace {
    client: std::sync::Arc<PortwrightClient>,
    mock: crate::mock::pace::Pacer,
}

#[cfg(feature = "mock")]
impl Pace {
    /// The pace of the mock running under `path`, `None` when none does.
    pub(crate) fn of(path: &str, cmd: &wire_weaver_client::Commander) -> Option<Pace> {
        Some(Pace {
            client: std::sync::Arc::new(PortwrightClient::from_cmd(cmd.clone())),
            mock: crate::mock::pacer(path)?,
        })
    }

    /// Takes the next event from `inner`, moving the clock while none is queued or on its way. `None` when nothing
    /// can come without a request, or the link failed: the caller then waits on `inner` as on a dongle.
    async fn next<R: Receive>(&self, inner: &mut R) -> Option<Result<R::Event, StreamError>> {
        loop {
            if let Some(event) = ready_now(inner.recv_event()) {
                return Some(event);
            }
            let seen = self.mock.sent();
            // the reply comes after every event sent before it, and the client queues those first
            self.client.device().read_variant().read().await.ok()?;
            if let Some(event) = ready_now(inner.recv_event()) {
                return Some(event);
            }
            match self.mock.ask(seen).await? {
                crate::mock::pace::Asked::Sent | crate::mock::pace::Asked::Raced => {}
                crate::mock::pace::Asked::Nothing => return None,
            }
        }
    }
}

/// `f`'s output if it is ready at its first poll. `f` is dropped otherwise: only for cancel-safe futures.
#[cfg(feature = "mock")]
fn ready_now<F: Future>(f: F) -> Option<F::Output> {
    let mut f = std::pin::pin!(f);
    let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
    match f.as_mut().poll(&mut cx) {
        std::task::Poll::Ready(out) => Some(out),
        std::task::Poll::Pending => None,
    }
}
