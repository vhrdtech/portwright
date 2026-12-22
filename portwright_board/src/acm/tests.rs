extern crate std;

use super::*;
use std::{vec, vec::Vec};

const LINE: Line = Line::DEFAULT;
const FAST: Line = Line {
    baud: 921_600,
    ..LINE
};

/// The port with its door, looked at every 10 ms as the firmware does.
struct Bench {
    door: Door,
    look: Look,
    /// Something else has the UART.
    busy: bool,
    /// Every step that did something, and every text.
    steps: Vec<Step>,
    texts: Vec<Text>,
}

impl Bench {
    fn new() -> Self {
        Self {
            door: Door::new(LINE),
            look: Look {
                // wraps early in every test
                now_ms: u32::MAX - 15,
                open: false,
                opens: 0,
                line: LINE,
                refused: 0,
                pending: 0,
                running: false,
                trouble: None,
            },
            busy: false,
            steps: Vec::new(),
            texts: Vec::new(),
        }
    }

    fn open(&mut self) {
        self.look.open = true;
        self.look.opens = self.look.opens.wrapping_add(1);
    }

    fn run(&mut self, ms: u32) {
        for _ in 0..ms / 10 {
            let step = self.door.step(&self.look);
            match step {
                Step::Stay => {}
                Step::Open(_) => {
                    let result = if self.busy { Err(None) } else { Ok(()) };
                    self.look.running = result.is_ok();
                    self.door.opened(result);
                }
                Step::Close => self.look.running = false,
            }
            if step != Step::Stay {
                self.steps.push(step);
            }
            self.texts.extend(self.door.take_text());
            self.look.now_ms = self.look.now_ms.wrapping_add(10);
        }
    }

    /// The steps and texts since the last call.
    fn took(&mut self) -> (Vec<Step>, Vec<Text>) {
        (
            core::mem::take(&mut self.steps),
            core::mem::take(&mut self.texts),
        )
    }

    fn opened() -> Self {
        let mut b = Self::new();
        b.open();
        b.run(100);
        assert_eq!(b.took(), (vec![Step::Open(LINE)], vec![]));
        b
    }
}

#[test]
fn a_terminal_has_the_uart_while_it_is_open() {
    let mut b = Bench::new();
    b.run(100);
    assert_eq!(b.door.gate(), Gate::Closed);
    b.open();
    b.run(10);
    assert_eq!(b.door.gate(), Gate::Hold, "the line settles");
    b.run(90);
    assert_eq!(b.door.gate(), Gate::Pass);
    assert_eq!(b.took(), (vec![Step::Open(LINE)], vec![]));
    b.look.open = false;
    b.run(100);
    assert_eq!(b.took(), (vec![Step::Close], vec![]));
    assert!(!b.door.is_active());
}

#[test]
fn the_line_sent_right_after_dtr_is_the_first_one_used() {
    let mut b = Bench::new();
    b.open();
    b.run(10);
    b.look.line = FAST;
    b.run(100);
    assert_eq!(b.took(), (vec![Step::Open(FAST)], vec![]));
}

#[test]
fn a_new_line_waits_for_the_bytes_before_it() {
    let mut b = Bench::opened();
    b.look.pending = 100;
    b.look.line = FAST;
    b.run(100);
    assert_eq!(b.door.gate(), Gate::Hold);
    assert_eq!(b.took(), (vec![], vec![]));
    b.look.pending = 0;
    b.run(20);
    assert_eq!(b.took(), (vec![Step::Open(FAST)], vec![]));
    assert_eq!(b.door.gate(), Gate::Pass);
}

#[test]
fn the_last_bytes_go_out_before_the_port_closes() {
    let mut b = Bench::opened();
    b.look.open = false;
    for left in (1..=8).rev() {
        b.look.pending = left * 128;
        b.run(4_000);
        assert_eq!(b.took(), (vec![], vec![]), "{left} chunks left");
        assert_eq!(b.door.gate(), Gate::Pass);
    }
    // none goes any more
    b.run(DRAIN_MS);
    assert_eq!(b.took(), (vec![Step::Close], vec![]));
}

#[test]
fn a_program_that_opens_again_at_once_keeps_the_uart() {
    let mut b = Bench::opened();
    b.look.open = false;
    b.run(10);
    b.open();
    b.run(100);
    assert_eq!(b.took(), (vec![], vec![]));
    assert_eq!(b.door.gate(), Gate::Pass);
}

#[test]
fn a_uart_in_use_is_not_taken_later() {
    let mut b = Bench::new();
    b.busy = true;
    b.open();
    b.run(100);
    assert_eq!(b.took(), (vec![Step::Open(LINE)], vec![Text::InUse]));
    assert_eq!(b.door.gate(), Gate::Drop);
    b.busy = false;
    b.look.line = FAST;
    b.run(10_000);
    assert_eq!(b.took(), (vec![], vec![]));
    b.look.open = false;
    b.run(100);
    b.open();
    b.run(100);
    assert_eq!(b.took(), (vec![Step::Open(FAST)], vec![]));
}

#[test]
fn a_shut_port_opened_again_between_two_looks_tries_again() {
    let mut b = Bench::new();
    b.busy = true;
    b.open();
    b.run(100);
    b.took();
    b.busy = false;
    b.open();
    b.run(100);
    assert_eq!(b.took(), (vec![Step::Open(LINE)], vec![]));
}

