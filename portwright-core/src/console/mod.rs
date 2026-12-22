//! A UART as a console (CLI-20): bytes read from an input go out on TX, bytes received are written to an output;
//! the monitor's two lines split into tagged text lines. The CLI's `uart open` and `uart monitor` and the bindings
//! share this.
//!
//! A console ends when the received bytes contain [ConsoleOptions::until], when the input has ended and nothing was
//! received for [ConsoleOptions::linger], when the stream closes, or when `stop` resolves (Ctrl-C).

pub mod expect;
pub mod line;
#[cfg(unix)]
pub mod pty;
mod session;

use std::future::Future;
use std::io::Write;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt};
use wire_weaver_client::StreamEvent;

use crate::error::{Error, Result};
use crate::levels::{MonitorStream, UartPort};

pub use session::{Console, LOG_MAX_BYTES_DEFAULT};

/// Bytes of one item on a UART's TX sink.
const UART_TX_MAX: usize = ww_uart::UART_TX_MAX.get() as usize;

/// What a line end read from the input becomes on TX.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Eol {
    /// As read: `\n`.
    #[default]
    Lf,
    /// `\r`.
    Cr,
    /// `\r\n`.
    CrLf,
}

impl Eol {
    /// `input` with each `\n` replaced.
    pub fn apply(self, input: &[u8]) -> Vec<u8> {
        let with: &[u8] = match self {
            Eol::Lf => return input.to_vec(),
            Eol::Cr => b"\r",
            Eol::CrLf => b"\r\n",
        };
        let mut out = Vec::with_capacity(input.len() + 8);
        for &b in input {
            if b == b'\n' {
                out.extend_from_slice(with);
            } else {
                out.push(b);
            }
        }
        out
    }
}

/// How a console runs.
#[derive(Clone, Debug)]
pub struct ConsoleOptions {
    /// Ends once the bytes received contain this.
    pub until: Option<Vec<u8>>,
    /// After the input has ended, how long the line must stay quiet before the console ends.
    pub linger: Duration,
    /// Line ends sent for the input's `\n`.
    pub eol: Eol,
}

impl Default for ConsoleOptions {
    fn default() -> Self {
        ConsoleOptions {
            until: None,
            linger: LINGER_DEFAULT,
            eol: Eol::Lf,
        }
    }
}

/// The quiet time after the input ended, by default: an answer to the last line sent has time to arrive.
pub const LINGER_DEFAULT: Duration = Duration::from_millis(500);

/// Why a console ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    /// The bytes received contained [ConsoleOptions::until].
    Until,
    /// The input ended and the line stayed quiet for [ConsoleOptions::linger].
    Quiet,
    /// The stream closed or the dongle went away.
    Closed,
    /// `stop` resolved.
    Stopped,
}

/// What the receiver flagged, counted by chunk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RxErrors {
    pub parity: u32,
    pub framing: u32,
    pub overrun: u32,
    pub breaks: u32,
}

impl RxErrors {
    pub(crate) fn add(&mut self, flags: Option<&ww_uart::RxFlags>) {
        let Some(f) = flags else {
            return;
        };
        self.parity += u32::from(f.parity_error);
        self.framing += u32::from(f.framing_error);
        self.overrun += u32::from(f.overrun);
        self.breaks += u32::from(f.break_detected);
    }

    /// Adds the counts of `other`.
    pub fn add_all(&mut self, other: RxErrors) {
        self.parity += other.parity;
        self.framing += other.framing;
        self.overrun += other.overrun;
        self.breaks += other.breaks;
    }

    /// Nothing flagged.
    pub fn is_empty(&self) -> bool {
        *self == RxErrors::default()
    }
}

/// An output that hands the bytes written to it over as text lines: `on_line` gets each line without its line end,
/// [escape]d. A line without a line end waits for [TextLines::finish]. For `--format jsonl` on a console.
pub struct TextLines<F: FnMut(&str) -> Result<()>> {
    open: Vec<u8>,
    on_line: F,
}

