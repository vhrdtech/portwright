extern crate std;

use core::pin::pin;
use core::task::{Context, Poll, Waker};
use std::vec;
use std::vec::Vec;

use super::*;

const DP_IDR: u8 = 0b0010;
const AP_CSW_WRITE: u8 = 0b0001;
const AP_DRW_READ: u8 = 0b1111;
const AP_DRW_WRITE: u8 = 0b1101;

/// What happened on the wire.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Wire {
    Access(Access, u32),
    Out(u32, u32),
    In(u32),
    Turn(Swdio),
}

/// A target whose AP reads count up from 100 and are posted, as an ADIv5 AP's are.
struct Target {
    connected: bool,
    refuse_connect: bool,
    wire: Vec<Wire>,
    posted: u32,
    next: u32,
    /// The accesses that fail, by their number on the wire.
    faults: Vec<(usize, Fault)>,
    accesses: usize,
    /// Every access answers WAIT.
    stuck: bool,
    /// [`Host::pace`] says [`Pace::Late`] or [`Pace::Ended`] from this many calls on.
    late_after: Option<usize>,
    ended_after: Option<usize>,
    paces: usize,
    slept_us: u32,
    levels: (bool, bool),
    /// There is a reset line to take, and whether the session has it.
    reset_wired: bool,
    reset_taken: bool,
    nreset: bool,
    /// The levels nRESET was given.
    resets: Vec<bool>,
    /// Something else holds the target in reset.
    reset_stuck: bool,
    /// SWDIO reads this whatever is driven.
    swdio_stuck: Option<bool>,
    clock_hz: u32,
}

impl Default for Target {
    fn default() -> Self {
        Self {
            connected: true,
            refuse_connect: false,
            wire: vec![],
            posted: 0,
            next: 100,
            faults: vec![],
            accesses: 0,
            stuck: false,
            late_after: None,
            ended_after: None,
            paces: 0,
            slept_us: 0,
            levels: (false, false),
            reset_wired: false,
            reset_taken: false,
            nreset: true,
            resets: vec![],
            reset_stuck: false,
            swdio_stuck: None,
            clock_hz: 0,
        }
    }
}

impl Target {
    fn pace_now(&self) -> Pace {
        let past = |n: Option<usize>| n.is_some_and(|n| self.paces > n);
        if past(self.ended_after) {
            Pace::Ended
        } else if past(self.late_after) {
            Pace::Late
        } else {
            Pace::Go
        }
    }
}

impl Host for Target {
    async fn connect(&mut self) -> bool {
        self.connected = !self.refuse_connect;
        self.connected
    }

    fn disconnect(&mut self) {
        self.connected = false;
    }

    fn connected(&self) -> bool {
        self.connected
    }

    fn set_clock(&mut self, hz: u32) {
        self.clock_hz = hz;
    }

    fn access(&mut self, access: Access, data: u32, _idle: u8) -> Result<u32, Fault> {
        assert!(self.connected, "an access without a session");
        self.accesses += 1;
        if self.stuck {
            return Err(Fault::Wait);
        }
        if let Some((_, f)) = self.faults.iter().find(|(n, _)| *n == self.accesses) {
            return Err(*f);
        }
        self.wire.push(Wire::Access(access, data));
        Ok(if access == Access::RDBUFF {
            self.posted
        } else if access.is_ap() && access.is_read() {
            let before = self.posted;
            self.posted = self.next;
            self.next += 1;
            before
        } else if access.is_read() {
            0x0BC1_1477
        } else {
            0
        })
    }

    fn clock_out(&mut self, word: u32, bits: u32) -> Result<(), Gone> {
        self.wire.push(Wire::Out(word, bits));
        Ok(())
    }

    fn clock_in(&mut self, bits: u32) -> Result<u32, Gone> {
        self.wire.push(Wire::In(bits));
        Ok(0x1234_5678)
    }

    fn turn(&mut self, to: Swdio) {
        self.wire.push(Wire::Turn(to));
    }

