//! What a charger on the plug offers (`plug.pd.caps`, API-24): Portwright as a PD sink on the plug's A5, while the computer
//! stays on the receptacle. The messages are `portwright_board::pd::sink`, the rules around them (the switch held open,
//! the board that comes to live from the charger) `portwright_board::pd::session`; [`power`] keeps the session.
//!
//! [`start`] takes the plug and wakes `pd_task`, whose executor answers a message in time ([`super`]). It shows Rd, does
//! what the state machine says, and ends by itself: with the contract, with an [`End`], or when the board loses the
//! computer's supply. Then Rd goes off, the charger takes its VBUS away, and the server sends the answer
//! ([`take_done`]). Every message goes into the log ring, as the source's do.

use crate::taken::taken;
use core::pin::pin;

use cnt::cnt;
use defmt::info;
use embassy_futures::select::{Either, select};
use embassy_stm32::pac::ucpd::vals::Phyccsel;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Instant, Timer};
use portable_atomic::Ordering;
use portwright_api::PdCapsError;
use portwright_board::pd::session::{LEAVE_US, RUN_US, Report, RpWatch, wait_us};
use portwright_board::pd::sink::{Action, End, Event, Phase, Request, Sink};
use portwright_board::pd::{Kind, MAX_MESSAGE, Record, Route, Sop, TxOutcome, route};
use portwright_board::pins::{Holder, holder_pins};
use ww_si::Second;

use super::phy::{PdPhy, PdPort, RxError, TxError, Ucpd};
use super::{log, log_event, now_us};
use crate::ww::ReplyTo;
use crate::{adc, pins, power, ucpd};

/// How often a waiting exchange looks at VBUS and the CC line, µs: every ADC update (~15 ms) is seen.
const LOOK_US: u64 = 10_000;
/// How often the end looks whether the charger's VBUS is gone, ms.
const LEAVE_POLL_MS: u64 = 20;

/// An accepted call.
pub struct Ask {
    wait_us: u64,
    reply_to: Option<ReplyTo>,
}

static ASK: Signal<CriticalSectionRawMutex, Ask> = Signal::new();
static DONE: Signal<CriticalSectionRawMutex, (Option<ReplyTo>, Report)> = Signal::new();

/// Takes the plug and starts, or says why not. [`take_done`] has the answer later.
pub fn start(wait: &Second, reply_to: Option<ReplyTo>) -> Result<(), PdCapsError> {
    let wait_us = wait_us(wait)?;
    power::start_pd_sink()?;
    ASK.signal(Ask { wait_us, reply_to });
    Ok(())
}

/// The next accepted call, for `pd_task`.
pub async fn wait() -> Ask {
    ASK.wait().await
}

/// A finished reading, to answer.
pub fn take_done() -> Option<(Option<ReplyTo>, Report)> {
    DONE.try_take()
}

/// One reading, from Rd on to the charger's VBUS gone.
pub async fn run(port: &mut PdPort<'_>, ask: Ask) {
    let report = exchange(port, ask.wait_us).await;
    info!(
        "pd sink: {} objects, {} mV, {}",
        report.objects_len, report.vbus_mv, report.end
    );
    let gone_by = now_us() + LEAVE_US;
    while power::pd_sink_holds() && now_us() < gone_by {
        Timer::after_millis(LEAVE_POLL_MS).await;
    }
    DONE.signal((ask.reply_to, report));
    crate::ww::OBSERVE.wake();
}

async fn exchange(port: &mut PdPort<'_>, wait_us: u64) -> Report {
    // the pins are claimed and the switch is held open (`power::start_pd_sink`)
    pins::set_analog(holder_pins(Holder::Ucpd2));
    let (ucpd, rx, tx) = port.on();
    ucpd::PD_SINK_RD.store(true, Ordering::Relaxed);
    // A5 only, as the source (`super::run_attach`)
    ucpd.sink(true);
    let mut run = Exchange {
        sink: Sink::new(Request::SMALLEST, now_us(), wait_us, RUN_US),
        rp: RpWatch::default(),
        vbus_mv: 0,
        attached: false,
    };
    let end = {
        let mut phy = ucpd.pd(rx, tx, Phyccsel::Cc2);
        run.run(&ucpd, &mut phy).await
    };
    power::end_pd_sink(|| {
        drop(ucpd);
        ucpd::PD_SINK_RD.store(false, Ordering::Relaxed);
    });
    if run.attached {
        log_event(portwright_board::pd::Port::Plug, Kind::Detached);
    }
    Report::new(&run.sink, run.rp.rp(), run.vbus_mv, end)
}