#[test]
fn without_vio_the_port_says_so_once_and_opens_when_it_comes() {
    for (trouble, text) in [
        (Trouble::Vio, Text::VioOff),
        (Trouble::Expander, Text::Expander),
    ] {
        let mut b = Bench::new();
        b.look.trouble = Some(trouble);
        b.open();
        b.run(10_000);
        assert_eq!(b.took(), (vec![], vec![text]));
        assert_eq!(b.door.gate(), Gate::Drop);
        b.look.trouble = None;
        b.run(100);
        assert_eq!(b.took(), (vec![Step::Open(LINE)], vec![]));
    }
}

#[test]
fn supplies_that_go_while_opening_are_waited_for() {
    let mut b = Bench::new();
    b.open();
    let step = loop {
        match b.door.step(&b.look) {
            Step::Stay => b.look.now_ms = b.look.now_ms.wrapping_add(10),
            step => break step,
        }
    };
    assert_eq!(step, Step::Open(LINE));
    b.door.opened(Err(Some(Trouble::Vio)));
    assert_eq!(b.door.take_text(), Some(Text::VioOff));
    b.run(100);
    assert_eq!(b.took(), (vec![Step::Open(LINE)], vec![]));
}

#[test]
fn a_release_ends_the_session_until_the_next_open() {
    let mut b = Bench::opened();
    b.look.running = false;
    b.run(1_000);
    assert_eq!(b.took(), (vec![], vec![Text::Released]));
    assert_eq!(b.door.gate(), Gate::Drop);
    b.look.open = false;
    b.run(100);
    b.open();
    b.run(100);
    assert_eq!(b.took(), (vec![Step::Open(LINE)], vec![]));
}

#[test]
fn a_trouble_is_told_once_and_only_when_it_stays() {
    for (trouble, text) in [
        (Trouble::Vio, Text::VioOff),
        (Trouble::Expander, Text::Expander),
        (Trouble::TargetLevel, Text::TargetLevel),
        (Trouble::NoPower, Text::NoPower),
    ] {
        let mut b = Bench::opened();
        b.look.trouble = Some(trouble);
        b.run(TROUBLE_MS - 10);
        b.look.trouble = None;
        b.run(100);
        assert_eq!(b.took(), (vec![], vec![]), "{trouble:?} for a moment");
        for _ in 0..2 {
            b.look.trouble = Some(trouble);
            b.run(10_000);
            assert_eq!(b.took(), (vec![], vec![text]));
            assert_eq!(b.door.gate(), Gate::Pass, "the session goes on");
            b.look.trouble = None;
            b.run(100);
        }
    }
}

#[test]
fn a_refused_line_is_told_and_changes_nothing() {
    let mut b = Bench::opened();
    b.look.refused += 1;
    b.run(100);
    assert_eq!(b.took(), (vec![], vec![Text::Unsupported]));
    // a refusal while no program is there is nobody's
    b.look.open = false;
    b.run(100);
    b.took();
    b.look.refused += 1;
    b.run(100);
    b.open();
    b.run(100);
    assert_eq!(b.took(), (vec![Step::Open(LINE)], vec![]));
}

#[test]
fn no_text_for_a_program_that_is_gone() {
    let mut b = Bench::opened();
    b.look.open = false;
    b.look.running = false;
    b.run(100);
    assert_eq!(b.took(), (vec![], vec![]));
    assert!(!b.door.is_active());
}

#[test]
fn line_codings_of_the_port() {
    // 115200 8N1
    let coding = |stop, parity, data| [0x00, 0xC2, 0x01, 0x00, stop, parity, data];
    assert_eq!(Line::from_coding(coding(0, 0, 8)), Some(LINE));
    assert_eq!(
        Line::from_coding(coding(2, 1, 7)),
        Some(Line {
            baud: 115_200,
            data_bits: DataBits::Seven,
            parity: Parity::Odd,
            stop_bits: StopBits::Stop2,
        })
    );
    assert_eq!(
        Line::from_coding(coding(0, 2, 8)).map(|l| l.parity),
        Some(Parity::Even)
    );
    // 1.5 stop bits, mark, space, 5, 6 and 16 data bits, undefined codes
    for (stop, parity, data) in [
        (1, 0, 8),
        (3, 0, 8),
        (0, 3, 8),
        (0, 4, 8),
        (0, 5, 8),
        (0, 0, 5),
        (0, 0, 6),
        (0, 0, 9),
        (0, 0, 16),
    ] {
        assert_eq!(
            Line::from_coding(coding(stop, parity, data)),
            None,
            "{stop} {parity} {data}"
        );
    }
}

#[test]
fn a_line_becomes_a_uart_setting_with_the_guard_of_the_settings() {
    for guard in [false, true] {
        let c = LINE.config(guard);
        assert_eq!(c.baud_rate, Baud::base(115_200));
        assert_eq!(c.mode, Mode::Asynchronous);
        assert_eq!(c.prevent_back_feed, guard);
        assert_eq!(c.io_level, None);
    }
}

#[test]
fn breaks_have_limits() {
    assert_eq!(break_ms(None), BREAK_MS_MAX);
    assert_eq!(break_ms(Some(250)), 250);
    assert_eq!(break_ms(Some(1)), BREAK_MS_MIN);
    assert_eq!(break_ms(Some(0xFFFE)), BREAK_MS_MAX);
}

#[test]
fn texts_are_one_plain_line() {
    for t in Text::ALL {
        let s = t.as_str();
        assert!(s.len() <= TEXT_MAX, "{t:?} has {} bytes", s.len());
        let line = s.strip_prefix("\r\n").and_then(|s| s.strip_suffix("\r\n"));
        let line = line.expect("a line of its own");
        assert!(line.starts_with("[portwright] "));
        assert!(line.bytes().all(|b| (0x20..0x7F).contains(&b)), "{t:?}");
    }
}