    fn take_reset(&mut self) -> bool {
        self.reset_taken |= self.connected && self.reset_wired;
        self.reset_taken
    }

    fn set_levels(&mut self, swclk: Option<bool>, swdio: Option<bool>, nreset: Option<bool>) {
        if let Some(high) = nreset
            && self.reset_taken
        {
            self.nreset = high;
            self.resets.push(high);
        }
        self.levels.0 = swclk.unwrap_or(self.levels.0);
        self.levels.1 = swdio.unwrap_or(self.levels.1);
    }

    fn levels(&self) -> Levels {
        Levels {
            swclk: self.levels.0,
            swdio: self.swdio_stuck.unwrap_or(self.levels.1),
            nreset: self.nreset && !(self.reset_stuck && self.reset_taken),
        }
    }

    async fn pace(&mut self) -> Pace {
        self.paces += 1;
        self.pace_now()
    }

    async fn sleep(&mut self, us: u32) -> Pace {
        self.slept_us += us;
        self.pace().await
    }
}

/// The target of these tests never waits, so one poll finishes everything.
fn run<F: Future>(f: F) -> F::Output {
    match pin!(f).poll(&mut Context::from_waker(Waker::noop())) {
        Poll::Ready(v) => v,
        Poll::Pending => panic!("the test's host never waits"),
    }
}

fn ask(dap: &mut Dap, target: &mut Target, request: &[u8]) -> Vec<u8> {
    // of the request before
    let mut response = crate::Packet::from_array([0xAA; crate::DAP_PACKET_SIZE]);
    run(dap.process(target, request, &mut response));
    response.to_vec()
}

/// One request to a fresh processor.
fn once(target: &mut Target, request: &[u8]) -> Vec<u8> {
    ask(&mut Dap::new("1.2.3"), target, request)
}

fn words(first: u32, n: u32) -> Vec<u8> {
    (first..first + n).flat_map(u32::to_le_bytes).collect()
}

#[test]
fn request_bits() {
    // ARM IHI 0031, B4.2: the request of a DP IDCODE read is 0xA5, of an ABORT write 0x81, of RDBUFF 0xBD
    assert_eq!(Access::of(DP_IDR).request(), 0xA5);
    assert_eq!(Access::ABORT.request(), 0x81);
    assert_eq!(Access::RDBUFF.request(), 0xBD);
    assert_eq!(Access::of(AP_DRW_READ).request(), 0x9F);
}

#[test]
fn info() {
    let mut t = Target {
        connected: false,
        ..Target::default()
    };
    assert_eq!(once(&mut t, &[0x00, 0xF0]), [0x00, 1, 0x01], "SWD only");
    assert_eq!(once(&mut t, &[0x00, 0xFE]), [0x00, 1, 1]);
    assert_eq!(once(&mut t, &[0x00, 0xFF]), [0x00, 2, 0x00, 0x02]);
    assert_eq!(once(&mut t, &[0x00, 0x04]), b"\x00\x062.0.0\0");
    assert_eq!(once(&mut t, &[0x00, 0x09]), b"\x00\x061.2.3\0");
    for id in [0x01, 0x02, 0x03, 0x05, 0x06, 0xF1, 0xFD] {
        assert_eq!(once(&mut t, &[0x00, id]), [0x00, 0], "{id:#04x}");
    }
}

#[test]
fn what_the_probe_does_not_have_is_an_invalid_command() {
    let have = [
        0x00, 0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x09, 0x0A, 0x10, 0x11, 0x12, 0x13,
        0x1D,
    ];
    for connected in [false, true] {
        for command in (0..=0xFF).filter(|c| !have.contains(c)) {
            let mut t = Target {
                connected,
                ..Target::default()
            };
            assert_eq!(
                once(&mut t, &[command, 1, 0, 0]),
                [INVALID],
                "{command:#04x}"
            );
            assert!(t.wire.is_empty());
        }
    }
}

