//! The board's PD sink (`portwright_board::pd::sink`) against usbpd's source engine, which the firmware runs on the
//! plug: two codes written apart must agree on a contract. The line between them, its delays and the clock are
//! simulated, so every run is the same.

use core::cell::{Cell, RefCell};
use core::future::{Future, poll_fn};
use core::pin::pin;
use core::task::{Context, Poll, Waker};
use std::collections::VecDeque;
use std::rc::Rc;

use portwright_board::pd::TxOutcome;
use portwright_board::pd::sink::{Action, End, Event, Phase, Request, Sink};
use usbpd::protocol_layer::message::data::request::PowerSource;
use usbpd::protocol_layer::message::data::source_capabilities::{
    FixedSupply, PowerDataObject, SourceCapabilities,
};
use usbpd::source::device_policy_manager::{
    CapabilityResponse, DevicePolicyManager, DrpDevicePolicyManager, SourceDpm,
};
use usbpd::source::policy_engine::Source;
use usbpd::timers::Timer;
use usbpd::vdm::VdmDevicePolicyManager;
use usbpd_traits::{Driver, DriverRxError, DriverTxError, RxFrame, Sop};

/// Time a message is on the line, µs: a GoodCRC takes about 0.3 ms at 300 kBd.
const FRAME_US: u64 = 300;
/// VBUS is off this long after a Hard Reset, µs.
const VBUS_OFF_US: u64 = 800_000;
const VBUS_MV: i32 = 5_100;

thread_local! {
    /// The simulated time, µs, and the next time a source future waits for. Each test runs in a thread of its own.
    static NOW: Cell<u64> = const { Cell::new(0) };
    static NEXT: Cell<u64> = const { Cell::new(u64::MAX) };
}

fn now() -> u64 {
    NOW.get()
}

async fn until(at_us: u64) {
    poll_fn(|_| {
        if now() >= at_us {
            Poll::Ready(())
        } else {
            NEXT.set(NEXT.get().min(at_us));
            Poll::Pending
        }
    })
    .await;
}

struct SimTimer;

impl Timer for SimTimer {
    async fn after_millis(milliseconds: u64) {
        until(now() + milliseconds * 1_000).await;
    }
}

#[derive(Clone, Debug)]
enum OnLine {
    Message(Vec<u8>),
    HardReset,
}

/// What both sides share.
#[derive(Default)]
struct Line {
    to_sink: VecDeque<(u64, OnLine)>,
    to_source: VecDeque<(u64, OnLine)>,
    /// Messages so far, both ways, and the one of them that is lost.
    sent: usize,
    lose: Option<usize>,
    /// Bytes the source hears right after the message of this number.
    damaged: Option<(usize, Vec<u8>)>,
    vbus_off_until: u64,
    /// The object of the Request the source took.
    asked: Option<u32>,
}

impl Line {
    /// Puts a message on the line; the lost one never arrives.
    fn put(&mut self, sink: bool, what: OnLine) {
        let number = self.sent;
        self.sent += 1;
        let at = now() + FRAME_US;
        if self.lose != Some(number) {
            let queue = if sink {
                &mut self.to_source
            } else {
                &mut self.to_sink
            };
            queue.push_back((at, what));
        }
        if let Some((_, bytes)) = self.damaged.take_if(|(after, _)| *after == number) {
            self.to_source.push_back((at, OnLine::Message(bytes)));
        }
    }

    fn vbus_mv(&self) -> i32 {
        if now() < self.vbus_off_until {
            0
        } else {
            VBUS_MV
        }
    }
}

type Shared = Rc<RefCell<Line>>;

struct SourcePhy(Shared);

impl Driver for SourcePhy {
    async fn wait_for_vbus(&mut self) {
        let at = self.0.borrow().vbus_off_until;
        until(at).await;
    }

