//! The sink's side of a USB PD contract as a state machine without registers, clock or port: messages, times and VBUS
//! go in ([`Event`]), what to do next comes out ([`Action`]). The plug reads a charger with it (`plug.pd.caps`,
//! CLI-25); the receptacle can run the same one (API-23).
//!
//! It is not usbpd's sink engine, which needs 9.4 KiB of flash. The source on the plug stays on usbpd, and the tests in
//! `tests/it/pd_sink.rs` run the two against each other.
//!
//! The caller keeps one loop: do the [`Action`], give what came of it to [`Sink::step`], do the next one. Only while it
//! listens may something else than the answer to an action come in. Every wait has an end, so the loop ends whatever
//! the charger sends, except after a contract, which lasts until something happens.
//!
//! | Phase | Waits for | Then |
//! |---|---|---|
//! | [`Phase::Attach`] | VBUS | [`End::NoVbus`] |
//! | [`Phase::Capabilities`] | Source_Capabilities | Hard Reset, [`End::NoPd`] after the last one |
//! | [`Phase::Response`] | Accept, Reject or Wait | Hard Reset |
//! | [`Phase::Supply`] | PS_RDY | Hard Reset |
//! | [`Phase::Ready`] | nothing: the contract holds | |
//! | [`Phase::SoftReset`] | Accept of the Soft_Reset | Hard Reset |
//! | [`Phase::VbusBack`] | VBUS after a Hard Reset | [`End::Disconnected`] |
//!
//! Times are of USB PD 3.2 table 6.68 and 7.24. A message that is too short for what its header says is dropped without
//! a GoodCRC, so the charger sends it again.

use super::safety::{RECEPTACLE_MAX_PERCENT, check_request};
use super::{TxOutcome, VSAFE5V_MAX_MV};
use crate::plug_sink::{OFF_MV, ON_MV};

/// tReceive (0.9 to 1.1 ms): the GoodCRC of a message sent is there by then, µs.
pub const GOOD_CRC_US: u64 = 1_100;
/// tSenderResponse (27 to 33 ms), µs.
pub const RESPONSE_US: u64 = 30_000;
/// tTypeCSinkWaitCap (310 to 620 ms), µs.
pub const CAPABILITIES_US: u64 = 620_000;
/// tPSTransition for SPR (450 to 550 ms), µs.
pub const SUPPLY_US: u64 = 550_000;
/// The capabilities after a Hard Reset while VBUS stays on, µs: tPSHardReset and tSafe0V (35 and 650 ms) must have
/// passed before "VBUS never went off" is true.
pub const RESET_US: u64 = 800_000;
/// VBUS back after a Hard Reset took it away, µs: tSrcRecover and tSrcTurnOn (1 s and 275 ms), and as much again for a
/// slow charger.
pub const VBUS_BACK_US: u64 = 2_500_000;
/// nRetryCount of PD 3.x and the first try.
pub const TRIES: u8 = 3;
/// nHardResetCount, sent and received together.
pub const HARD_RESETS_MAX: u8 = 2;
/// Requests a charger may refuse before the machine takes it for an answer.
pub const REFUSALS_MAX: u8 = 3;
/// The most objects a message has.
pub const OBJECTS_MAX: usize = 7;

/// Message types: control messages without objects, data messages with.
mod kind {
    pub const GOOD_CRC: u16 = 1;
    pub const ACCEPT: u16 = 3;
    pub const REJECT: u16 = 4;
    pub const PING: u16 = 5;
    pub const PS_RDY: u16 = 6;
    pub const GET_SINK_CAP: u16 = 8;
    pub const WAIT: u16 = 12;
    pub const SOFT_RESET: u16 = 13;
    pub const NOT_SUPPORTED: u16 = 16;

    pub const SOURCE_CAPABILITIES: u16 = 1;
    pub const REQUEST: u16 = 2;
    pub const BIST: u16 = 3;
    pub const SINK_CAPABILITIES: u16 = 4;
    pub const VENDOR_DEFINED: u16 = 15;
}

/// The header fields the machine reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Header(u16);

impl Header {
    fn kind(self) -> u16 {
        self.0 & 0x1F
    }

    /// Specification revision: 0 is 1.0, 1 is 2.0, 2 is 3.x.
    fn revision(self) -> u16 {
        (self.0 >> 6) & 3
    }

    fn id(self) -> u8 {
        ((self.0 >> 9) & 7) as u8
    }

    fn objects(self) -> usize {
        usize::from((self.0 >> 12) & 7)
    }

    fn extended(self) -> bool {
        self.0 >> 15 != 0
    }

