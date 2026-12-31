//! `can[]`: the CAN ports on the plug and on the header (`ww_can_bus::Can`, CLI-41).
//!
//! [Setup] builds a configuration from bit rates, [Can::configure] takes a full `CanConfig` for everything else.
//! [CanRx] and [CanTx] are the received frames and the flow-controlled frames to send. [frame_text] reads and writes
//! frames as `cansend` and `candump` do.

pub mod frame_text;

use std::time::Duration;

use portwright_api::Cause;
use portwright_board::can::filter::{EXTENDED_FILTERS, STANDARD_FILTERS};
pub use portwright_board::can::{CLOCK_HZ, DEFAULT_SAMPLE_POINT, bit_rate, permille};
use portwright_board::can::{NOMINAL, fitting_data_sample_point, rate_segments};
use wire_weaver::prelude::*;
use wire_weaver::ww_api::ww_error::{CommonErrorOwned, DetailOwned, RawCommonErrorOwned};
use wire_weaver_client::{Sink, StreamEvent};
pub use ww_can_bus::{
    CanConfig, CanError, CanId, CapabilitiesOwned, ErrorState, FdConfig, Filter, FilterAction,
    FilterConfigOwned, FilterMatch, FrameKind, FrameOwned, Mode, NonMatching, Options,
    ProtocolError, ProtocolStatus, RxOverflow, Share, Status, Tdc, Timing, TxEvent, TxFrameOwned,
    TxMarker, TxOrder, TxOutcome,
};
use ww_can_bus::{FifoIndex, RxFrameOwned};
use ww_si::{Baud, Overflow, Prefix, Rounding, Second};

use crate::client::PortwrightClient;
use crate::client::generated::portwright_api_portwright_api as generated;
use crate::client::observe::{CanObserve, CanUpdate, Observer, Stream};
use crate::levels::{Side, call, call_plain, read, subscribe};
use crate::{Error, Result};

/// Data rate from which the delay compensation is on, bit/s: the loop delay of a transceiver (up to about 250 ns) is
/// then a quarter of a bit or more.
const TDC_FROM: u32 = 1_000_000;

/// Filters of a port: 28 of standard and 8 of extended IDs.
pub const MAX_FILTERS: usize = STANDARD_FILTERS + EXTENDED_FILTERS;

/// A setup that a port cannot be given.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SetupError {
    #[error("'{0}' is no bit rate (500000, 500k, 2M)")]
    BitRate(String),
    #[error("'{0}' is no sample point in percent (80, 87.5)")]
    SamplePoint(String),
    #[error("'{0}': an ID is 3 (standard) or 8 (extended) hex digits")]
    Id(String),
    #[error("'{0}' is no mask (hex, 29 bits)")]
    Mask(String),
    #[error("{0} filters are too many, a port has {MAX_FILTERS}")]
    TooManyFilters(usize),
}

/// A configuration from bit rates.
#[derive(Debug, Clone, PartialEq)]
pub struct Setup {
    /// Nominal (arbitration) bit rate in bit/s.
    pub rate: u32,
    /// Nominal sample point in ‰ of the bit.
    pub sample_point: u16,
    /// CAN FD data phase: bit rate and sample point; `None` for classic CAN.
    pub data: Option<(u32, u16)>,
    pub mode: Mode,
    /// Delay compensation of the data phase.
    pub tdc: Tdc,
    /// ISO CAN FD (with the stuff count), `false` for Bosch non-ISO.
    pub iso: bool,
    /// Send each frame once, no retransmission.
    pub one_shot: bool,
    /// Leave bus-off by itself after this long (zero: at once); `None`: stay bus-off until [Can::recover].
    pub recovery: Option<Duration>,
}

impl Setup {
    /// Classic CAN at `rate` bit/s, sampled at [DEFAULT_SAMPLE_POINT], normal mode, recovery after 100 ms.
    pub fn classic(rate: u32) -> Setup {
        Setup {
            rate,
            sample_point: DEFAULT_SAMPLE_POINT,
            data: None,
            mode: Mode::Normal,
            tdc: Tdc::Off,
            iso: true,
            one_shot: false,
            recovery: Some(Duration::from_millis(100)),
        }
    }

