extern crate std;

use std::vec::Vec;

use super::*;

const V5: i32 = 5_100;
const WAIT_US: u64 = 10_000_000;
const RUN_US: u64 = 8_000_000;

const PD3: u16 = 2;
const PD2: u16 = 1;

/// 5 V 3 A, 9 V 3 A, 20 V 2.25 A, PPS 3.3 to 11 V 5 A.
const OFFERS: [u32; 4] = [
    (100 << 10) | 300,
    (180 << 10) | 300,
    (400 << 10) | 225,
    (0b11 << 30) | (110 << 17) | (33 << 8) | 100,
];

/// A message as a charger (source, DFP) sends it.
fn frame(kind: u16, revision: u16, id: u8, objects: &[u32]) -> Vec<u8> {
    let header = kind
        | (1 << 5)
        | (revision << 6)
        | (1 << 8)
        | (u16::from(id) << 9)
        | ((objects.len() as u16) << 12);
    let mut out = header.to_le_bytes().to_vec();
    for o in objects {
        out.extend(o.to_le_bytes());
    }
    out
}

/// The machine with its clock and the action it waits on.
struct Bench {
    sink: Sink,
    now: u64,
    action: Action,
    id: u8,
    revision: u16,
}

impl Bench {
    fn new() -> Self {
        let sink = Sink::new(Request::SMALLEST, 0, WAIT_US, RUN_US);
        Bench {
            action: sink.start(),
            sink,
            now: 0,
            id: 0,
            revision: PD3,
        }
    }

    /// With the charger's VBUS on.
    fn attached() -> Self {
        let mut b = Bench::new();
        b.now = 500_000;
        b.step(Event::Vbus { mv: V5 });
        assert_eq!(b.sink.phase(), Phase::Capabilities, "VBUS is on");
        b
    }

    /// Brought to `phase` the way a good charger does it.
    fn at(phase: Phase) -> Self {
        if phase == Phase::Attach {
            return Bench::new();
        }
        let mut b = Bench::attached();
        match phase {
            Phase::Attach | Phase::Capabilities => {}
            Phase::Response => {
                b.offer();
                b.good_crc();
            }
            Phase::Supply => {
                b.offer();
                b.good_crc();
                b.control(kind::ACCEPT);
            }
            Phase::Ready => {
                b.offer();
                b.good_crc();
                b.control(kind::ACCEPT);
                b.control(kind::PS_RDY);
            }
            Phase::SoftReset => {
                b.offer();
                b.lose_message();
                b.good_crc();
            }
            Phase::VbusBack => {
                b.step(Event::HardReset);
                b.step(Event::Vbus { mv: 0 });
            }
        }
        assert_eq!(b.sink.phase(), phase, "the way there");
        b
    }

    fn step(&mut self, event: Event<'_>) -> Action {
        self.now += 10;
        self.action = self.sink.step(self.now, event);
        self.action
    }

    /// Nothing comes in until the time the machine listens to.
    fn silence(&mut self) -> Action {
        let Action::Listen { until_us } = self.action else {
            panic!("not listening: {:?}", self.action);
        };
        assert_ne!(until_us, u64::MAX, "a wait without an end");
        self.now = until_us.max(self.now);
        self.action = self.sink.step(self.now, Event::Timer);
        self.action
    }

    /// The bytes of the action, which went out.
    fn sent(&mut self) -> Vec<u8> {
        let Action::Send(m) = self.action else {
            panic!("not sending: {:?}", self.action);
        };
        let bytes = m.as_bytes().to_vec();
        self.step(Event::Sent(TxOutcome::Sent));
        bytes
    }

    /// The charger's message; the machine must acknowledge it first.
    fn receive(&mut self, bytes: &[u8]) -> Action {
        self.step(Event::Received(bytes));
        let ack = self.sent();
        let header = Header(u16::from_le_bytes([bytes[0], bytes[1]]));
        let ack = Header(u16::from_le_bytes([ack[0], ack[1]]));
        assert!(ack.control(kind::GOOD_CRC), "a GoodCRC first");
        assert_eq!(ack.id(), header.id(), "the id it acknowledges");
        self.action
    }

    fn message(&mut self, kind: u16, objects: &[u32]) -> Action {
        let bytes = frame(kind, self.revision, self.id, objects);
        self.id = (self.id + 1) & 7;
        self.receive(&bytes)
    }

    fn control(&mut self, kind: u16) -> Action {
        self.message(kind, &[])
    }

    fn offer(&mut self) -> Action {
        self.message(kind::SOURCE_CAPABILITIES, &OFFERS)
    }

