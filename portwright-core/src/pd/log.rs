//! The root `pd_log` stream as text and JSON lines: which port, which way, when, and what the message says.

use std::io::{self, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use portwright_api::{CcPolarity, PdEventOwned, PdPort, PdRecordOwned, PdSop, PdTxOutcome};
use serde::Serialize;
use ww_si::{Overflow, Prefix, Rounding, Second};

use super::bits::HexBytes;
use super::decoder::{Decoder, Direction, Message, Packet};
use super::header::Sop;
use crate::device_time;
use crate::meter_trace::ClockMap;

/// The label of the plug's records.
pub const LOG_SOURCE_PLUG: &str = "portwright.plug";
/// The label of the receptacle's records.
pub const LOG_SOURCE_HOST: &str = "portwright.host";

/// The label of the records of `port`; a port that a newer firmware adds gets the plain device name.
pub fn log_source(port: PdPort) -> &'static str {
    match port {
        PdPort::Plug => LOG_SOURCE_PLUG,
        PdPort::Host => LOG_SOURCE_HOST,
        _ => "portwright",
    }
}

impl From<PdSop> for Sop {
    fn from(sop: PdSop) -> Self {
        match sop {
            PdSop::Sop => Sop::Sop,
            PdSop::SopPrime => Sop::SopPrime,
            PdSop::SopDoublePrime => Sop::SopDoublePrime,
            PdSop::SopPrimeDebug => Sop::SopPrimeDebug,
            PdSop::SopDoublePrimeDebug => Sop::SopDoublePrimeDebug,
            _ => Sop::Unknown,
        }
    }
}

/// How a message ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Received, or sent.
    Ok,
    /// Not sent: the line was busy, or a reason that this version doesn't know.
    RetryFail,
    /// Received damaged.
    Discarded,
    /// A hard reset, or a message that one cut short.
    HardReset,
}

/// One message of the log: a line of `pw pd log -o FILE`.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LogEntry {
    /// The port, as [`log_source`] names it.
    pub source: &'static str,
    /// Which way.
    pub direction: Direction,
    /// Who it is for.
    pub sop: Sop,
    /// The device's clock, µs.
    pub device_time_us: Option<u64>,
    /// The computer's clock at the device's time, µs since the Unix epoch, UTC.
    pub host_time_us: u64,
    /// How it ended.
    pub outcome: Outcome,
    /// Header and data as on the wire, without CRC; empty for a hard reset and a damaged message.
    pub raw: HexBytes,
    /// What the message says; `None` when there are no bytes.
    pub decoded: Option<Message>,
}

impl LogEntry {
    /// Writes the entry as one JSON line.
    pub fn write_line(&self, out: &mut impl Write) -> io::Result<()> {
        serde_json::to_writer(&mut *out, self)?;
        out.write_all(b"\n")
    }
}

/// Something at a port that is no message.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PortEvent {
    /// The device's clock, s.
    pub t_s: Option<f64>,
    /// The computer's clock at the device's time, µs since the Unix epoch, UTC.
    pub host_time_us: u64,
    /// The port, as [`log_source`] names it.
    pub source: &'static str,
    /// `attached`, `detached`, `vbus`, `cable_reset`, or `unknown` for one of a newer firmware.
    pub event: &'static str,
    /// The CC pin of an attach, `on` or `off` of VBUS.
    pub detail: &'static str,
}

/// One record of the log.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum LogItem {
    /// A message or a hard reset.
    Message(Box<LogEntry>),
    /// Something else.
    Event(PortEvent),
}

/// Puts the device's times on the computer's clock.
#[derive(Clone, Debug, Default)]
struct HostClock {
    map: ClockMap,
    /// The computer's time that `map` counts from, µs since the Unix epoch: `f64` seconds since 1970 are too coarse.
    base_us: Option<u64>,
    /// The latest device time seen, full width, µs.
    newest_us: Option<u64>,
}

impl HostClock {
    /// A record's `time` in full width, µs: records carry the low 32 bits, which start over every 71.6 min. The
    /// full time is the one nearest to the latest seen. `None` for a time that is no number.
    fn full_width_us(&self, time: &Second) -> Option<u64> {
        let low_us = device_time::low_us(time)?;
        Some(match self.newest_us {
            Some(newest_us) => device_time::nearest_us(low_us, newest_us),
            None => low_us.into(),
        })
    }

    /// The device's clock read `device_us`, and the computer knew at `received`.
    fn observe(&mut self, device_us: u64, received: SystemTime) {
        // a record from before the last reading waited in a queue: it says nothing new, and to ClockMap a time that
        // goes back is a restart
        if self
            .newest_us
            .is_some_and(|newest_us| device_us < newest_us)
        {
            return;
        }
        let received_us = unix_us(received);
        let base_us = *self.base_us.get_or_insert(received_us);
        self.newest_us = Some(device_us);
        let received_s = if received_us >= base_us {
            seconds(received_us - base_us)
        } else {
            -seconds(base_us - received_us)
        };
        self.map.observe(seconds(device_us), received_s);
    }