    fn control(self, kind: u16) -> bool {
        !self.extended() && self.objects() == 0 && self.kind() == kind
    }
}

/// A message to send: a header and at most one object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Message {
    /// Only the header.
    Control([u8; 2]),
    /// The header and an object.
    Data([u8; 6]),
}

impl Message {
    /// From a sink that is the UFP. `revision` as in the header.
    fn new(kind: u16, revision: u16, id: u8, object: Option<u32>) -> Self {
        let objects = u16::from(object.is_some());
        let header = kind | (revision << 6) | (u16::from(id) << 9) | (objects << 12);
        let [h0, h1] = header.to_le_bytes();
        match object.map(u32::to_le_bytes) {
            Some([o0, o1, o2, o3]) => Message::Data([h0, h1, o0, o1, o2, o3]),
            None => Message::Control([h0, h1]),
        }
    }

    /// As on the wire, without the CRC.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Message::Control(bytes) => bytes,
            Message::Data(bytes) => bytes,
        }
    }

    fn header(&self) -> Header {
        let (Message::Control([h0, h1]) | Message::Data([h0, h1, ..])) = *self;
        Header(u16::from_le_bytes([h0, h1]))
    }
}

/// What the sink asks a charger for. A value, so that a caller may ask for more than the reading of the offers does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Request {
    /// A fixed supply of exactly this voltage, mV.
    pub voltage_mv: i32,
    /// The current, mA; less where the charger offers less.
    pub current_ma: u16,
}

impl Request {
    /// The least a charger is asked for: 5 V at 100 mA.
    pub const SMALLEST: Request = Request {
        voltage_mv: 5_000,
        current_ma: 100,
    };

    /// VBUS above this is not what was asked for, mV: vSafe5V's maximum, 5 % above a higher voltage.
    pub const fn vbus_max_mv(&self) -> i32 {
        if self.voltage_mv <= 5_000 {
            VSAFE5V_MAX_MV
        } else {
            self.voltage_mv / 100 * RECEPTACLE_MAX_PERCENT
        }
    }

    /// The request object for the fixed supply in `offers` that fits. `None`: there is none, or the voltage is one no
    /// role may ask for.
    fn object(&self, offers: &[u32]) -> Option<u32> {
        check_request(self.voltage_mv).ok()?;
        let fits = |o: &u32| *o >> 30 == 0 && ((*o >> 10) & 0x3FF) as i32 * 50 == self.voltage_mv;
        let at = offers.iter().position(fits)?;
        let max = offers.get(at)? & 0x3FF;
        let current = u32::from(self.current_ma / 10).min(max);
        // no USB suspend, bit 24; the operating and the maximum current are the same
        Some(((at as u32 + 1) << 28) | (1 << 24) | (current << 10) | current)
    }

    /// The same as the one object of Sink_Capabilities.
    fn sink_object(&self) -> u32 {
        ((self.voltage_mv as u32 / 50) << 10) | u32::from(self.current_ma / 10)
    }
}

/// What happened since the last step.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event<'a> {
    /// The time of [`Action::Listen`] has come. Any earlier one changes nothing.
    Timer,
    /// A message with a good CRC, sent to a port (SOP).
    Received(&'a [u8]),
    /// How the message or the Hard Reset of the last action went out.
    Sent(TxOutcome),
    /// The charger's Hard Reset while listening.
    HardReset,
    /// VBUS as measured. The first one from [`ON_MV`] up means that the charger is there.
    Vbus { mv: i32 },
}

/// What the caller does next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Send this, then answer with [`Event::Sent`].
    Send(Message),
    /// Send a Hard Reset, then answer with [`Event::Sent`].
    HardReset,
    /// Listen until something comes in, at most until this time.
    Listen { until_us: u64 },
    /// It is over: the machine takes no more events.
    End(End),
}

/// How it ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum End {
    /// No VBUS came: no charger, or one that does not see the sink.
    NoVbus,
    /// VBUS, but no capabilities, not even after Hard Resets: a charger without PD.
    NoPd,
    /// The charger offered, and refused the request each time.
    Refused,
    /// The charger offers no fixed supply of the voltage asked for.
    NoFit,
    /// The charger offered, but did not finish the exchange.
    NoAnswer,
    /// VBUS went off without a Hard Reset, or did not come back after one.
    Disconnected,
    /// VBUS above what was asked for, mV.
    OverVoltage { mv: i32 },
}

/// Where the exchange stands. The table at the top of this module has what each one waits for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Attach,
    Capabilities,
    Response,
    Supply,
    Ready,
    SoftReset,
    VbusBack,
}