    /// Sends the machine's message, which the charger acknowledges. Returns its bytes.
    fn good_crc(&mut self) -> Vec<u8> {
        let bytes = self.sent();
        let id = Header(u16::from_le_bytes([bytes[0], bytes[1]])).id();
        self.step(Event::Received(&frame(
            kind::GOOD_CRC,
            self.revision,
            id,
            &[],
        )));
        bytes
    }

    /// The machine's message gets no GoodCRC, however often it is sent. Returns how often.
    fn lose_message(&mut self) -> u8 {
        let Action::Send(message) = self.action else {
            panic!("not sending: {:?}", self.action);
        };
        let mut tries = 0;
        while self.action == Action::Send(message) {
            tries += 1;
            self.sent();
            self.silence();
        }
        tries
    }

    /// After a Hard Reset both sides count from 0.
    fn hard_reset_sent(&mut self) {
        assert_eq!(self.action, Action::HardReset, "a Hard Reset");
        self.id = 0;
        self.step(Event::Sent(TxOutcome::Sent));
    }
}

fn header(bytes: &[u8]) -> Header {
    Header(u16::from_le_bytes([bytes[0], bytes[1]]))
}

fn object(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes[2..6].try_into().expect("one object"))
}

const PHASES: [Phase; 7] = [
    Phase::Attach,
    Phase::Capabilities,
    Phase::Response,
    Phase::Supply,
    Phase::Ready,
    Phase::SoftReset,
    Phase::VbusBack,
];

#[test]
fn reads_the_offers_and_asks_for_5v_at_100ma() {
    let mut b = Bench::attached();
    b.offer();
    assert_eq!(b.sink.offers(), OFFERS);
    assert_eq!(b.sink.charger_revision(), Some(3));
    let request = b.good_crc();
    assert_eq!(header(&request).kind(), kind::REQUEST);
    assert_eq!(header(&request).revision(), PD3);
    // object 1, no USB suspend, 100 mA operating and maximum
    assert_eq!(object(&request), 0x1100_280A);
    b.control(kind::ACCEPT);
    assert_eq!(b.sink.phase(), Phase::Supply);
    assert_eq!(
        b.control(kind::PS_RDY),
        Action::Listen { until_us: u64::MAX },
        "the contract has no end"
    );
    assert_eq!(b.sink.phase(), Phase::Ready);
}

#[test]
fn answers_in_the_revision_of_the_charger() {
    for (revision, major) in [(0, 1), (PD2, 2), (PD3, 3), (3, 3)] {
        let mut b = Bench::attached();
        b.revision = revision;
        b.offer();
        assert_eq!(b.sink.charger_revision(), Some(major));
        assert_eq!(header(&b.good_crc()).revision(), revision.min(PD3));
    }
}

#[test]
fn a_request_is_a_value() {
    let ask = |voltage_mv, current_ma| {
        Request {
            voltage_mv,
            current_ma,
        }
        .object(&OFFERS)
    };
    assert_eq!(
        ask(9_000, 2_000),
        Some((2 << 28) | (1 << 24) | (200 << 10) | 200)
    );
    // no more than the charger has
    assert_eq!(
        ask(20_000, 3_000),
        Some((3 << 28) | (1 << 24) | (225 << 10) | 225)
    );
    assert_eq!(ask(12_000, 100), None, "not offered");
    assert_eq!(
        Request {
            voltage_mv: 28_000,
            current_ma: 100
        }
        .object(&[(560 << 10) | 300]),
        None,
        "above 20 V no role asks"
    );
    assert_eq!(Request::SMALLEST.vbus_max_mv(), 5_500);
}

#[test]
fn a_charger_without_the_voltage_ends_it() {
    let mut b = Bench::attached();
    assert_eq!(
        b.message(kind::SOURCE_CAPABILITIES, &OFFERS[1..]),
        Action::End(End::NoFit)
    );
}

#[test]
fn no_vbus_ends_after_the_wait() {
    let mut b = Bench::new();
    assert_eq!(b.action, Action::Listen { until_us: WAIT_US });
    // what an open side reads through the diodes
    assert_eq!(
        b.step(Event::Vbus { mv: 2_200 }),
        Action::Listen { until_us: WAIT_US }
    );
    assert_eq!(b.silence(), Action::End(End::NoVbus));
}

#[test]
fn a_charger_without_pd_gets_two_hard_resets() {
    let mut b = Bench::attached();
    let start = b.now;
    for _ in 0..HARD_RESETS_MAX {
        b.silence();
        b.hard_reset_sent();
    }
    assert_eq!(b.silence(), Action::End(End::NoPd));
    assert!(b.now - start < 3_000_000, "within 3 s");
}