    /// `device_us` on the computer's clock, µs since the Unix epoch; `None` before the first reading.
    fn to_host_us(&self, device_us: u64) -> Option<u64> {
        let since_us = (self.map.to_host(seconds(device_us))? * 1e6).round() as i64;
        Some(self.base_us?.saturating_add_signed(since_us))
    }
}

/// `us` µs in s.
fn seconds(us: u64) -> f64 {
    Duration::from_micros(us).as_secs_f64()
}

/// `time` in µs since the Unix epoch, 0 for one before it.
fn unix_us(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|d| u64::try_from(d.as_micros()).ok())
        .unwrap_or(0)
}

/// Reads the records of the log in their order: each port has its own [`Decoder`].
#[derive(Clone, Debug, Default)]
pub struct LogReader {
    plug: Decoder,
    host: Decoder,
    other: Decoder,
    clock: HostClock,
}

impl LogReader {
    /// A reader at the start of a log.
    pub fn new() -> Self {
        Self::default()
    }

    /// Notes that the device's clock read `device`, and that the answer came at `received`. A few of these at the
    /// start, and one now and then, keep the computer's times right: the fastest answer counts.
    pub fn sync(&mut self, device: Second, received: SystemTime) {
        let device_us = device.to_in::<u64>(Prefix::Micro, Rounding::Floor, Overflow::Checked);
        if let Some(device_us) = device_us {
            // firmware answers the low 32 bits (FW-124); a full reading in the first turn is the same number
            let full_us = match (u32::try_from(device_us), self.clock.newest_us) {
                (Ok(low_us), Some(newest_us)) => device_time::nearest_us(low_us, newest_us),
                _ => device_us,
            };
            self.clock.observe(full_us, received);
        }
    }

    /// Records were lost: what came before them says nothing about what comes now.
    pub fn gap(&mut self) {
        self.plug.reset();
        self.host.reset();
        self.other.reset();
    }

    /// The next record, which came at `received`.
    ///
    /// A record's time has 32 bits: [`Self::sync`] makes it full width, and must come at least every 35 min while
    /// no records do.
    pub fn read(&mut self, record: &PdRecordOwned, received: SystemTime) -> LogItem {
        let device_time_us = self.clock.full_width_us(&record.time);
        if let Some(device_us) = device_time_us {
            self.clock.observe(device_us, received);
        }
        let host_time_us = device_time_us
            .and_then(|device_us| self.clock.to_host_us(device_us))
            .unwrap_or_else(|| unix_us(received));
        let source = log_source(record.port);
        let decoder = match record.port {
            PdPort::Plug => &mut self.plug,
            PdPort::Host => &mut self.host,
            _ => &mut self.other,
        };
        let (direction, sop, outcome, bytes) = match &record.event {
            PdEventOwned::Rx { sop, bytes } => (
                Direction::Rx,
                Sop::from(*sop),
                Outcome::Ok,
                bytes.as_slice(),
            ),
            PdEventOwned::Tx {
                sop,
                outcome,
                bytes,
            } => (
                Direction::Tx,
                Sop::from(*sop),
                match outcome {
                    PdTxOutcome::Sent => Outcome::Ok,
                    PdTxOutcome::HardReset => Outcome::HardReset,
                    _ => Outcome::RetryFail,
                },
                bytes.as_slice(),
            ),
            PdEventOwned::RxDiscarded => {
                (Direction::Rx, Sop::Sop, Outcome::Discarded, [].as_slice())
            }
            PdEventOwned::HardResetRx => {
                (Direction::Rx, Sop::Sop, Outcome::HardReset, [].as_slice())
            }
            PdEventOwned::HardResetTx => {
                (Direction::Tx, Sop::Sop, Outcome::HardReset, [].as_slice())
            }
            event => {
                if matches!(
                    event,
                    PdEventOwned::Attached { .. } | PdEventOwned::Detached
                ) {
                    decoder.reset();
                }
                let (event, detail) = port_event(event);
                return LogItem::Event(PortEvent {
                    t_s: device_time_us.map(seconds),
                    host_time_us,
                    source,
                    event,
                    detail,
                });
            }
        };
        let decoded = (!bytes.is_empty()).then(|| {
            decoder.decode(&Packet {
                direction,
                sop,
                delivered: outcome == Outcome::Ok,
                bytes,
            })
        });
        if outcome == Outcome::HardReset {
            decoder.reset();
        }
        LogItem::Message(Box::new(LogEntry {
            source,
            direction,
            sop,
            device_time_us,
            host_time_us,
            outcome,
            raw: HexBytes(bytes.to_vec()),
            decoded,
        }))
    }
}