    /// CAN FD at `rate` nominal and `data_rate` in the data phase, with delay compensation from 1 Mbit/s up.
    pub fn fd(rate: u32, data_rate: u32) -> Setup {
        Setup {
            data: Some((data_rate, DEFAULT_SAMPLE_POINT)),
            tdc: if data_rate >= TDC_FROM {
                Tdc::Auto
            } else {
                Tdc::Off
            },
            ..Setup::classic(rate)
        }
    }

    /// The `CanConfig` to send.
    pub fn to_config(&self) -> CanConfig {
        let timing = |rate: u32, sample_point: u16| Timing::Rate {
            rate: Baud::base(rate),
            sample_point: share(sample_point),
        };
        CanConfig {
            mode: self.mode,
            nominal: timing(self.rate, self.sample_point),
            fd: self.data.map(|(rate, sample_point)| FdConfig {
                data: timing(rate, sample_point),
                tdc: self.tdc,
                iso: self.iso,
            }),
            options: Options {
                one_shot: self.one_shot,
                presume_ack: false,
                triple_sample: false,
                tx_pause: false,
                tx_order: TxOrder::Fifo,
                rx_overflow: RxOverflow::KeepOldest,
                edge_filtering: false,
                protocol_exception: true,
                wake_on_bus: false,
            },
            bus_off_recovery: self
                .recovery
                .map(|d| Second::milli(u32::try_from(d.as_millis()).unwrap_or(u32::MAX))),
        }
    }
}

/// The whole bit.
const WHOLE_BIT: Share = Share::bounded(1_000);

/// `sample_point` ‰, at most the whole bit.
fn share(sample_point: u16) -> Share {
    Share::try_new(sample_point).unwrap_or(WHOLE_BIT)
}

/// A bit rate and its sample point as a port runs them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rate {
    /// bit/s.
    pub bit_rate: u32,
    /// ‰ of the bit. The bit has few quanta at a high rate, so it can differ from the one asked for.
    pub sample_point: u16,
}

impl Rate {
    /// The rate of `timing` as `configure` answers it; `None` when it is not in segments.
    pub fn of(timing: &Timing) -> Option<Rate> {
        timing.segments().map(|bt| Rate {
            bit_rate: bit_rate(&bt),
            sample_point: permille(&bt),
        })
    }
}

/// A received frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Received {
    /// Device time it was received at, in µs since the dongle started.
    pub t_us: Option<u64>,
    pub frame: FrameOwned,
    /// Index of the filter that accepted it, `None` when it matched none.
    pub filter: Option<u32>,
}

/// What [CanRx::recv] gives.
#[derive(Debug, Clone, PartialEq)]
pub enum RxEvent {
    Frame(Received),
    /// Frames lost before the next one, in the dongle or on the USB link.
    Lost(u64),
}

/// The received frames of a port.
pub struct CanRx {
    stream: Stream<RxFrameOwned>,
}

impl CanRx {
    /// The next frame or loss; an error when the link went down or the dongle closed the stream. Cancel-safe.
    pub async fn recv(&mut self) -> Result<RxEvent> {
        loop {
            let event = self
                .stream
                .recv_event()
                .await
                .map_err(|e| Error::Link(format!("Can::rx: {e}")))?;
            match event {
                StreamEvent::Item { t, value, .. } => {
                    return Ok(RxEvent::Frame(Received {
                        t_us: t.and_then(|t| {
                            t.to_in(Prefix::Micro, Rounding::Truncate, Overflow::Checked)
                        }),
                        frame: value.frame,
                        filter: value.filter.map(|f| f.get().0),
                    }));
                }
                StreamEvent::Gap { units, .. } => return Ok(RxEvent::Lost(units)),
                StreamEvent::Disconnected | StreamEvent::Closed => {
                    return Err(Error::Link("the CAN frame stream ended".into()));
                }
                _ => {}
            }
        }
    }