#[test]
fn a_hard_reset_may_take_vbus_away() {
    let mut b = Bench::attached();
    b.silence();
    b.hard_reset_sent();
    b.step(Event::Vbus { mv: 100 });
    assert_eq!(b.sink.phase(), Phase::VbusBack);
    b.now += 1_200_000;
    b.step(Event::Vbus { mv: V5 });
    b.offer();
    b.good_crc();
    b.control(kind::ACCEPT);
    b.control(kind::PS_RDY);
    assert_eq!(b.sink.phase(), Phase::Ready);
}

#[test]
fn vbus_that_stays_away_after_a_hard_reset_ends_it() {
    let mut b = Bench::at(Phase::VbusBack);
    assert_eq!(b.silence(), Action::End(End::Disconnected));
}

#[test]
fn a_hard_reset_of_the_charger_counts() {
    let mut b = Bench::at(Phase::Supply);
    for _ in 0..HARD_RESETS_MAX {
        assert!(matches!(b.step(Event::HardReset), Action::Listen { .. }));
    }
    assert_eq!(b.step(Event::HardReset), Action::End(End::NoAnswer));
}

#[test]
fn a_hard_reset_out_of_a_contract_starts_again() {
    let mut b = Bench::at(Phase::Ready);
    b.step(Event::HardReset);
    b.id = 0;
    assert_eq!(b.sink.phase(), Phase::Capabilities);
    b.step(Event::Vbus { mv: 0 });
    b.step(Event::Vbus { mv: V5 });
    b.offer();
    assert_eq!(header(&b.good_crc()).id(), 0, "ids start again");
}

#[test]
fn a_message_without_good_crc_goes_out_three_times() {
    let mut b = Bench::attached();
    b.offer();
    assert_eq!(b.lose_message(), TRIES);
    // then a Soft_Reset, and after it a Hard Reset
    let Action::Send(m) = b.action else {
        panic!("no Soft_Reset: {:?}", b.action);
    };
    assert!(m.header().control(kind::SOFT_RESET), "a Soft_Reset");
    assert_eq!(m.header().id(), 0);
    assert_eq!(b.lose_message(), TRIES);
    b.hard_reset_sent();
    assert_eq!(b.sink.phase(), Phase::Capabilities);
}

#[test]
fn a_good_crc_of_another_id_is_none() {
    let mut b = Bench::attached();
    b.offer();
    b.sent();
    b.step(Event::Received(&frame(kind::GOOD_CRC, PD3, 5, &[])));
    assert!(matches!(b.silence(), Action::Send(_)), "sent again");
    b.good_crc();
    b.control(kind::ACCEPT);
    assert_eq!(b.sink.phase(), Phase::Supply);
}

#[test]
fn a_lost_good_crc_of_the_charger_is_made_up_by_its_answer() {
    let mut b = Bench::attached();
    b.offer();
    b.sent();
    b.control(kind::ACCEPT);
    assert_eq!(b.sink.phase(), Phase::Supply);
    b.control(kind::GET_SINK_CAP);
    assert_eq!(header(&b.good_crc()).id(), 1, "the id went on");
}

#[test]
fn a_busy_line_is_tried_again() {
    let mut b = Bench::attached();
    b.offer();
    b.step(Event::Sent(TxOutcome::Discarded));
    assert!(matches!(b.silence(), Action::Send(_)), "the Request again");
    b.good_crc();
    assert_eq!(b.sink.phase(), Phase::Response);
}

#[test]
fn a_message_whose_good_crc_did_not_go_out_is_not_taken() {
    let mut b = Bench::attached();
    let caps = frame(kind::SOURCE_CAPABILITIES, PD3, 0, &OFFERS);
    b.step(Event::Received(&caps));
    b.step(Event::Sent(TxOutcome::Discarded));
    assert_eq!(b.sink.offers(), [0u32; 0]);
    // the charger sends it again, with the same id
    b.receive(&caps);
    assert_eq!(b.sink.offers(), OFFERS);
}

#[test]
fn a_duplicate_is_acknowledged_and_ignored() {
    let mut b = Bench::attached();
    b.offer();
    let request = b.sent();
    // the charger lost the GoodCRC of its offer and sends it again; the Request is still on its way
    let caps = frame(kind::SOURCE_CAPABILITIES, PD3, 0, &OFFERS);
    assert!(matches!(b.receive(&caps), Action::Listen { .. }));
    b.silence();
    assert_eq!(b.good_crc(), request, "the same Request again");
    // an Accept twice does not shorten the wait for PS_RDY
    let accept = frame(kind::ACCEPT, PD3, 1, &[]);
    let first = b.receive(&accept);
    assert_eq!(b.receive(&accept), first);
}