impl<F: FnMut(&str) -> Result<()>> TextLines<F> {
    pub fn new(on_line: F) -> Self {
        TextLines {
            open: Vec::new(),
            on_line,
        }
    }

    /// Hands over the line that has no line end yet.
    pub fn finish(&mut self) -> Result<()> {
        if self.open.is_empty() {
            return Ok(());
        }
        let text = escape(&self.open);
        self.open.clear();
        (self.on_line)(&text)
    }
}

impl<F: FnMut(&str) -> Result<()>> Write for TextLines<F> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        for &b in bytes {
            match b {
                b'\n' => {
                    let text = escape(&self.open);
                    self.open.clear();
                    (self.on_line)(&text).map_err(std::io::Error::other)?;
                }
                b'\r' => {}
                _ => self.open.push(b),
            }
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// What a console moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub end: End,
    /// Bytes sent on TX, after line-end translation.
    pub sent: u64,
    /// Bytes received and written to the output.
    pub received: u64,
    /// Bytes the dongle received but could not deliver (its buffer was full).
    pub lost: u64,
    pub errors: RxErrors,
}

/// An input made of pieces sent on a channel, ending when the channel closes: stdin read on a thread of its own.
pub struct ChannelInput {
    rx: tokio::sync::mpsc::Receiver<Vec<u8>>,
    piece: Vec<u8>,
    at: usize,
}

impl ChannelInput {
    pub fn new(rx: tokio::sync::mpsc::Receiver<Vec<u8>>) -> Self {
        ChannelInput {
            rx,
            piece: Vec::new(),
            at: 0,
        }
    }
}

impl AsyncRead for ChannelInput {
    fn poll_read(
        self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        use std::task::Poll;
        let this = self.get_mut();
        loop {
            if this.at < this.piece.len() {
                let n = buf.remaining().min(this.piece.len() - this.at);
                buf.put_slice(&this.piece[this.at..this.at + n]);
                this.at += n;
                return Poll::Ready(Ok(()));
            }
            match this.rx.poll_recv(cx) {
                Poll::Ready(Some(piece)) => {
                    this.piece = piece;
                    this.at = 0;
                }
                Poll::Ready(None) => return Poll::Ready(Ok(())),
                Poll::Pending => return Poll::Pending,
            }
        }
    }
}

/// Finds `pattern` in a byte stream fed piece by piece, across piece boundaries.
#[derive(Clone, Debug)]
pub struct Matcher {
    pattern: Vec<u8>,
    tail: Vec<u8>,
}

impl Matcher {
    pub fn new(pattern: &[u8]) -> Self {
        Matcher {
            pattern: pattern.to_vec(),
            tail: Vec::new(),
        }
    }

    /// The pattern ends within `bytes` (or started in an earlier piece and ends here). An empty pattern matches
    /// at once.
    pub fn feed(&mut self, bytes: &[u8]) -> bool {
        if self.pattern.is_empty() {
            return true;
        }
        self.tail.extend_from_slice(bytes);
        let found = self
            .tail
            .windows(self.pattern.len())
            .any(|w| w == self.pattern.as_slice());
        let keep = self.pattern.len() - 1;
        if self.tail.len() > keep {
            self.tail.drain(..self.tail.len() - keep);
        }
        found
    }
}