    async fn receive(&mut self, buffer: &mut [u8]) -> Result<RxFrame, DriverRxError> {
        let at = poll_fn(|_| match self.0.borrow().to_source.front() {
            Some((at, _)) => Poll::Ready(*at),
            None => Poll::Pending,
        })
        .await;
        until(at).await;
        let taken = self.0.borrow_mut().to_source.pop_front();
        match taken {
            Some((_, OnLine::Message(m))) => {
                buffer[..m.len()].copy_from_slice(&m);
                Ok(RxFrame {
                    sop: Sop::Sop,
                    len: m.len(),
                })
            }
            _ => Err(DriverRxError::HardReset),
        }
    }

    async fn transmit(&mut self, _: Sop, data: &[u8]) -> Result<(), DriverTxError> {
        self.0
            .borrow_mut()
            .put(false, OnLine::Message(data.to_vec()));
        until(now() + FRAME_US).await;
        Ok(())
    }

    async fn transmit_hard_reset(&mut self) -> Result<(), DriverTxError> {
        self.0.borrow_mut().put(false, OnLine::HardReset);
        until(now() + FRAME_US).await;
        Ok(())
    }
}

struct Charger {
    line: Shared,
    offers: Vec<PowerDataObject>,
    answer: CapabilityResponse,
}

impl SourceDpm for Charger {}
impl DrpDevicePolicyManager for Charger {}
impl VdmDevicePolicyManager for Charger {}

impl DevicePolicyManager for Charger {
    fn source_capabilities(&mut self) -> SourceCapabilities {
        SourceCapabilities::new_with_pdos(self.offers.iter().copied().collect())
    }

    async fn evaluate_request(&mut self, request: &PowerSource) -> CapabilityResponse {
        if let PowerSource::FixedVariableSupply(r) = request {
            self.line.borrow_mut().asked = Some(r.0);
        }
        self.answer
    }

    async fn transition_power(&mut self, _: &PowerSource) -> Result<(), ()> {
        until(now() + 30_000).await;
        Ok(())
    }

    async fn hard_reset(&mut self) -> Result<(), ()> {
        self.line.borrow_mut().vbus_off_until = now() + VBUS_OFF_US;
        Ok(())
    }
}

/// 5 V 3 A, 9 V 3 A and 15 V 2 A.
fn offers() -> Vec<PowerDataObject> {
    [(100, 300), (180, 300), (300, 200)]
        .map(|(v, i)| {
            PowerDataObject::FixedSupply(
                FixedSupply::default()
                    .with_raw_voltage(v)
                    .with_raw_max_current(i),
            )
        })
        .to_vec()
}

struct Outcome {
    sink: Sink,
    end: Option<End>,
    line: Shared,
}

/// Runs both until the sink ends or has held a contract for a second.
fn run(answer: CapabilityResponse, lose: Option<usize>) -> Outcome {
    run_on(
        answer,
        Line {
            lose,
            ..Line::default()
        },
    )
}

fn run_on(answer: CapabilityResponse, line: Line) -> Outcome {
    NOW.set(0);
    let line: Shared = Rc::new(RefCell::new(line));
    let charger = Charger {
        line: line.clone(),
        offers: offers(),
        answer,
    };
    let mut source: Source<_, SimTimer, _> = Source::new(SourcePhy(line.clone()), charger, false);
    let mut source = pin!(source.run());
    let mut source_done = false;

    let mut sink = Sink::new(Request::SMALLEST, 0, 1_000_000, 8_000_000);
    let mut action = sink.start();
    // when the message the sink sends is out
    let mut sending_until = None;
    let mut vbus_mv = 0;
    let mut ready_since = None;
    let end = loop {
        assert!(now() < 20_000_000, "no end, {:?}", sink.phase());
        NEXT.set(u64::MAX);
        if !source_done {
            let mut cx = Context::from_waker(Waker::noop());
            source_done = source.as_mut().poll(&mut cx).is_ready();
        }
        match (sink.phase() == Phase::Ready, ready_since) {
            (false, _) => ready_since = None,
            (true, None) => ready_since = Some(now()),
            (true, Some(at)) if now() >= at + 1_000_000 => break None,
            _ => {}
        }
        let mut next = NEXT.get().min(now() + 10_000);
        match action {
            Action::End(end) => break Some(end),
            Action::Send(_) | Action::HardReset => match sending_until {
                None => {
                    let what = match action {
                        Action::Send(m) => OnLine::Message(m.as_bytes().to_vec()),
                        _ => OnLine::HardReset,
                    };
                    line.borrow_mut().put(true, what);
                    sending_until = Some(now() + FRAME_US);
                    // the source sees the new message before time goes on
                    continue;
                }
                Some(at) if now() >= at => {
                    sending_until = None;
                    action = sink.step(now(), Event::Sent(TxOutcome::Sent));
                    continue;
                }
                Some(at) => next = next.min(at),
            },
            Action::Listen { until_us } => {
                let measured = line.borrow().vbus_mv();
                if measured != vbus_mv {
                    vbus_mv = measured;
                    action = sink.step(now(), Event::Vbus { mv: vbus_mv });
                    continue;
                }
                let arrived = {
                    let mut line = line.borrow_mut();
                    match line.to_sink.front() {
                        Some((at, _)) if *at <= now() => line.to_sink.pop_front(),
                        Some((at, _)) => {
                            next = next.min(*at);
                            None
                        }
                        None => None,
                    }
                };
                if let Some((_, what)) = arrived {
                    action = match &what {
                        OnLine::Message(m) => sink.step(now(), Event::Received(m)),
                        OnLine::HardReset => sink.step(now(), Event::HardReset),
                    };
                    continue;
                }
                if now() >= until_us {
                    action = sink.step(now(), Event::Timer);
                    continue;
                }
                next = next.min(until_us);
            }
        }
        NOW.set(next.max(now() + 1));
    };
    Outcome { sink, end, line }
}