struct Exchange {
    sink: Sink,
    rp: RpWatch,
    /// The highest plug VBUS, mV.
    vbus_mv: i32,
    attached: bool,
}

impl Exchange {
    /// Until the contract (`None`) or the end.
    async fn run(&mut self, ucpd: &Ucpd<'_>, phy: &mut PdPhy<'_>) -> Option<End> {
        let port = phy.port();
        let mut action = self.sink.start();
        loop {
            action = match action {
                Action::End(end) => return Some(end),
                Action::Listen { .. } if self.sink.phase() == Phase::Ready => return None,
                Action::Listen { until_us } => match self.listen(ucpd, phy, until_us).await {
                    Some(next) => next,
                    // the board lives from the charger: what is known by now is the answer
                    None => return Some(End::NoAnswer),
                },
                Action::Send(message) => {
                    let bytes = message.as_bytes();
                    let outcome = sent(phy.transmit(Sop::Sop, bytes).await);
                    let now = now_us();
                    let next = self.sink.step(now, Event::Sent(outcome));
                    let sop = Sop::Sop;
                    log(Record::message(now, port, Kind::Tx { sop, outcome }, bytes));
                    next
                }
                Action::HardReset => {
                    let outcome = sent(phy.transmit_hard_reset().await);
                    log_event(port, Kind::HardResetTx);
                    self.sink.step(now_us(), Event::Sent(outcome))
                }
            };
        }
    }

    /// Listens until the state machine wants something else. `None`: the exchange has to end.
    async fn listen(
        &mut self,
        ucpd: &Ucpd<'_>,
        phy: &mut PdPhy<'_>,
        mut until_us: u64,
    ) -> Option<Action> {
        let port = phy.port();
        let mut buf = [0; MAX_MESSAGE];
        let received = {
            // one receive over all looks: a dropped one loses the message on the line
            let mut receive = pin!(phy.receive(&mut buf));
            loop {
                let look_us = until_us.min(now_us() + LOOK_US);
                let look = Timer::at(Instant::from_micros(look_us));
                match select(receive.as_mut(), look).await {
                    Either::First(received) => break received,
                    Either::Second(()) => {}
                }
                if power::pd_sink_takes_over() {
                    return None;
                }
                match self.look(ucpd, port) {
                    Action::Listen { until_us: next } => until_us = next,
                    other => return Some(other),
                }
            }
        };
        let now = now_us();
        let none: &[u8] = &[];
        let (kind, frame, event) = match received {
            Ok((sop, len)) => {
                let frame = taken(&buf, len);
                let event = match route(sop) {
                    Route::Engine => Event::Received(frame),
                    Route::Cable => {
                        cnt!(pd_rx_cable: u32);
                        Event::Timer
                    }
                };
                (Kind::Rx { sop }, frame, event)
            }
            Err(RxError::HardReset) => (Kind::HardResetRx, none, Event::HardReset),
            Err(RxError::CableReset) => (Kind::CableResetRx, none, Event::Timer),
            Err(RxError::Crc | RxError::Overrun | RxError::OrderedSet) => {
                cnt!(pd_sink_rx_discarded: u32);
                (Kind::RxDiscarded, none, Event::Timer)
            }
        };
        log(Record::message(now, port, kind, frame));
        Some(self.sink.step(now, event))
    }

    /// VBUS, the Rp and the time.
    #[inline(never)]
    fn look(&mut self, ucpd: &Ucpd<'_>, port: portwright_board::pd::Port) -> Action {
        if self.sink.offers().is_empty() {
            self.rp.look(ucpd.vstate().1 as u8);
        }
        let now = now_us();
        if let Some(r) = adc::latest() {
            // the average of the update: the peak also has the overshoot of a VBUS that comes up into the plug
            let mv = i32::from(r.vbus_plug_mv);
            self.vbus_mv = self.vbus_mv.max(mv);
            let next = self.sink.step(now, Event::Vbus { mv });
            if !self.attached && self.sink.phase() != Phase::Attach {
                self.attached = true;
                log_event(port, Kind::Attached { cc2: false });
            }
            if !matches!(next, Action::Listen { .. }) {
                return next;
            }
        }
        self.sink.step(now, Event::Timer)
    }
}

fn sent(result: Result<(), TxError>) -> TxOutcome {
    match result {
        Ok(()) => TxOutcome::Sent,
        Err(TxError::Discarded) => TxOutcome::Discarded,
        Err(TxError::HardReset) => TxOutcome::HardReset,
    }
}