/// Runs `port` as a console: `input` to TX, RX to `output`, until an end of [End].
pub async fn run(
    port: &mut UartPort,
    mut input: impl AsyncRead + Unpin,
    output: &mut dyn Write,
    options: &ConsoleOptions,
    stop: impl Future<Output = ()>,
) -> Result<Summary> {
    tokio::pin!(stop);
    let mut matcher = options.until.as_deref().map(Matcher::new);
    let mut summary = Summary {
        end: End::Closed,
        sent: 0,
        received: 0,
        lost: 0,
        errors: RxErrors::default(),
    };
    let mut input_open = true;
    let mut buf = vec![0u8; UART_TX_MAX];
    loop {
        let quiet = async {
            // with `until` given, only that (or `stop`) ends the console
            if input_open || options.until.is_some() {
                std::future::pending::<()>().await;
            }
            tokio::time::sleep(options.linger).await;
        };
        tokio::select! {
            read = input.read(&mut buf), if input_open => {
                let n = read?;
                if n == 0 {
                    input_open = false;
                    port.tx.flush().await.map_err(|e| Error::Link(format!("uart tx: {e}")))?;
                    continue;
                }
                let bytes = options.eol.apply(&buf[..n]);
                for piece in bytes.chunks(UART_TX_MAX) {
                    port.tx
                        .send_bytes(piece)
                        .await
                        .map_err(|e| Error::Link(format!("uart tx: {e}")))?;
                }
                summary.sent += bytes.len() as u64;
            }
            event = port.rx.recv_event() => {
                match event.map_err(|e| Error::Link(format!("uart rx: {e}")))? {
                    StreamEvent::Item { value, .. } => {
                        summary.errors.add(value.flags.as_ref());
                        let bytes = value.bytes.into_inner();
                        summary.received += bytes.len() as u64;
                        write_out(output, &bytes)?;
                        if matcher.as_mut().is_some_and(|m| m.feed(&bytes)) {
                            summary.end = End::Until;
                            return Ok(summary);
                        }
                    }
                    StreamEvent::Gap { units, .. } => summary.lost += units,
                    StreamEvent::Closed | StreamEvent::Disconnected => {
                        summary.end = End::Closed;
                        return Ok(summary);
                    }
                    _ => {}
                }
            }
            () = quiet => {
                summary.end = End::Quiet;
                return Ok(summary);
            }
            () = &mut stop => {
                summary.end = End::Stopped;
                return Ok(summary);
            }
        }
    }
}

fn write_out(output: &mut dyn Write, bytes: &[u8]) -> Result<()> {
    output
        .write_all(bytes)
        .and_then(|()| output.flush())
        .map_err(Error::Io)
}

/// One text line of the monitor: what one SBU line carried up to a line end.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonitorText {
    pub line: ww_uart::MonitorLine,
    /// Dongle time of the line's first byte, in µs.
    pub t_us: Option<i64>,
    /// The text, without its line end; bytes that are not UTF-8 or are control characters as `\xNN`.
    pub text: String,
}

/// Splits the monitor's chunks into text lines per SBU line.
#[derive(Clone, Debug, Default)]
pub struct MonitorSplitter {
    open: [(Vec<u8>, Option<i64>); 2],
}

impl MonitorSplitter {
    /// The lines `bytes` received on `line` at `t_us` complete.
    pub fn feed(
        &mut self,
        line: ww_uart::MonitorLine,
        t_us: Option<i64>,
        bytes: &[u8],
    ) -> Vec<MonitorText> {
        let (buf, start) = &mut self.open[line_index(line)];
        let mut done = Vec::new();
        for &b in bytes {
            if buf.is_empty() && start.is_none() {
                *start = t_us;
            }
            match b {
                b'\n' => {
                    done.push(MonitorText {
                        line,
                        t_us: start.take(),
                        text: escape(buf),
                    });
                    buf.clear();
                }
                b'\r' => {}
                _ => buf.push(b),
            }
        }
        done
    }

    /// The lines without a line end yet, A first.
    pub fn finish(&mut self) -> Vec<MonitorText> {
        let mut done = Vec::new();
        for line in [ww_uart::MonitorLine::A, ww_uart::MonitorLine::B] {
            let (buf, start) = &mut self.open[line_index(line)];
            if !buf.is_empty() {
                done.push(MonitorText {
                    line,
                    t_us: start.take(),
                    text: escape(buf),
                });
                buf.clear();
            }
        }
        done
    }
}

fn line_index(line: ww_uart::MonitorLine) -> usize {
    match line {
        ww_uart::MonitorLine::B => 1,
        _ => 0,
    }
}