/// What the caller is sending.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sending {
    Nothing,
    /// The GoodCRC of the message in the inbox, which is read once it is out.
    GoodCrc,
    /// [`Sink::outgoing`].
    Message,
    HardReset,
}

/// A message of the machine until its GoodCRC.
#[derive(Clone, Copy, Debug)]
struct Outgoing {
    message: Message,
    tries: u8,
    /// When the GoodCRC is overdue.
    until_us: u64,
}

/// The state machine. See the module's text.
#[derive(Clone, Debug)]
pub struct Sink {
    request: Request,
    phase: Phase,
    /// The end of the phase's wait.
    until_us: u64,
    /// How long all of it may take from VBUS on.
    run_us: u64,
    /// The end of that time.
    limit_us: u64,
    sending: Sending,
    outgoing: Option<Outgoing>,
    /// MessageIDCounter.
    tx_id: u8,
    /// The MessageID of the last message taken.
    rx_id: Option<u8>,
    /// The revision both sides speak, as in the header.
    revision: u16,
    inbox: (Header, [u32; OBJECTS_MAX]),
    offers: [u32; OBJECTS_MAX],
    offers_len: usize,
    vbus: bool,
    /// A Hard Reset is under way: VBUS may go off.
    resetting: bool,
    contract: bool,
    hard_resets: u8,
    refusals: u8,
    ignored: u16,
}

impl Sink {
    /// A sink that shows Rd from `now_us` on: waits `wait_us` for VBUS, and then has `run_us` for all of the rest up to
    /// the contract.
    pub const fn new(request: Request, now_us: u64, wait_us: u64, run_us: u64) -> Self {
        Sink {
            request,
            phase: Phase::Attach,
            until_us: now_us.saturating_add(wait_us),
            run_us,
            limit_us: u64::MAX,
            sending: Sending::Nothing,
            outgoing: None,
            tx_id: 0,
            rx_id: None,
            revision: 2,
            inbox: (Header(0), [0; OBJECTS_MAX]),
            offers: [0; OBJECTS_MAX],
            offers_len: 0,
            vbus: false,
            resetting: false,
            contract: false,
            hard_resets: 0,
            refusals: 0,
            ignored: 0,
        }
    }

    pub const fn phase(&self) -> Phase {
        self.phase
    }

    /// The objects of the last Source_Capabilities, none before the first.
    pub fn offers(&self) -> &[u32] {
        self.offers.get(..self.offers_len).unwrap_or_default()
    }

    /// The major revision of USB PD the charger speaks, once it has offered: 1, 2 or 3.
    pub fn charger_revision(&self) -> Option<u8> {
        (self.offers_len > 0).then_some(self.revision as u8 + 1)
    }

    /// Received messages dropped as broken.
    pub const fn ignored(&self) -> u16 {
        self.ignored
    }

    /// The first action.
    pub fn start(&self) -> Action {
        self.listen()
    }

    /// Takes what happened at `now_us` and returns what to do next.
    pub fn step(&mut self, now_us: u64, event: Event<'_>) -> Action {
        match event {
            Event::Timer => self.timer(now_us),
            Event::Received(bytes) => self.received(now_us, bytes),
            Event::Sent(outcome) => self.sent(now_us, outcome),
            Event::HardReset => self.hard_reset_received(now_us),
            Event::Vbus { mv } => self.vbus(now_us, mv),
        }
    }

    // out of line: nearly every step ends here (flash)
    #[inline(never)]
    fn listen(&self) -> Action {
        // the wait of the phase stands back until the message sent is through or lost
        let next = self.outgoing.map_or(self.until_us, |o| o.until_us);
        Action::Listen {
            until_us: next.min(self.limit_us),
        }
    }

    #[inline(never)]
    fn enter(&mut self, phase: Phase, until_us: u64) -> Action {
        self.phase = phase;
        self.until_us = until_us;
        self.listen()
    }

    fn vbus(&mut self, now_us: u64, mv: i32) -> Action {
        if mv > self.request.vbus_max_mv() {
            return Action::End(End::OverVoltage { mv });
        }
        if !self.vbus && mv >= ON_MV {
            self.vbus = true;
            if self.limit_us == u64::MAX {
                self.limit_us = now_us.saturating_add(self.run_us);
            }
            if matches!(self.phase, Phase::Attach | Phase::VbusBack) {
                return self.enter(Phase::Capabilities, now_us + CAPABILITIES_US);
            }
        } else if self.vbus && mv < OFF_MV {
            self.vbus = false;
            if !self.resetting {
                return Action::End(End::Disconnected);
            }
            self.outgoing = None;
            return self.enter(Phase::VbusBack, now_us + VBUS_BACK_US);
        }
        self.listen()
    }

