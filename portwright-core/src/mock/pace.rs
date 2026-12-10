//! The scene clock in lockstep with the host (CORE-20): the clock moves only when a host waits for an event and none
//! is on its way, by as much as it takes for the next one to go out. What a host sees then depends only on the
//! requests it sends and the events it takes, never on how fast it runs.
//!
//! The host side ([crate::paced]) asks only after a round trip, so every event sent before is in its queues; an ask
//! carries the count of events sent before that round trip, and the mock answers [Asked::Raced] instead of stepping
//! when more went out since.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::{mpsc, oneshot};
use wire_weaver::prelude::*;
use wire_weaver::{EventOut, SendError};

use super::scene::STEP_US;
use super::{MockServer, ObserveScratch};

/// Longest scene span one ask moves the clock while an observed property may still change in the scene: past it, the
/// host waits as on a device with nothing to send.
const ASK_SPAN_US_MAX: u64 = 60_000_000;

/// What an ask found.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub(crate) enum Asked {
    /// Events went out: the clock stopped at the first moment one was due.
    Sent,
    /// Events went out since the asker counted them: it looks at its queue again before the clock moves.
    Raced,
    /// Nothing comes without a request: the clock did not move past [ASK_SPAN_US_MAX].
    Nothing,
}

/// A host waits for an event: step the scene until one goes out, if none went out since `seen`.
pub(crate) struct Ask {
    pub(crate) seen: u64,
    pub(crate) done: oneshot::Sender<Asked>,
}

/// Events (not replies) the mock sent since it started.
#[derive(Clone, Debug, Default)]
pub(crate) struct SentCount(Arc<AtomicU64>);

impl SentCount {
    pub(crate) fn get(&self) -> u64 {
        self.0.load(Ordering::SeqCst)
    }
}

/// How the host side reaches a running mock's clock.
#[derive(Clone, Debug)]
pub(crate) struct Pacer {
    pub(crate) asks: mpsc::WeakUnboundedSender<Ask>,
    pub(crate) sent: SentCount,
}

impl Pacer {
    /// Events the mock sent so far.
    pub(crate) fn sent(&self) -> u64 {
        self.sent.get()
    }

    /// Asks for the next event, see [Ask]; `None` once the mock stopped.
    pub(crate) async fn ask(&self, seen: u64) -> Option<Asked> {
        let asks = self.asks.upgrade()?;
        let (done, asked) = oneshot::channel();
        asks.send(Ask { seen, done }).ok()?;
        asked.await.ok()
    }
}

/// Passes events on and counts them, storing the scene clock in [super::MockDevice::scene_sent_us] before each
/// goes out; replies pass uncounted.
pub(crate) struct Counting<'a, E> {
    pub(crate) inner: &'a mut E,
    pub(crate) count: &'a SentCount,
    /// An event went out through this one.
    pub(crate) sent: bool,
    pub(crate) sent_us: &'a AtomicU64,
    /// The scene clock now; `None` without a scene.
    pub(crate) scene_us: Option<u64>,
}

impl<E: EventOut> EventOut for Counting<'_, E> {
    async fn send_with<F>(&mut self, ser: F) -> core::result::Result<(), SendError>
    where
        F: FnOnce(&mut [u8]) -> core::result::Result<usize, ShrinkWrapError>,
    {
        self.sent = true;
        self.count.0.fetch_add(1, Ordering::SeqCst);
        if let Some(scene_us) = self.scene_us {
            self.sent_us.store(scene_us, Ordering::Release);
        }
        self.inner.send_with(ser).await
    }

    async fn send_reply_with<F>(
        &mut self,
        priority: Priority,
        ser: F,
    ) -> core::result::Result<(), SendError>
    where
        F: FnOnce(&mut [u8]) -> core::result::Result<usize, ShrinkWrapError>,
    {
        self.inner.send_reply_with(priority, ser).await
    }

    async fn send_reply_bytes(
        &mut self,
        priority: Priority,
        message: &[u8],
    ) -> core::result::Result<(), SendError> {
        self.inner.send_reply_bytes(priority, message).await
    }
}

impl MockServer {
    /// Answers an [Ask]: sends what is due now, else moves the clock on until something is, or until nothing can
    /// come without a request.
    pub(crate) async fn ask<E: EventOut>(
        &mut self,
        out: &mut Counting<'_, E>,
        observe_buf: &mut [u8],
        observe_scratch: &mut ObserveScratch,
    ) -> Asked {
        let start_us = self.clock_us;
        loop {
            let now_us = self.clock_us;
            out.scene_us = self.state.scene.as_ref().map(|scene| scene.now_us);
            self.send_due_log(out).await;
            self.send_due_pd(out).await;
            if self.observe.is_active() {
                _ = self
                    .poll_properties(out, (), now_us, observe_buf, observe_scratch)
                    .await;
            }
            if out.sent {
                return Asked::Sent;
            }
            let Some(step_us) = self.next_step_us() else {
                return Asked::Nothing;
            };
            if now_us - start_us >= ASK_SPAN_US_MAX {
                return Asked::Nothing;
            }
            let now_us = self.tick_by(step_us);
            if self.observe.is_active() {
                self.sample_meter(now_us);
            }
        }
    }

    /// How far the clock moves before the next look: `None` when nothing can come without a request. A host waiting
    /// for PD records only jumps to the next one.
    fn next_step_us(&mut self) -> Option<u64> {
        let scene = self.state.scene.is_some();
        let observed = self.observe.is_active()
            && (scene
                || self.observe.samplers().root_meter.is_sampling()
                || self.observe.next_wake(self.clock_us).is_some());
        let log = (self.plug_rx.is_attached() || self.plug_monitor.is_attached())
            && self
                .state
                .scene
                .as_ref()
                .is_some_and(|s| s.log_pending() || s.node_log_pending());
        if observed || log {
            return Some(STEP_US);
        }
        let next_us = self
            .pd_log
            .is_attached()
            .then(|| self.state.pd_next_us())
            .flatten()?;
        let now_us = self.state.scene.as_ref().map_or(0, |s| s.now_us);
        Some(next_us.saturating_sub(now_us).div_ceil(STEP_US).max(1) * STEP_US)
    }
}