    /// Stops the stream on the dongle.
    pub async fn close(self) -> Result<()> {
        self.stream
            .into_inner()
            .close()
            .await
            .map_err(|e| Error::Link(format!("Can::rx: {e}")))
    }
}

/// What became of the frames given to a [CanTx].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Sent {
    /// Acknowledged by another node, or sent in loopback.
    pub acknowledged: u64,
    /// The only attempt failed ([Setup::one_shot]).
    pub failed: u64,
    /// Dropped by [Can::tx_abort] or by a new configuration.
    pub aborted: u64,
    /// The port could not send them: it only listens, or the frame does not fit its configuration.
    pub rejected: u64,
    /// The dongle or the link lost the answer.
    pub unknown: u64,
}

impl Sent {
    pub fn done(&self) -> u64 {
        self.acknowledged + self.failed + self.aborted + self.rejected + self.unknown
    }

    fn count(&mut self, outcome: TxOutcome) {
        let n = match outcome {
            TxOutcome::Sent => &mut self.acknowledged,
            TxOutcome::Failed => &mut self.failed,
            TxOutcome::Aborted => &mut self.aborted,
            TxOutcome::Rejected => &mut self.rejected,
            _ => &mut self.unknown,
        };
        *n += 1;
    }
}

/// Frames to send, and what became of each. The dongle frees the room of a frame once it is done on the bus.
pub struct CanTx {
    sink: Sink<TxFrameOwned>,
    events: Stream<TxEvent>,
    /// Marker of the first frame; frames of an earlier sender have others.
    first: u32,
    queued: u32,
    sent: Sent,
}

impl CanTx {
    /// Queues a frame, waiting while the dongle's queue is full. A frame the port can't send as configured is dropped
    /// by the dongle and counted in [Sent::rejected]: [check_frame] tells before.
    pub async fn send(&mut self, frame: FrameOwned) -> Result<()> {
        let marker = TxMarker(UNib32(self.first.wrapping_add(self.queued)));
        self.sink
            .send_owned(TxFrameOwned {
                frame,
                marker: Some(marker),
            })
            .await
            .map_err(|e| Error::Link(format!("Can::tx: {e}")))?;
        self.queued = self.queued.wrapping_add(1);
        // what is here already, so that the answers do not pile up
        while self.outstanding() > 0 {
            tokio::select! {
                biased;
                outcome = self.next_outcome() => outcome?,
                () = std::future::ready(()) => break,
            }
        }
        Ok(())
    }

    /// What became of the frames so far.
    pub fn sent(&self) -> Sent {
        self.sent
    }

    /// Frames queued and not done yet.
    pub fn outstanding(&self) -> u64 {
        u64::from(self.queued).saturating_sub(self.sent.done())
    }

    /// Takes one answer of the dongle in. Cancel-safe.
    async fn next_outcome(&mut self) -> Result<()> {
        let event = self
            .events
            .recv_event()
            .await
            .map_err(|e| Error::Link(format!("Can::tx_events: {e}")))?;
        match event {
            StreamEvent::Item { value, .. } => {
                let ours = value
                    .marker
                    .is_some_and(|m| m.0.0.wrapping_sub(self.first) < self.queued);
                if ours {
                    self.sent.count(value.outcome);
                }
            }
            StreamEvent::Gap { units, .. } => {
                self.sent.unknown += units.min(self.outstanding());
            }
            StreamEvent::Disconnected | StreamEvent::Closed => {
                return Err(Error::Link("the stream of sent CAN frames ended".into()));
            }
            _ => {}
        }
        Ok(())
    }

    /// Waits until every frame sent so far is done on the bus, see [CanTx::sent]. Without another node on the bus it
    /// waits forever: [CanTx::flush_within] has a limit.
    pub async fn flush(&mut self) -> Result<()> {
        while self.outstanding() > 0 {
            self.next_outcome().await?;
        }
        Ok(())
    }