/// `bytes` as text: UTF-8 as is, tabs kept, other control characters and bytes that are not UTF-8 as `\xNN`.
pub fn escape(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for c in chunk.valid().chars() {
            if c.is_control() && c != '\t' {
                out.push_str(&format!("\\x{:02x}", u32::from(c)));
            } else {
                out.push(c);
            }
        }
        for b in chunk.invalid() {
            out.push_str(&format!("\\x{b:02x}"));
        }
    }
    out
}

/// What the monitor saw.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorSummary {
    pub end: End,
    pub received: u64,
    pub lost: u64,
    pub errors: RxErrors,
}

/// Runs the monitor: each text line goes to `on_line`, until the text of a line contains `until`, the stream
/// closes or `stop` resolves. Lines without a line end are handed over at the end.
pub async fn monitor(
    stream: &mut MonitorStream,
    until: Option<&str>,
    mut on_line: impl FnMut(&MonitorText) -> Result<()>,
    stop: impl Future<Output = ()>,
) -> Result<MonitorSummary> {
    tokio::pin!(stop);
    let mut splitter = MonitorSplitter::default();
    let mut summary = MonitorSummary {
        end: End::Closed,
        received: 0,
        lost: 0,
        errors: RxErrors::default(),
    };
    loop {
        tokio::select! {
            event = stream.recv_event() => {
                match event.map_err(|e| Error::Link(format!("uart monitor: {e}")))? {
                    StreamEvent::Item { value, t, .. } => {
                        summary.errors.add(value.chunk.flags.as_ref());
                        let bytes = value.chunk.bytes.into_inner();
                        summary.received += bytes.len() as u64;
                        let t_us = t.and_then(|t| t.to_in::<i64>(
                            ww_si::Prefix::Micro,
                            ww_si::Rounding::Floor,
                            ww_si::Overflow::Checked,
                        ));
                        for text in splitter.feed(value.line, t_us, &bytes) {
                            on_line(&text)?;
                            if until.is_some_and(|u| text.text.contains(u)) {
                                summary.end = End::Until;
                                return Ok(summary);
                            }
                        }
                    }
                    StreamEvent::Gap { units, .. } => summary.lost += units,
                    StreamEvent::Closed | StreamEvent::Disconnected => break,
                    _ => {}
                }
            }
            () = &mut stop => {
                summary.end = End::Stopped;
                break;
            }
        }
    }
    for text in splitter.finish() {
        on_line(&text)?;
    }
    Ok(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eol_translation() {
        assert_eq!(Eol::Lf.apply(b"a\nb"), b"a\nb");
        assert_eq!(Eol::Cr.apply(b"a\nb\n"), b"a\rb\r");
        assert_eq!(Eol::CrLf.apply(b"help\n"), b"help\r\n");
    }

    #[test]
    fn matcher_across_pieces() {
        let mut m = Matcher::new(b"> ");
        assert!(!m.feed(b"version\r\n"));
        assert!(!m.feed(b"2.4.1\r\n>"));
        assert!(m.feed(b" "));
        let mut m = Matcher::new(b"ok");
        assert!(m.feed(b"xxokxx"));
        assert!(Matcher::new(b"").feed(b""));
    }

    #[test]
    fn splitter_tags_and_escapes() {
        use ww_uart::MonitorLine::{A, B};
        let mut s = MonitorSplitter::default();
        assert!(s.feed(A, Some(10), b"boot").is_empty());
        assert!(s.feed(B, Some(11), b"hel").is_empty());
        let a = s.feed(A, Some(12), b"\x1b[0m ok\r\nnext");
        assert_eq!(
            a,
            vec![MonitorText {
                line: A,
                t_us: Some(10),
                text: "boot\\x1b[0m ok".to_owned()
            }]
        );
        let b = s.feed(B, Some(13), b"p\n");
        assert_eq!(b[0].text, "help");
        assert_eq!(b[0].t_us, Some(11));
        let rest = s.finish();
        assert_eq!(rest.len(), 1);
        assert_eq!((rest[0].line, rest[0].t_us), (A, Some(12)));
        assert_eq!(escape(b"\xff\t"), "\\xff\t");
    }
}