#[test]
fn no_answer_to_the_request_is_a_hard_reset() {
    for phase in [Phase::Response, Phase::Supply] {
        let mut b = Bench::at(phase);
        let from = b.now;
        b.silence();
        b.hard_reset_sent();
        let waited = b.now - from;
        let range = if phase == Phase::Response {
            27_000..=33_000
        } else {
            450_000..=551_000
        };
        assert!(range.contains(&waited), "{phase:?}: {waited} us");
    }
}

#[test]
fn a_charger_that_never_finishes_has_no_answer() {
    let mut b = Bench::attached();
    for _ in 0..HARD_RESETS_MAX {
        b.offer();
        b.good_crc();
        b.silence();
        b.hard_reset_sent();
    }
    b.offer();
    b.good_crc();
    assert_eq!(b.silence(), Action::End(End::NoAnswer));
    assert_eq!(b.sink.offers(), OFFERS, "what it offered stays");
}

#[test]
fn new_capabilities_are_asked_for_again() {
    for phase in [Phase::Response, Phase::Supply, Phase::Ready] {
        let mut b = Bench::at(phase);
        b.message(kind::SOURCE_CAPABILITIES, &OFFERS[..1]);
        assert_eq!(b.sink.offers(), &OFFERS[..1], "{phase:?}");
        b.good_crc();
        b.control(kind::ACCEPT);
        b.control(kind::PS_RDY);
        assert_eq!(b.sink.phase(), Phase::Ready, "{phase:?}");
    }
}

#[test]
fn a_soft_reset_of_the_charger_starts_the_messages_again() {
    for phase in [Phase::Response, Phase::Supply, Phase::Ready] {
        let mut b = Bench::at(phase);
        b.id = 0;
        b.control(kind::SOFT_RESET);
        let accept = b.good_crc();
        assert!(header(&accept).control(kind::ACCEPT), "{phase:?}");
        assert_eq!(header(&accept).id(), 0, "{phase:?}");
        // its offer has the id after the Soft_Reset, or 0 again: both are new
        b.offer();
        assert_eq!(header(&b.good_crc()).kind(), kind::REQUEST, "{phase:?}");
    }
}

#[test]
fn the_accept_of_a_soft_reset_leads_to_new_capabilities() {
    let mut b = Bench::at(Phase::SoftReset);
    b.id = 0;
    b.control(kind::ACCEPT);
    assert_eq!(b.sink.phase(), Phase::Capabilities);
    b.offer();
    b.good_crc();
    assert_eq!(b.sink.phase(), Phase::Response);
}

#[test]
fn a_soft_reset_without_accept_is_a_hard_reset() {
    let mut b = Bench::at(Phase::SoftReset);
    b.silence();
    b.hard_reset_sent();
}

#[test]
fn a_refused_request_ends_without_a_hard_reset() {
    for answer in [kind::REJECT, kind::WAIT, kind::NOT_SUPPORTED] {
        let mut b = Bench::at(Phase::Response);
        b.control(answer);
        assert_eq!(b.silence(), Action::End(End::Refused), "{answer}");
        assert_eq!(b.sink.offers(), OFFERS);
    }
}

#[test]
fn a_charger_may_refuse_three_times() {
    let mut b = Bench::attached();
    for n in 1..=REFUSALS_MAX {
        b.offer();
        b.good_crc();
        let action = b.control(kind::WAIT);
        assert_eq!(
            action == Action::End(End::Refused),
            n == REFUSALS_MAX,
            "refusal {n}"
        );
    }
}

#[test]
fn a_refusal_leaves_a_contract_standing() {
    let mut b = Bench::at(Phase::Ready);
    b.offer();
    b.good_crc();
    b.control(kind::REJECT);
    assert_eq!(b.sink.phase(), Phase::Ready);
}

#[test]
fn vbus_going_off_ends_every_phase() {
    for phase in PHASES {
        let mut b = Bench::at(phase);
        let action = b.step(Event::Vbus { mv: 2_900 });
        if matches!(phase, Phase::Attach | Phase::VbusBack) {
            assert!(matches!(action, Action::Listen { .. }), "{phase:?}");
        } else {
            assert_eq!(action, Action::End(End::Disconnected), "{phase:?}");
        }
    }
}

#[test]
fn a_dip_that_is_not_off_changes_nothing() {
    let mut b = Bench::at(Phase::Ready);
    b.step(Event::Vbus { mv: 3_200 });
    assert_eq!(b.sink.phase(), Phase::Ready);
}