    /// [CanTx::send] with a limit on the time the bus stands still. `false`: the frame was not queued.
    pub async fn send_within(&mut self, frame: FrameOwned, limit: Duration) -> Result<bool> {
        match tokio::time::timeout(limit, self.send(frame)).await {
            Ok(sent) => sent.map(|()| true),
            Err(_) => Ok(false),
        }
    }

    /// [CanTx::flush] while frames leave: `false` when none was done on the bus for `limit`.
    pub async fn flush_within(&mut self, limit: Duration) -> Result<bool> {
        while self.outstanding() > 0 {
            match tokio::time::timeout(limit, self.next_outcome()).await {
                Ok(outcome) => outcome?,
                Err(_) => return Ok(false),
            }
        }
        Ok(true)
    }

    /// Closes both streams. Frames still waiting are sent when the bus takes them.
    pub async fn close(mut self) -> Result<()> {
        self.sink
            .close()
            .await
            .map_err(|e| Error::Link(format!("Can::tx: {e}")))?;
        self.events
            .into_inner()
            .close()
            .await
            .map_err(|e| Error::Link(format!("Can::tx_events: {e}")))
    }
}

/// Another number for every [CanTx], as a host started later may meet the answers for an earlier one.
fn first_marker() -> u32 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |t| t.as_micros() as u32)
}

/// What a port does now, see [Can::state].
#[derive(Debug)]
pub struct PortState {
    /// The mode is the one in effect: [Mode::ListenOnly] while the port may not drive its line.
    pub config: CanConfig,
    pub status: Status,
    /// Why the port only listens while it was asked to send.
    pub silenced: Option<Error>,
}

impl PortState {
    /// The port was configured and not given back.
    pub fn is_open(&self) -> bool {
        self.config.mode != Mode::Off
    }
}

/// A port's name in `candump` lines: `can0` is the plug, `can1` the header.
pub fn interface(side: Side) -> &'static str {
    match side {
        Side::Plug => "can0",
        Side::Header => "can1",
    }
}

/// `can[side]`: `ww_can_bus::Can`.
#[derive(Copy, Clone)]
pub struct Can<'a> {
    pub(crate) c: &'a PortwrightClient,
    pub(crate) side: Side,
}

impl<'a> Can<'a> {
    pub async fn capabilities(&self) -> Result<CapabilitiesOwned> {
        call_plain("Can::capabilities", self.raw().capabilities()).await
    }

    /// Configures the port and answers what was set, the bit timing as segments ([Rate::of]). The port keeps running
    /// until it is configured with [Mode::Off] or the dongle resets.
    pub async fn configure(&self, config: CanConfig) -> Result<CanConfig> {
        let asked = config.clone();
        call::<_, CanError>("Can::configure", self.raw().configure(config))
            .await
            .map_err(|e| with_fitting_sample_point(e, &asked))
    }

    /// The configuration in effect.
    pub async fn config(&self) -> Result<CanConfig> {
        call_plain("Can::config", self.raw().config()).await
    }

    /// Switches the mode alone; bit timing and filters stay.
    pub async fn set_mode(&self, mode: Mode) -> Result<Mode> {
        call::<_, CanError>("Can::set_mode", self.raw().set_mode(mode)).await
    }

    /// Off the bus, the pins free.
    pub async fn disable(&self) -> Result<()> {
        self.set_mode(Mode::Off).await.map(|_| ())
    }

    /// The configuration in effect with the error state and why the port is quiet.
    pub async fn state(&self) -> Result<PortState> {
        let config = self.config().await?;
        let status = self.protocol_status().await?.status;
        let silenced = match config.mode {
            Mode::ListenOnly => match self.status().await {
                Ok(_) => None,
                Err(e) if e.device_kind().is_some() => Some(e),
                Err(e) => return Err(e),
            },
            _ => None,
        };
        Ok(PortState {
            config,
            status,
            silenced,
        })
    }

    /// Error state, counters, and the last errors since the last read. An error says why a port that was asked to
    /// drive its line only listens now: the target lost its power, or the clock its USB reference.
    pub async fn status(&self) -> Result<Status> {
        read("Can::status", self.raw().read_status()).await
    }