fn raw() -> Vec<u32> {
    offers().iter().map(PowerDataObject::to_raw).collect()
}

#[test]
fn both_agree_on_5v_at_100ma() {
    let out = run(CapabilityResponse::Accept, None);
    assert_eq!(out.end, None, "a contract that holds");
    assert_eq!(out.sink.offers(), raw());
    assert_eq!(out.sink.charger_revision(), Some(3));
    let asked = out.line.borrow().asked.expect("a Request");
    assert_eq!(asked >> 28, 1, "the 5 V object");
    assert_eq!((asked & 0x3FF, (asked >> 10) & 0x3FF), (10, 10), "100 mA");
    // capabilities, Request, Accept, PS_RDY, each with its GoodCRC
    assert_eq!(out.line.borrow().sent, 8);
}

#[test]
fn any_one_lost_message_is_made_up_for() {
    for lost in 0..8 {
        let out = run(CapabilityResponse::Accept, Some(lost));
        assert_eq!(out.end, None, "message {lost} lost");
        assert_eq!(out.sink.offers(), raw(), "message {lost} lost");
    }
}

/// The device on the plug may send any bytes (API-30): these made usbpd 100.0.0 panic. They get no GoodCRC, and the
/// contract comes and holds as without them.
#[test]
fn a_damaged_frame_leaves_the_source_running() {
    let frames: [&[u8]; 3] = [
        // an extended message without its extended header
        &[0x57, 0x86],
        // Extended_Control with 0 data bytes, unchunked and chunked
        &[0x90, 0x90, 0x00, 0x00, 0x00, 0x00],
        &[0x90, 0x90, 0x00, 0x80, 0x00, 0x00],
    ];
    for frame in frames {
        for after in 0..8 {
            let out = run_on(
                CapabilityResponse::Accept,
                Line {
                    damaged: Some((after, frame.to_vec())),
                    ..Line::default()
                },
            );
            let case = format!("{frame:02x?} after message {after}");
            assert_eq!(out.end, None, "{case}");
            assert_eq!(out.sink.offers(), raw(), "{case}");
            let line = out.line.borrow();
            assert!(
                line.damaged.is_none() && line.to_source.is_empty(),
                "{case}: not heard"
            );
            assert_eq!(line.sent, 8, "{case}");
        }
    }
}

#[test]
fn a_refusing_charger_still_shows_its_offers() {
    for answer in [CapabilityResponse::Reject, CapabilityResponse::Wait] {
        let out = run(answer, None);
        assert_eq!(out.end, Some(End::Refused), "{answer:?}");
        assert_eq!(out.sink.offers(), raw(), "{answer:?}");
    }
}