#[test]
fn too_much_voltage_ends_every_phase() {
    for phase in PHASES {
        let mut b = Bench::at(phase);
        assert!(
            matches!(b.step(Event::Vbus { mv: 5_500 }), Action::Listen { .. }),
            "{phase:?}"
        );
        assert_eq!(
            b.step(Event::Vbus { mv: 5_501 }),
            Action::End(End::OverVoltage { mv: 5_501 }),
            "{phase:?}"
        );
    }
}

#[test]
fn broken_messages_get_no_good_crc() {
    let caps = frame(kind::SOURCE_CAPABILITIES, PD3, 0, &OFFERS);
    for phase in PHASES {
        let mut b = Bench::at(phase);
        let before = b.action;
        for len in 0..caps.len() {
            assert_eq!(b.step(Event::Received(&caps[..len])), before, "{phase:?}");
        }
        assert_eq!(usize::from(b.sink.ignored()), caps.len(), "{phase:?}");
    }
}

#[test]
fn what_a_sink_does_not_do_is_refused_in_the_words_of_the_revision() {
    const GET_SOURCE_CAP: u16 = 7;
    const DR_SWAP: u16 = 9;
    for (revision, answer) in [(PD3, kind::NOT_SUPPORTED), (PD2, kind::REJECT)] {
        for asked in [GET_SOURCE_CAP, DR_SWAP] {
            let mut b = Bench::attached();
            b.revision = revision;
            b.offer();
            b.good_crc();
            b.control(asked);
            assert!(header(&b.good_crc()).control(answer), "{asked}");
            assert_eq!(b.sink.phase(), Phase::Response, "{asked}");
        }
        let mut b = Bench::attached();
        b.revision = revision;
        b.offer();
        b.good_crc();
        let action = b.message(kind::VENDOR_DEFINED, &[0xFF00_8001]);
        assert_eq!(matches!(action, Action::Send(_)), revision == PD3);
    }
}

#[test]
fn extended_messages_are_not_supported() {
    let mut b = Bench::at(Phase::Ready);
    let mut bytes = frame(1, PD3, b.id, &[]);
    bytes[1] |= 0x80;
    bytes.extend([4, 0, 1, 2, 3, 4]);
    b.receive(&bytes);
    assert!(
        header(&b.good_crc()).control(kind::NOT_SUPPORTED),
        "Not_Supported"
    );
}

#[test]
fn tells_what_it_needs() {
    let mut b = Bench::at(Phase::Ready);
    b.control(kind::GET_SINK_CAP);
    let caps = b.good_crc();
    assert_eq!(header(&caps).kind(), kind::SINK_CAPABILITIES);
    assert_eq!(object(&caps), (100 << 10) | 10);
}

/// A small generator with a fixed seed: the same bytes on every run.
struct Garbage(u32);

impl Garbage {
    fn next(&mut self) -> u32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0
    }
}

#[test]
fn whatever_comes_in_it_ends_in_time() {
    for seed in 1..=2_000u32 {
        let mut r = Garbage(seed.wrapping_mul(0x9E37_79B9) | 1);
        let mut b = Bench::attached();
        let start = b.now;
        for n in 0.. {
            assert!(n < 1_000_000, "seed {seed}: no end");
            match b.action {
                Action::End(_) => break,
                Action::Send(_) | Action::HardReset => {
                    let outcome = match r.next() % 8 {
                        0 => TxOutcome::Discarded,
                        1 => TxOutcome::HardReset,
                        _ => TxOutcome::Sent,
                    };
                    b.now += 500;
                    b.step(Event::Sent(outcome));
                }
                Action::Listen { until_us } => {
                    if until_us == u64::MAX {
                        assert_eq!(b.sink.phase(), Phase::Ready, "seed {seed}");
                        break;
                    }
                    assert!(until_us <= start + RUN_US, "seed {seed}: over the limit");
                    if r.next().is_multiple_of(4) {
                        b.silence();
                        continue;
                    }
                    b.now = (b.now + u64::from(r.next() % 3_000)).min(until_us);
                    if b.now >= until_us {
                        b.silence();
                        continue;
                    }
                    let mut bytes = Vec::new();
                    for _ in 0..r.next() % 9 {
                        bytes.extend(r.next().to_le_bytes());
                    }
                    bytes.truncate(bytes.len().saturating_sub((r.next() % 4) as usize));
                    b.step(Event::Received(&bytes));
                }
            }
        }
        assert!(b.now <= start + RUN_US + 10_000, "seed {seed}: too late");
    }
}