#[test]
fn only_swd_connects() {
    let mut t = Target {
        connected: false,
        ..Target::default()
    };
    assert_eq!(once(&mut t, &[0x02, 2]), [0x02, 0], "JTAG");
    assert!(!t.connected);
    assert_eq!(once(&mut t, &[0x02, 0]), [0x02, 1], "the default port");
    assert!(t.connected);
    assert_eq!(once(&mut t, &[0x03]), [0x03, OK]);
    assert!(!t.connected);
    t.refuse_connect = true;
    assert_eq!(once(&mut t, &[0x02, 1]), [0x02, 0], "refused");
}

#[test]
fn nothing_moves_without_a_session() {
    let requests: [(&[u8], &[u8]); 6] = [
        (&[0x05, 0, 1, DP_IDR], &[0x05, 0, 0x0F]),
        (&[0x06, 0, 1, 0, DP_IDR], &[0x06, 0, 0, 0x0F]),
        (&[0x08, 0, 0, 0, 0, 0], &[0x08, 0xFF]),
        (&[0x10, 1, 1, 0, 0, 0, 0], &[0x10, 0x80]),
        (&[0x12, 8, 0xFF], &[0x12, 0xFF]),
        (&[0x1D, 1, 8, 0xFF], &[0x1D, 0xFF]),
    ];
    for (request, answer) in requests {
        let mut t = Target {
            connected: false,
            ..Target::default()
        };
        assert_eq!(once(&mut t, request), answer);
        assert_eq!((t.wire.len(), t.levels), (0, (false, false)));
    }
    let mut t = Target {
        connected: false,
        ..Target::default()
    };
    assert_eq!(once(&mut t, &[0x11, 0x40, 0x42, 0x0F, 0]), [0x11, OK]);
    assert_eq!(t.clock_hz, 1_000_000, "the clock is set before the connect");
    assert_eq!(once(&mut t, &[0x11, 0, 0, 0, 0]), [0x11, ERROR]);
}

#[test]
fn transfer_reads_and_writes() {
    let mut t = Target::default();
    let mut q = vec![0x05, 0, 3, DP_IDR, AP_CSW_WRITE];
    q.extend(7u32.to_le_bytes());
    q.push(AP_DRW_READ);
    let mut answer = vec![0x05, 3, ACK_OK];
    answer.extend(0x0BC1_1477u32.to_le_bytes());
    answer.extend(100u32.to_le_bytes());
    assert_eq!(once(&mut t, &q), answer);
    assert_eq!(
        t.wire,
        [
            Wire::Access(Access(DP_IDR), 0),
            Wire::Access(Access(AP_CSW_WRITE), 7),
            Wire::Access(Access(AP_DRW_READ), 0),
            Wire::Access(Access::RDBUFF, 0),
        ]
    );
}

#[test]
fn a_last_ap_write_is_confirmed() {
    let mut q = vec![0x05, 0, 1, AP_DRW_WRITE];
    q.extend(7u32.to_le_bytes());
    let mut t = Target::default();
    assert_eq!(once(&mut t, &q), [0x05, 1, ACK_OK]);
    assert_eq!(t.wire.last(), Some(&Wire::Access(Access::RDBUFF, 0)));
    // the AP reports the write's failure only there
    let mut t = Target {
        faults: vec![(2, Fault::Fault)],
        ..Target::default()
    };
    assert_eq!(once(&mut t, &q), [0x05, 1, ACK_FAULT]);
}

#[test]
fn a_transfer_stops_at_a_failure() {
    for (fault, ack) in [
        (Fault::Wait, ACK_WAIT),
        (Fault::Fault, ACK_FAULT),
        (Fault::Protocol, ACK_PROTOCOL),
    ] {
        let mut t = Target {
            faults: vec![(2, fault)],
            ..Target::default()
        };
        let mut dap = Dap::new("");
        assert_eq!(ask(&mut dap, &mut t, &[0x04, 0, 0, 0, 0, 0]), [0x04, OK]);
        let answer = ask(&mut dap, &mut t, &[0x05, 0, 3, DP_IDR, DP_IDR, DP_IDR]);
        assert_eq!(answer[..3], [0x05, 1, ack], "one went through");
        assert_eq!(answer.len(), 7);
        assert_eq!(t.accesses, 2);
    }
}

