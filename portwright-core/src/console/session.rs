//! A UART kept open as a device's console (CORE-9): everything it receives is kept in a log, and waits for a line
//! test the log from where the last wait ended, so a line that came before the wait started is not missed. The
//! bindings' `Console` and the pytest plugin's `dut.console` use it.
//!
//! The console reads only when asked: [Console::expect] waits for bytes, [Console::drain] takes what is queued on
//! the host. Between them the received bytes wait in the client's stream queue (4 MiB by default), so a device that
//! talks for minutes without a read loses the oldest bytes, counted in [Console::lost].

use std::num::NonZeroUsize;

use wire_weaver_client::StreamEvent;

use super::expect::{ExpectOptions, ExpectOutcome, ExpectSummary, Expecter, receive_until};
use super::{RxErrors, UART_TX_MAX};
use crate::error::{Error, Result};
use crate::levels::UartPort;

/// How many received bytes a console keeps by default: the oldest go once there are more.
pub const LOG_MAX_BYTES_DEFAULT: NonZeroUsize =
    NonZeroUsize::new(1 << 20).expect("1 MiB is not zero");

/// An open UART with the log of what it received.
pub struct Console {
    port: UartPort,
    log: Vec<u8>,
    log_max_bytes: NonZeroUsize,
    /// Bytes taken off the front of `log` to keep it within `log_max_bytes`.
    dropped: u64,
    /// Where in `log` the next wait starts testing.
    cursor: usize,
    received: u64,
    lost: u64,
    errors: RxErrors,
    closed: bool,
}

impl Console {
    /// A console on `port` that keeps the last `log_max_bytes` it received.
    pub fn new(port: UartPort, log_max_bytes: NonZeroUsize) -> Self {
        Console {
            port,
            log: Vec::new(),
            log_max_bytes,
            dropped: 0,
            cursor: 0,
            received: 0,
            lost: 0,
            errors: RxErrors::default(),
            closed: false,
        }
    }

    /// Takes the bytes queued on the host into the log, without waiting.
    pub fn drain(&mut self) -> Result<()> {
        while !self.closed {
            let event = self
                .port
                .rx
                .try_recv_event()
                .map_err(|e| Error::Link(format!("uart rx: {e}")))?;
            match event {
                None => break,
                Some(StreamEvent::Item { value, .. }) => {
                    self.errors.add(value.flags.as_ref());
                    let bytes = value.bytes.into_inner();
                    self.received += bytes.len() as u64;
                    self.keep(&bytes);
                }
                Some(StreamEvent::Gap { units, .. }) => self.lost += units,
                Some(StreamEvent::Closed | StreamEvent::Disconnected) => self.closed = true,
                Some(_) => {}
            }
        }
        Ok(())
    }

    /// Waits for a line that matches `options`: first in what the log holds after the last wait's line, then in what
    /// arrives. A match or a `fail_on` line moves the start of the next wait past that line; a timeout or a closed
    /// stream leaves it where it was, as does `stop` resolving (outcome `Stopped`). The summary counts only this
    /// wait's bytes.
    pub async fn expect(
        &mut self,
        options: &ExpectOptions,
        stop: impl Future<Output = ()>,
    ) -> Result<ExpectSummary> {
        self.drain()?;
        let mut expecter = Expecter::new(options.clone());
        if let Some((took, outcome)) = expecter.feed_counted(&self.log[self.cursor..]) {
            self.cursor += took;
            return Ok(ExpectSummary {
                outcome,
                received: 0,
                lost: 0,
                errors: RxErrors::default(),
                elapsed: std::time::Duration::ZERO,
            });
        }
        if self.closed {
            return Ok(ExpectSummary {
                outcome: ExpectOutcome::Closed,
                received: 0,
                lost: 0,
                errors: RxErrors::default(),
                elapsed: std::time::Duration::ZERO,
            });
        }
        let mut matched_end = None;
        let dropped_before = self.dropped;
        let log = &mut self.log;
        let log_max_bytes = self.log_max_bytes;
        let dropped = &mut self.dropped;
        let summary = receive_until(&mut self.port, options.timeout, stop, |bytes| {
            keep(log, log_max_bytes, dropped, bytes);
            let found = expecter.feed_counted(bytes);
            if let Some((took, _)) = &found {
                matched_end = Some(log.len() - (bytes.len() - took));
            }
            Ok(found.map(|(_, outcome)| outcome))
        })
        .await?;
        self.received += summary.received;
        self.lost += summary.lost;
        self.errors.add_all(summary.errors);
        if summary.outcome == ExpectOutcome::Closed {
            self.closed = true;
        }
        let trimmed = usize::try_from(self.dropped - dropped_before).unwrap_or(usize::MAX);
        self.cursor = matched_end.unwrap_or_else(|| self.cursor.saturating_sub(trimmed));
        Ok(summary)
    }

    /// Sends `bytes` on TX as they are.
    pub async fn send(&mut self, bytes: &[u8]) -> Result<()> {
        for piece in bytes.chunks(UART_TX_MAX) {
            self.port
                .tx
                .send_bytes(piece)
                .await
                .map_err(|e| Error::Link(format!("uart tx: {e}")))?;
        }
        self.port
            .tx
            .flush()
            .await
            .map_err(|e| Error::Link(format!("uart tx: {e}")))
    }

    /// The bytes received and kept, oldest first; [Console::drain] first for the latest.
    pub fn log(&self) -> &[u8] {
        &self.log
    }

    /// Bytes taken off the front of the log to keep it within its size.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Bytes received in all.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// Bytes the dongle or the host queue received but could not deliver.
    pub fn lost(&self) -> u64 {
        self.lost
    }

    /// What the receiver flagged.
    pub fn errors(&self) -> RxErrors {
        self.errors
    }

    /// The stream closed or the dongle went away.
    pub fn is_closed(&self) -> bool {
        self.closed
    }

    fn keep(&mut self, bytes: &[u8]) {
        let before = self.dropped;
        keep(&mut self.log, self.log_max_bytes, &mut self.dropped, bytes);
        let trimmed = usize::try_from(self.dropped - before).unwrap_or(usize::MAX);
        self.cursor = self.cursor.saturating_sub(trimmed);
    }
}

/// Appends `bytes` to `log`, taking the oldest off once it holds more than `max`.
fn keep(log: &mut Vec<u8>, max: NonZeroUsize, dropped: &mut u64, bytes: &[u8]) {
    log.extend_from_slice(bytes);
    let over = log.len().saturating_sub(max.get());
    if over > 0 {
        log.drain(..over);
        *dropped += over as u64;
    }
}