    fn timer(&mut self, now_us: u64) -> Action {
        if now_us >= self.limit_us {
            return Action::End(self.gave_up());
        }
        if let Some(o) = self.outgoing {
            if now_us < o.until_us {
                return self.listen();
            }
            if o.tries < TRIES {
                return self.transmit(o);
            }
            self.outgoing = None;
            self.tx_id = (self.tx_id + 1) & 7;
            return if self.phase == Phase::SoftReset {
                self.hard_reset()
            } else {
                self.soft_reset()
            };
        }
        if now_us < self.until_us {
            return self.listen();
        }
        match self.phase {
            Phase::Attach => Action::End(End::NoVbus),
            Phase::VbusBack => Action::End(End::Disconnected),
            Phase::Capabilities if self.refusals > 0 => Action::End(End::Refused),
            Phase::Capabilities | Phase::Response | Phase::Supply | Phase::SoftReset => {
                self.hard_reset()
            }
            Phase::Ready => self.listen(),
        }
    }

    fn gave_up(&self) -> End {
        if self.offers_len == 0 {
            End::NoPd
        } else if self.refusals > 0 {
            End::Refused
        } else {
            End::NoAnswer
        }
    }

    // Resets

    fn soft_reset(&mut self) -> Action {
        self.tx_id = 0;
        self.rx_id = None;
        self.phase = Phase::SoftReset;
        self.until_us = u64::MAX;
        self.send(kind::SOFT_RESET, None)
    }

    fn hard_reset(&mut self) -> Action {
        if self.hard_resets >= HARD_RESETS_MAX {
            return Action::End(self.gave_up());
        }
        self.outgoing = None;
        self.sending = Sending::HardReset;
        Action::HardReset
    }

    fn hard_reset_received(&mut self, now_us: u64) -> Action {
        if self.hard_resets >= HARD_RESETS_MAX {
            return Action::End(self.gave_up());
        }
        self.after_hard_reset(now_us)
    }

    fn after_hard_reset(&mut self, now_us: u64) -> Action {
        self.hard_resets += 1;
        self.sending = Sending::Nothing;
        self.outgoing = None;
        self.tx_id = 0;
        self.rx_id = None;
        self.contract = false;
        if self.phase == Phase::Attach {
            return self.listen();
        }
        if self.limit_us == u64::MAX {
            // out of a contract, into a new exchange
            self.limit_us = now_us.saturating_add(self.run_us);
        }
        self.resetting = true;
        if self.vbus {
            self.enter(Phase::Capabilities, now_us + RESET_US)
        } else {
            self.enter(Phase::VbusBack, now_us + VBUS_BACK_US)
        }
    }

    // Sending

    fn send(&mut self, kind: u16, object: Option<u32>) -> Action {
        self.transmit(Outgoing {
            message: Message::new(kind, self.revision, self.tx_id, object),
            tries: 0,
            until_us: u64::MAX,
        })
    }

    fn transmit(&mut self, mut o: Outgoing) -> Action {
        o.tries += 1;
        self.outgoing = Some(o);
        self.sending = Sending::Message;
        Action::Send(o.message)
    }

    fn sent(&mut self, now_us: u64, outcome: TxOutcome) -> Action {
        let what = core::mem::replace(&mut self.sending, Sending::Nothing);
        if what == Sending::HardReset {
            return self.after_hard_reset(now_us);
        }
        if outcome == TxOutcome::HardReset {
            return self.hard_reset_received(now_us);
        }
        match what {
            // the charger sends a message again when its GoodCRC did not go out
            Sending::GoodCrc if outcome == TxOutcome::Sent => self.read_inbox(now_us),
            // a message that found the line busy is tried again after the same time: something is coming in
            Sending::Message => {
                if let Some(o) = &mut self.outgoing {
                    o.until_us = now_us + GOOD_CRC_US;
                }
                self.listen()
            }
            Sending::GoodCrc | Sending::Nothing | Sending::HardReset => self.listen(),
        }
    }

    /// The outgoing message is with the charger; its answer is due from here on.
    fn delivered(&mut self, now_us: u64) {
        self.tx_id = (self.tx_id + 1) & 7;
        if let Some(o) = self.outgoing.take()
            && matches!(self.phase, Phase::Response | Phase::SoftReset)
            && matches!(o.message.header().kind(), kind::REQUEST | kind::SOFT_RESET)
        {
            self.until_us = now_us + RESPONSE_US;
        }
    }

    // Receiving