#[test]
fn wait_is_retried_as_configured() {
    let mut dap = Dap::new("");
    let waits = |n| Target {
        faults: (1..=n).map(|i| (i, Fault::Wait)).collect(),
        ..Target::default()
    };
    ask(&mut dap, &mut waits(0), &[0x04, 0, 3, 0, 0, 0]);
    let q = [0x05, 0, 1, DP_IDR];
    assert_eq!(ask(&mut dap, &mut waits(3), &q)[..3], [0x05, 1, ACK_OK]);
    assert_eq!(ask(&mut dap, &mut waits(4), &q)[..3], [0x05, 0, ACK_WAIT]);
}

#[test]
fn a_target_that_keeps_waiting_ends_in_time() {
    let mut dap = Dap::new("");
    let mut t = Target {
        stuck: true,
        late_after: Some(50),
        ..Target::default()
    };
    // probe-rs asks for 65535 retries
    ask(&mut dap, &mut t, &[0x04, 0, 0xFF, 0xFF, 0, 0]);
    let answer = ask(&mut dap, &mut t, &[0x05, 0, 1, DP_IDR]);
    assert_eq!(answer, [0x05, 0, ACK_WAIT]);
    assert_eq!(t.accesses, 51);
}

#[test]
fn a_late_command_still_finishes_what_works() {
    let mut t = Target {
        late_after: Some(0),
        ..Target::default()
    };
    let answer = once(&mut t, &[0x06, 0, 20, 0, AP_DRW_READ]);
    assert_eq!(answer[..4], [0x06, 20, 0, ACK_OK]);
}

#[test]
fn an_ended_session_is_a_protocol_error() {
    let mut t = Target {
        ended_after: Some(3),
        ..Target::default()
    };
    let answer = once(&mut t, &[0x06, 0, 20, 0, AP_DRW_READ]);
    assert_eq!(answer[..4], [0x06, 2, 0, ACK_PROTOCOL]);
    assert_eq!(answer.len(), 4 + 2 * 4, "only the words it has");
    assert_eq!(t.accesses, 3);
}

#[test]
fn value_match() {
    let mut dap = Dap::new("");
    let mut t = Target::default();
    // no WAIT retries, 5 match retries; the mask leaves the low byte
    ask(&mut dap, &mut t, &[0x04, 0, 0, 0, 5, 0]);
    let wanted = |v: u32| {
        let mut q = vec![0x05, 0, 2, 0x20];
        q.extend(0xFFu32.to_le_bytes());
        q.push(AP_DRW_READ | 0x10);
        q.extend(v.to_le_bytes());
        q
    };
    assert_eq!(ask(&mut dap, &mut t, &wanted(103)), [0x05, 2, ACK_OK]);
    assert_eq!(
        ask(&mut dap, &mut t, &wanted(1)),
        [0x05, 1, ACK_OK | VALUE_MISMATCH]
    );
    assert_eq!(t.next, 110, "4 reads, then 6");
}

#[test]
fn block_reads() {
    let mut t = Target::default();
    let mut answer = vec![0x06, 3, 0, ACK_OK];
    answer.extend(words(100, 3));
    assert_eq!(once(&mut t, &[0x06, 0, 3, 0, AP_DRW_READ]), answer);
    assert_eq!(t.accesses, 4, "one more than the words");
    assert_eq!(t.next, 103, "no word of the AP is lost");

    let mut t = Target::default();
    let answer = once(&mut t, &[0x06, 0, 2, 0, DP_IDR]);
    assert_eq!((answer.len(), t.accesses), (12, 2));

    let mut t = Target::default();
    let answer = once(&mut t, &[0x06, 0, 0, 0, AP_DRW_READ]);
    assert_eq!((answer, t.accesses), (vec![0x06, 0, 0, 0], 0));
}