    /// Hears of [Can::status] when the error state, the configuration or the mode in effect changes, at most ten times a
    /// second; the counters alone are no change. A port that may not drive its line any more says so with an update of
    /// the state it listens in: [Can::state] tells why.
    pub async fn observe(&self, cfg: CanObserve) -> Result<Observer<CanUpdate>> {
        // a firmware without CAN says so here, by its name
        self.config().await?;
        subscribe(self.c, "Can", self.raw().observe(cfg)).await
    }

    /// The controller's raw protocol state.
    pub async fn protocol_status(&self) -> Result<ProtocolStatus> {
        call_plain("Can::protocol_status", self.raw().protocol_status()).await
    }

    /// Starts the recovery from bus-off now.
    pub async fn recover(&self) -> Result<()> {
        call::<_, CanError>("Can::recover", self.raw().recover()).await
    }

    /// Drops every frame that waits to be sent, answers how many.
    pub async fn tx_abort(&self) -> Result<u32> {
        let dropped = call_plain("Can::tx_abort", self.raw().tx_abort()).await?;
        Ok(dropped.get())
    }

    /// Replaces the acceptance filters.
    pub async fn set_filters(&self, filters: FilterConfigOwned) -> Result<()> {
        call::<_, CanError>("Can::set_filters", self.raw().set_filters(filters)).await
    }

    /// Opens the stream of received frames.
    pub async fn rx(&self) -> Result<CanRx> {
        let rx = self.raw().rx().call().await;
        let rx = rx.map_err(|e| Error::client("Can::rx", e))?;
        Ok(CanRx {
            stream: crate::paced::Paced::new(rx, self.c),
        })
    }

    /// Opens the sink of frames to send.
    pub async fn tx(&self) -> Result<CanTx> {
        let events = self.raw().tx_events().call().await;
        let events = events.map_err(|e| Error::client("Can::tx_events", e))?;
        let sink = self.raw().tx().await;
        Ok(CanTx {
            sink: sink.map_err(|e| Error::client("Can::tx", e))?,
            events: crate::paced::Paced::new(events, self.c),
            first: first_marker(),
            queued: 0,
            sent: Sent::default(),
        })
    }

    /// The generated client of this port.
    pub fn raw(&self) -> generated::ww_can_bus_can::WwCanBusCanClient<'a> {
        self.c.can(self.side.index())
    }
}

/// Why a port set up as `config` drops `frame` instead of sending it.
pub fn check_frame(
    frame: &FrameOwned,
    config: &CanConfig,
) -> std::result::Result<(), &'static str> {
    match config.mode {
        Mode::Normal | Mode::InternalLoopback | Mode::ExternalLoopback => {}
        Mode::ListenOnly => return Err("the port is listen-only"),
        _ => return Err("the port is not open for sending"),
    }
    if matches!(frame.kind, FrameKind::Fd { .. }) && config.fd.is_none() {
        return Err("an FD frame needs a port with a data bit rate");
    }
    Ok(())
}

/// A refusal for the clock tolerance names the data sample point that fits.
fn with_fitting_sample_point(e: Error, asked: &CanConfig) -> Error {
    let Error::Device { item, error } = e else {
        return e;
    };
    let refused = error.typed::<RawCommonErrorOwned>().is_some_and(|raw| {
        matches!(
            raw.typed::<Cause>(),
            Ok(CommonErrorOwned::InvalidArgument {
                reason: DetailOwned::Typed(Cause::CanTolerance),
                ..
            })
        )
    });
    let fitting = refused.then(|| fitting_of(asked)).flatten();
    let error = match fitting {
        None => error,
        Some(sp) => error.with_note(&format!("; a data sample point of {} fits", Percent(sp))),
    };
    Error::Device { item, error }
}