    fn received(&mut self, now_us: u64, bytes: &[u8]) -> Action {
        let Some((head, body)) = bytes.split_first_chunk::<2>() else {
            self.ignored = self.ignored.saturating_add(1);
            return self.listen();
        };
        let header = Header(u16::from_le_bytes(*head));
        let (objects, _) = body.as_chunks::<4>();
        if !header.extended() && objects.len() < header.objects() {
            self.ignored = self.ignored.saturating_add(1);
            return self.listen();
        }
        if header.control(kind::GOOD_CRC) {
            if self.outgoing.is_some() && header.id() == self.tx_id {
                self.delivered(now_us);
            }
            return self.listen();
        }
        self.inbox = (header, [0; OBJECTS_MAX]);
        for (to, from) in self.inbox.1.iter_mut().zip(objects) {
            *to = u32::from_le_bytes(*from);
        }
        self.sending = Sending::GoodCrc;
        Action::Send(Message::new(
            kind::GOOD_CRC,
            header.revision(),
            header.id(),
            None,
        ))
    }

    /// The message in the inbox, whose GoodCRC is out.
    fn read_inbox(&mut self, now_us: u64) -> Action {
        let (header, objects) = self.inbox;
        if header.control(kind::SOFT_RESET) {
            self.outgoing = None;
            self.tx_id = 0;
            self.rx_id = None;
            self.phase = Phase::Capabilities;
            self.until_us = now_us + CAPABILITIES_US;
            return self.send(kind::ACCEPT, None);
        }
        if self.rx_id == Some(header.id()) {
            return self.listen();
        }
        self.rx_id = Some(header.id());
        if self.outgoing.is_some() {
            // the charger went on, so it has the message and only its GoodCRC was lost
            self.delivered(now_us);
        }
        if header.extended() {
            self.not_supported()
        } else if header.objects() > 0 {
            self.data_message(header, &objects)
        } else {
            self.control_message(now_us, header.kind())
        }
    }

    fn data_message(&mut self, header: Header, objects: &[u32; OBJECTS_MAX]) -> Action {
        match header.kind() {
            kind::SOURCE_CAPABILITIES => {
                self.offers = *objects;
                self.offers_len = header.objects();
                self.revision = header.revision().min(2);
                self.resetting = false;
                let Some(object) = self.request.object(self.offers()) else {
                    return Action::End(End::NoFit);
                };
                self.phase = Phase::Response;
                self.until_us = u64::MAX;
                self.send(kind::REQUEST, Some(object))
            }
            kind::BIST => self.listen(),
            // PD 2.0 ignores what it does not know of these
            kind::VENDOR_DEFINED if self.revision < 2 => self.listen(),
            _ => self.not_supported(),
        }
    }

    fn control_message(&mut self, now_us: u64, kind: u16) -> Action {
        match (kind, self.phase) {
            (kind::ACCEPT, Phase::Response) => self.enter(Phase::Supply, now_us + SUPPLY_US),
            (kind::ACCEPT, Phase::SoftReset) => {
                self.enter(Phase::Capabilities, now_us + CAPABILITIES_US)
            }
            (kind::PS_RDY, Phase::Supply) => {
                self.contract = true;
                self.hard_resets = 0;
                self.refusals = 0;
                self.limit_us = u64::MAX;
                self.enter(Phase::Ready, u64::MAX)
            }
            (kind::REJECT | kind::WAIT | kind::NOT_SUPPORTED, Phase::Response) => {
                self.refused(now_us)
            }
            // an answer to nothing asked: the waits above end what goes wrong with it
            (
                kind::ACCEPT
                | kind::REJECT
                | kind::WAIT
                | kind::PS_RDY
                | kind::NOT_SUPPORTED
                | kind::PING,
                _,
            ) => self.listen(),
            (kind::GET_SINK_CAP, _) => {
                self.send(kind::SINK_CAPABILITIES, Some(self.request.sink_object()))
            }
            _ => self.not_supported(),
        }
    }

    /// The charger may offer again after a Reject or a Wait; the contract there was still holds.
    fn refused(&mut self, now_us: u64) -> Action {
        if self.contract {
            return self.enter(Phase::Ready, u64::MAX);
        }
        self.refusals += 1;
        if self.refusals >= REFUSALS_MAX {
            return Action::End(End::Refused);
        }
        self.enter(Phase::Capabilities, now_us + CAPABILITIES_US)
    }

    #[inline(never)]
    fn not_supported(&mut self) -> Action {
        let kind = if self.revision < 2 {
            kind::REJECT
        } else {
            kind::NOT_SUPPORTED
        };
        self.send(kind, None)
    }
}

#[cfg(test)]
mod tests;