#[test]
fn the_largest_block_read_fills_the_packet() {
    let mut t = Target::default();
    let answer = once(&mut t, &[0x06, 0, 127, 0, AP_DRW_READ]);
    assert_eq!(answer.len(), crate::DAP_PACKET_SIZE);
    assert_eq!(answer[4..], words(100, 127));
}

#[test]
fn block_writes() {
    let mut q = vec![0x06, 0, 3, 0, AP_DRW_WRITE];
    q.extend(words(5, 3));
    let mut t = Target::default();
    assert_eq!(once(&mut t, &q), [0x06, 3, 0, ACK_OK]);
    let drw = |v| Wire::Access(Access(AP_DRW_WRITE), v);
    assert_eq!(
        t.wire,
        [drw(5), drw(6), drw(7), Wire::Access(Access::RDBUFF, 0)]
    );
    let mut t = Target {
        faults: vec![(2, Fault::Fault)],
        ..Target::default()
    };
    assert_eq!(once(&mut t, &q), [0x06, 1, 0, ACK_FAULT]);
}

#[test]
fn abort_and_the_commands_without_effect() {
    let mut t = Target::default();
    assert_eq!(once(&mut t, &[0x08, 0, 0x1E, 0, 0, 0]), [0x08, OK]);
    assert_eq!(t.wire, [Wire::Access(Access::ABORT, 0x1E)]);
    assert!(once(&mut t, &[0x07]).is_empty(), "no answer");
    assert_eq!(once(&mut t, &[0x01, 0, 1]), [0x01, OK]);
    assert_eq!(once(&mut t, &[0x0A]), [0x0A, OK, 0]);
    assert_eq!(once(&mut t, &[0x09, 0xE8, 3]), [0x09, OK]);
    assert_eq!(t.slept_us, 1000);
}

#[test]
fn sequences() {
    let mut t = Target::default();
    let mut q = vec![0x12, 51];
    q.extend([0xFF; 7]);
    assert_eq!(once(&mut t, &q), [0x12, OK]);
    assert_eq!(
        t.wire,
        [Wire::Out(u32::MAX, 32), Wire::Out(0x00FF_FFFF, 19)]
    );

    let mut t = Target::default();
    let mut q = vec![0x12, 0];
    q.extend([0x55; 32]);
    assert_eq!(once(&mut t, &q), [0x12, OK]);
    assert_eq!(t.wire, vec![Wire::Out(0x5555_5555, 32); 8], "0 is 256 bits");

    let mut t = Target::default();
    // 8 bits out, 33 in
    assert_eq!(
        once(&mut t, &[0x1D, 2, 8, 0xA5, 0x80 | 33]),
        [0x1D, OK, 0x78, 0x56, 0x34, 0x12, 0x78]
    );
    assert_eq!(
        t.wire,
        [
            Wire::Turn(Swdio::Host),
            Wire::Out(0xA5, 8),
            Wire::Turn(Swdio::Target),
            Wire::In(32),
            Wire::In(1),
            Wire::Turn(Swdio::Host),
        ],
        "the host drives again at the end"
    );
}

#[test]
fn swd_configure_takes_the_default_only() {
    let mut t = Target::default();
    assert_eq!(once(&mut t, &[0x13, 0]), [0x13, OK]);
    for config in [1, 3, 4] {
        assert_eq!(once(&mut t, &[0x13, config]), [0x13, ERROR]);
    }
}