fn fitting_of(asked: &CanConfig) -> Option<u16> {
    let rate = |timing: &Timing| match timing {
        Timing::Rate { rate, sample_point } => rate
            .to_in::<u32>(Prefix::Unit, Rounding::Truncate, Overflow::Checked)
            .map(|rate| (rate, sample_point.get())),
        _ => None,
    };
    let (nominal, sample_point) = rate(&asked.nominal)?;
    let (data, data_sample_point) = rate(&asked.fd.as_ref()?.data)?;
    let nominal = rate_segments(CLOCK_HZ, nominal, sample_point, &NOMINAL)?;
    fitting_data_sample_point(&nominal, data, data_sample_point)
}

/// A share of a bit in ‰, as percent: `80 %`, `87.5 %`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Percent(pub u16);

impl std::fmt::Display for Percent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} %", f64::from(self.0) / 10.0)
    }
}

/// A bit rate as people write it: `500 kbit/s`, `2 Mbit/s`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BitRate(pub u32);

impl std::fmt::Display for BitRate {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let rate = f64::from(self.0);
        if self.0 >= 1_000_000 {
            write!(f, "{} Mbit/s", rate / 1e6)
        } else {
            write!(f, "{} kbit/s", rate / 1e3)
        }
    }
}

/// A bit rate as people write it: `500000`, `500k`, `2M`, `1.5M`.
pub fn parse_rate(s: &str) -> std::result::Result<u32, SetupError> {
    let bad = || SetupError::BitRate(s.to_owned());
    let text = s.trim();
    let (num, scale) = if let Some(num) = text.strip_suffix(['k', 'K']) {
        (num, 1e3)
    } else if let Some(num) = text.strip_suffix(['M', 'm']) {
        (num, 1e6)
    } else {
        (text, 1.0)
    };
    let rate = num.parse::<f64>().map_err(|_| bad())? * scale;
    if !(1.0..=f64::from(u32::MAX)).contains(&rate) || rate.fract() != 0.0 {
        return Err(bad());
    }
    Ok(rate as u32)
}

/// A sample point in percent (`87.5`) as ‰ (875).
pub fn parse_sample_point(s: &str) -> std::result::Result<u16, SetupError> {
    let bad = || SetupError::SamplePoint(s.to_owned());
    let percent = s.trim().trim_end_matches('%').trim_end();
    let percent: f64 = percent.parse().map_err(|_| bad())?;
    let permille = (percent * 10.0).round();
    if !(1.0..1_000.0).contains(&permille) {
        return Err(bad());
    }
    Ok(permille as u16)
}

/// An ID in the syntax of [frame_text]: 3 hex digits standard, 8 extended.
pub fn parse_id(s: &str) -> std::result::Result<CanId, SetupError> {
    frame_text::parse_id(s).map_err(|_| SetupError::Id(s.to_owned()))
}

/// A filter that accepts `123` (one ID), `120:7F0` (ID and mask, as candump) or `100-1FF` (a range).
pub fn parse_filter(s: &str) -> std::result::Result<Filter, SetupError> {
    let matching = if let Some((id, mask)) = s.split_once(':') {
        FilterMatch::Mask {
            id: parse_id(id)?,
            mask: u32::from_str_radix(mask, 16)
                .ok()
                .and_then(U29::new)
                .ok_or_else(|| SetupError::Mask(mask.to_owned()))?,
        }
    } else if let Some((from, to)) = s.split_once('-') {
        FilterMatch::Range {
            from: parse_id(from)?,
            to: parse_id(to)?,
        }
    } else {
        FilterMatch::Exact(parse_id(s)?)
    };
    Ok(Filter {
        matching,
        action: FilterAction::Fifo {
            fifo: FifoIndex::new(0),
            high_priority: false,
        },
    })
}