/// The name and the detail of an event that is no message.
fn port_event(event: &PdEventOwned) -> (&'static str, &'static str) {
    match event {
        PdEventOwned::Attached { cc } => (
            "attached",
            match cc {
                CcPolarity::Cc1 => "CC1",
                CcPolarity::Cc2 => "CC2",
                _ => "unknown",
            },
        ),
        PdEventOwned::Detached => ("detached", ""),
        PdEventOwned::Vbus { on } => ("vbus", if *on { "on" } else { "off" }),
        PdEventOwned::CableResetRx => ("cable_reset", ""),
        _ => ("unknown", ""),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Duration = Duration::from_secs(1_800_000_000);

    fn record(time_us: u32, port: PdPort, event: PdEventOwned) -> PdRecordOwned {
        PdRecordOwned {
            time: Second::micro(time_us),
            port,
            event,
        }
    }

    fn rx(sop: PdSop, bytes: &[u8]) -> PdEventOwned {
        PdEventOwned::Rx {
            sop,
            bytes: wire_weaver::prelude::MaxLen::new(bytes.to_vec()).unwrap(),
        }
    }

    fn tx(outcome: PdTxOutcome, bytes: &[u8]) -> PdEventOwned {
        PdEventOwned::Tx {
            sop: PdSop::Sop,
            outcome,
            bytes: wire_weaver::prelude::MaxLen::new(bytes.to_vec()).unwrap(),
        }
    }

    fn at(us: u64) -> SystemTime {
        UNIX_EPOCH + START + Duration::from_micros(us)
    }

    fn message(item: LogItem) -> LogEntry {
        match item {
            LogItem::Message(entry) => *entry,
            LogItem::Event(event) => panic!("no message: {event:?}"),
        }
    }

    #[test]
    fn a_message_is_one_json_line() {
        let mut log = LogReader::new();
        // Accept of a PD 3.x source DFP, MessageID 1 (Table 6.1)
        let item = log.read(
            &record(
                1_500_000,
                PdPort::Plug,
                tx(PdTxOutcome::Sent, &[0xA3, 0x03]),
            ),
            at(0),
        );
        let mut line = Vec::new();
        message(item).write_line(&mut line).unwrap();
        assert_eq!(
            String::from_utf8(line).unwrap(),
            concat!(
                r#"{"source":"portwright.plug","direction":"tx","sop":"sop","device_time_us":1500000,"#,
                r#""host_time_us":1800000000000000,"outcome":"ok","raw":"a303","#,
                r#""decoded":{"header":{"type":"accept","message_id":1,"data_objects":0,"revision":"3.x","#,
                r#""sender":"source_dfp"}}}"#,
                "\n"
            )
        );
    }

    #[test]
    fn host_times_follow_the_device_and_not_the_delay_of_usb() {
        let mut log = LogReader::new();
        log.sync(Second::micro(1_000_000u32), at(300));
        log.sync(Second::micro(1_010_000u32), at(10_100));
        let accept = |time_us| record(time_us, PdPort::Plug, rx(PdSop::Sop, &[0xA3, 0x03]));
        // 20 ms late, and so is the next: 10 ms apart on both clocks
        let first = message(log.read(&accept(1_020_000), at(40_100)));
        let second = message(log.read(&accept(1_030_000), at(50_100)));
        assert_eq!(first.host_time_us, 1_800_000_000_020_100);
        assert_eq!(second.host_time_us, 1_800_000_000_030_100);
        // one from before the last clock reading keeps the offset too
        let old = message(log.read(&accept(1_005_000), at(60_000)));
        assert_eq!(old.host_time_us, 1_800_000_000_005_100);
    }

    #[test]
    fn record_times_are_full_width_across_a_wrap() {
        const WRAP_US: u64 = 1 << 32;
        let accept = |time_us| record(time_us, PdPort::Plug, rx(PdSop::Sop, &[0xA3, 0x03]));
        let mut log = LogReader::new();
        // 1 s before the third wrap of the device's clock
        log.sync(Second::micro(3 * WRAP_US - 1_000_000), at(0));
        for (low_us, full_us) in [
            (u32::MAX - 1_099_999, 3 * WRAP_US - 1_100_000),
            (u32::MAX - 499_999, 3 * WRAP_US - 500_000),
            (500_000, 3 * WRAP_US + 500_000),
        ] {
            let entry = message(log.read(&accept(low_us), at(2_000_000)));
            assert_eq!(entry.device_time_us, Some(full_us));
        }
        let entry = message(log.read(&accept(600_000), at(2_000_000)));
        assert_eq!(entry.host_time_us, 1_800_000_001_600_000);
    }

    /// `clock.now` of today's firmware has 32 bits too. No record for 100 min: the readings alone keep the turn.
    #[test]
    fn readings_that_start_over_keep_the_clock_going() {
        const WRAP_US: u64 = 1 << 32;
        const TEN_MIN_US: u64 = 10 * 60 * 1_000_000;
        let start_us = WRAP_US - TEN_MIN_US;
        let mut log = LogReader::new();
        for n in 0..=10 {
            let now_us = start_us + n * TEN_MIN_US;
            log.sync(Second::micro(now_us as u32), at(n * TEN_MIN_US));
        }
        let full_us = start_us + 10 * TEN_MIN_US + 500_000;
        let accept = record(full_us as u32, PdPort::Plug, rx(PdSop::Sop, &[0xA3, 0x03]));
        let entry = message(log.read(&accept, at(10 * TEN_MIN_US + 900_000)));
        assert_eq!(entry.device_time_us, Some(full_us));
        assert_eq!(
            entry.host_time_us,
            1_800_000_000_000_000 + 10 * TEN_MIN_US + 500_000
        );
    }

    #[test]
    fn hard_resets_and_damaged_messages_have_no_bytes() {
        let mut log = LogReader::new();
        for (event, direction, outcome) in [
            (PdEventOwned::RxDiscarded, Direction::Rx, Outcome::Discarded),
            (PdEventOwned::HardResetRx, Direction::Rx, Outcome::HardReset),
            (PdEventOwned::HardResetTx, Direction::Tx, Outcome::HardReset),
        ] {
            let entry = message(log.read(&record(0, PdPort::Host, event), at(0)));
            assert_eq!((entry.direction, entry.outcome), (direction, outcome));
            assert_eq!(entry.source, LOG_SOURCE_HOST);
            assert!(entry.raw.0.is_empty());
            assert_eq!(entry.decoded, None);
        }
    }

    #[test]
    fn messages_that_were_not_sent_say_so() {
        let mut log = LogReader::new();
        for (outcome, logged) in [
            (PdTxOutcome::Discarded, Outcome::RetryFail),
            (PdTxOutcome::HardReset, Outcome::HardReset),
        ] {
            let r = record(0, PdPort::Plug, tx(outcome, &[0xA3, 0x03]));
            let entry = message(log.read(&r, at(0)));
            assert_eq!(entry.outcome, logged);
            assert!(entry.decoded.is_some());
        }
    }

    #[test]
    fn attach_vbus_and_cable_reset_are_events() {
        let mut log = LogReader::new();
        for (event, name, detail) in [
            (
                PdEventOwned::Attached {
                    cc: CcPolarity::Cc2,
                },
                "attached",
                "CC2",
            ),
            (PdEventOwned::Detached, "detached", ""),
            (PdEventOwned::Vbus { on: true }, "vbus", "on"),
            (PdEventOwned::CableResetRx, "cable_reset", ""),
        ] {
            let item = log.read(&record(1_500_000, PdPort::Host, event), at(0));
            assert_eq!(
                item,
                LogItem::Event(PortEvent {
                    t_s: Some(1.5),
                    host_time_us: 1_800_000_000_000_000,
                    source: LOG_SOURCE_HOST,
                    event: name,
                    detail,
                })
            );
        }
    }

    /// A request needs the source's capabilities of its own port, from after the last reset.
    #[test]
    fn a_request_is_read_with_the_capabilities_of_its_port() {
        let capabilities = tx(PdTxOutcome::Sent, &[0xA1, 0x11, 0x32, 0x90, 0x01, 0x00]);
        let request = rx(PdSop::Sop, &[0x82, 0x10, 0x2C, 0xC9, 0x00, 0x17]);
        let undecoded = |log: &mut LogReader, port| {
            let entry = message(log.read(&record(0, port, request.clone()), at(0)));
            entry.decoded.unwrap().undecoded
        };
        let mut log = LogReader::new();
        log.read(&record(0, PdPort::Plug, capabilities.clone()), at(0));
        assert_eq!(undecoded(&mut log, PdPort::Plug), None);
        let missing = Some(super::super::Undecoded::NoCapabilities);
        assert_eq!(undecoded(&mut log, PdPort::Host), missing);
        log.read(&record(0, PdPort::Plug, PdEventOwned::HardResetRx), at(0));
        assert_eq!(undecoded(&mut log, PdPort::Plug), missing);
        log.read(&record(0, PdPort::Plug, capabilities), at(0));
        log.gap();
        assert_eq!(undecoded(&mut log, PdPort::Plug), missing);
    }

    #[test]
    fn debug_sops_keep_their_names() {
        assert_eq!(Sop::from(PdSop::SopPrimeDebug), Sop::SopPrimeDebug);
        assert_eq!(
            Sop::from(PdSop::SopDoublePrimeDebug),
            Sop::SopDoublePrimeDebug
        );
    }
}