#[test]
fn pins() {
    let mut t = Target::default();
    // SWCLK high, SWDIO left alone; reset is not wired
    let q = |output, select, us: u32| {
        let mut q = vec![0x10, output, select];
        q.extend(us.to_le_bytes());
        q
    };
    assert_eq!(once(&mut t, &q(3, 1, 0)), [0x10, 0x81]);
    assert_eq!(t.levels, (true, false));
    assert_eq!(once(&mut t, &q(3, 3, 1000)), [0x10, 0x83]);
    assert_eq!(t.slept_us, 0, "there at once");
    t.swdio_stuck = Some(false);
    assert_eq!(once(&mut t, &q(3, 3, 2500)), [0x10, 0x81]);
    assert_eq!(t.slept_us, 2500);
    t.slept_us = 0;
    assert_eq!(once(&mut t, &q(3, 3, u32::MAX)), [0x10, 0x81]);
    assert_eq!(t.slept_us, PINS_WAIT_MAX_US);
}

/// DAP_SWJ_Pins for nRESET alone, as probe-rs sends it.
fn nreset(high: bool, us: u32) -> Vec<u8> {
    let mut q = vec![0x10, u8::from(high) << 7, 0x80];
    q.extend(us.to_le_bytes());
    q
}

#[test]
fn nreset_goes_low_and_high_on_a_port_with_a_reset_line() {
    let mut t = Target {
        reset_wired: true,
        ..Target::default()
    };
    // deasserting alone takes no pin
    assert_eq!(once(&mut t, &nreset(true, 0)), [0x10, 0x80]);
    assert!(!t.reset_taken);
    assert_eq!(once(&mut t, &nreset(false, 0)), [0x10, 0]);
    assert_eq!(once(&mut t, &nreset(true, 0)), [0x10, 0x80]);
    assert_eq!(t.resets, [false, true]);
}

#[test]
fn nreset_reads_high_without_a_reset_line() {
    let mut t = Target::default();
    assert_eq!(once(&mut t, &nreset(false, 100)), [0x10, 0x80]);
    assert_eq!(t.slept_us, 100, "waited for a low that never came");
    assert!(t.resets.is_empty());
}

#[test]
fn reset_target_pulses_the_line() {
    let mut t = Target {
        reset_wired: true,
        ..Target::default()
    };
    assert_eq!(once(&mut t, &[0x0A]), [0x0A, OK, 1]);
    assert_eq!(t.resets, [false, true]);
    assert_eq!(t.slept_us, 2 * RESET_US);

    // the line stays low: the command says so
    t.reset_stuck = true;
    assert_eq!(once(&mut t, &[0x0A]), [0x0A, ERROR, 1]);

    let mut t = Target {
        connected: false,
        reset_wired: true,
        ..Target::default()
    };
    assert_eq!(once(&mut t, &[0x0A]), [0x0A, OK, 0], "no session");
}

#[test]
fn no_request_panics_and_every_answer_fits_its_shape() {
    let mut seed = 1u32;
    let mut random = || {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        seed
    };
    for _ in 0..20_000 {
        let len = random() as usize % 80;
        let mut q: Vec<u8> = (0..len).map(|_| random() as u8).collect();
        if let Some(command) = q.first_mut() {
            *command %= 0x20;
        }
        let mut t = Target {
            connected: random() & 1 == 0,
            late_after: Some(100),
            reset_wired: random() & 1 == 0,
            ..Target::default()
        };
        let answer = once(&mut t, &q);
        if let crate::Shape::Known {
            request,
            response_max,
        } = crate::shape(&q)
            && request <= q.len()
            && response_max <= crate::DAP_PACKET_SIZE
        {
            assert!(answer.len() <= response_max, "{q:02x?}");
        }
    }
}

#[test]
fn an_answer_that_does_not_fit_is_a_failure_and_not_cut_in_silence() {
    // `Assembler` refuses this one first: 200 words are more than a packet
    let mut t = Target::default();
    let answer = once(&mut t, &[0x06, 0, 200, 0, AP_DRW_READ]);
    assert_eq!(answer[..4], [0x06, 127, 0, ACK_PROTOCOL]);
    assert_eq!(answer.len(), crate::DAP_PACKET_SIZE);
    assert_eq!(answer[4..], words(100, 127));
}