/// Accepts what `filters` match and nothing else; every frame when there are none.
pub fn filter_config(filters: Vec<Filter>) -> std::result::Result<FilterConfigOwned, SetupError> {
    let non_matching = if filters.is_empty() {
        NonMatching::Accept {
            fifo: FifoIndex::new(0),
        }
    } else {
        NonMatching::Reject
    };
    let count = filters.len();
    if count > MAX_FILTERS {
        return Err(SetupError::TooManyFilters(count));
    }
    Ok(FilterConfigOwned {
        filters: MaxLen::new(filters).map_err(|_| SetupError::TooManyFilters(count))?,
        non_matching_standard: non_matching,
        non_matching_extended: non_matching,
        reject_remote: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_board::can::{Port, resolve};

    #[test]
    fn rates_and_sample_points() {
        assert_eq!(parse_rate("500k"), Ok(500_000));
        assert_eq!(parse_rate("1.5M"), Ok(1_500_000));
        assert_eq!(parse_rate("125000"), Ok(125_000));
        for bad in ["fast", "0", "0.5", "k", "-1k", "9000M"] {
            assert!(parse_rate(bad).is_err(), "{bad}");
        }
        assert_eq!(parse_sample_point("87.5"), Ok(875));
        assert_eq!(parse_sample_point("75%"), Ok(750));
        for bad in ["100", "0", "", "NaN"] {
            assert!(parse_sample_point(bad).is_err(), "{bad}");
        }
        assert_eq!(BitRate(500_000).to_string(), "500 kbit/s");
        assert_eq!(BitRate(1_500_000).to_string(), "1.5 Mbit/s");
        assert_eq!(Percent(875).to_string(), "87.5 %");
        assert_eq!(Percent(800).to_string(), "80 %");
    }

    #[test]
    fn filters() {
        for good in ["123", "120:7F0", "100-1FF", "18FF0000:1FFF0000"] {
            assert!(parse_filter(good).is_ok(), "{good}");
        }
        for bad in ["12345", "800", "123:FFFFFFFF", "", "100-"] {
            assert!(parse_filter(bad).is_err(), "{bad}");
        }
        let one = filter_config(vec![parse_filter("123").unwrap()]).unwrap();
        assert_eq!(one.non_matching_extended, NonMatching::Reject);
        let too_many = vec![parse_filter("123").unwrap(); MAX_FILTERS + 1];
        assert_eq!(
            filter_config(too_many).unwrap_err().to_string(),
            "37 filters are too many, a port has 36"
        );
        let all = filter_config(vec![]).unwrap();
        assert!(matches!(
            all.non_matching_standard,
            NonMatching::Accept { .. }
        ));
    }

    #[test]
    fn the_device_takes_setups() {
        for setup in [
            Setup::classic(250_000),
            Setup::classic(1_000_000),
            Setup::fd(500_000, 2_000_000),
            Setup::fd(1_000_000, 8_000_000),
        ] {
            let hw = resolve(Port::Plug, &setup.to_config()).unwrap();
            let set = hw.to_config(hw.mode);
            assert_eq!(Rate::of(&set.nominal).unwrap().bit_rate, setup.rate);
            assert_eq!(
                set.fd.map(|fd| Rate::of(&fd.data).unwrap().bit_rate),
                setup.data.map(|(rate, _)| rate)
            );
        }
        // 8 quanta: 75 or 87.5 %
        let hw = resolve(Port::Plug, &Setup::fd(1_000_000, 5_000_000).to_config()).unwrap();
        let data = Rate::of(&hw.to_config(hw.mode).fd.unwrap().data).unwrap();
        assert_eq!(data.sample_point, 750);
    }

    #[test]
    fn the_sample_point_that_fits() {
        assert_eq!(
            fitting_of(&Setup::fd(500_000, 8_000_000).to_config()),
            Some(600)
        );
        assert_eq!(fitting_of(&Setup::classic(500_000).to_config()), None);
    }

    #[test]
    fn frames_the_port_does_not_send() {
        let fd = frame_text::parse("123##1AA").unwrap();
        let classic = frame_text::parse("123#AA").unwrap();
        let at_500k = Setup::classic(500_000).to_config();
        assert!(check_frame(&classic, &at_500k).is_ok());
        assert!(check_frame(&fd, &at_500k).is_err());
        assert!(check_frame(&fd, &Setup::fd(500_000, 2_000_000).to_config()).is_ok());
        let quiet = Setup {
            mode: Mode::ListenOnly,
            ..Setup::classic(500_000)
        };
        assert!(check_frame(&classic, &quiet.to_config()).is_err());
    }
}
