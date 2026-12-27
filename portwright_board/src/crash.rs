//! The crash path (FW-13): what the HardFault entry finds on a full stack, and whether a log line is being written.
//!
//! flip-link puts the stack at the bottom of the RAM, so an overflow is an access below [`RAM_START`], a HardFault. The
//! core then puts the exception frame on the same full stack. A fault of these writes is a derived exception: the core
//! abandons them and enters HardFault all the same, with the stack pointer moved down by [`FRAME_LEN`]
//! (DDI0419E B1.5.6 and B1.5.11). So the handler runs, the frame may be missing, and the handler's first push would be a
//! fault at priority -1, a lockup (DDI0419E table B1-7, PM0223 rev 10 2.4.1).

use core::sync::atomic::{AtomicU32, Ordering};

/// The start of the SRAM; below it is a reserved range (RM0444 rev 6, memory map).
pub const RAM_START: u32 = 0x2000_0000;
/// The SRAM of an STM32G0B1 with the parity bits off.
pub const RAM_LEN: u32 = 144 * 1024;
/// The exception frame of ARMv6-M: r0-r3, r12, lr, pc, xpsr.
pub const FRAME_LEN: u32 = 0x20;
/// Room the HardFault handler gets: with less left on the stack it starts again at the top, over the oldest frames.
pub const HANDLER_ROOM: u32 = 2048;
/// The most one `push` of ARMv6-M stores: r0-r7 and lr.
const PUSH_MAX: u32 = 9 * 4;

/// Whether the exception frame of a HardFault can be read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FaultFrame {
    /// All of it is in the RAM.
    Whole,
    /// It did not fit on the full stack: pc and lr are lost.
    Overflow,
    /// The stack pointer was wrong in another way.
    Elsewhere,
}

impl FaultFrame {
    /// `sp`: the stack pointer at the entry, where the frame starts.
    pub const fn at(sp: u32) -> Self {
        if sp >= RAM_START && sp <= RAM_START + RAM_LEN - FRAME_LEN {
            FaultFrame::Whole
        } else if sp < RAM_START {
            FaultFrame::Overflow
        } else {
            FaultFrame::Elsewhere
        }
    }
}

/// Whether a crash record is one of a stack overflow. `sp` is its stack pointer, the one before the exception: the
/// handler records a lost frame as one of zeros at [`RAM_START`], and a `push` that did not fit while the frame did leaves
/// it as low.
pub const fn is_stack_overflow(sp: u32) -> bool {
    sp < RAM_START + PUSH_MAX
}

/// The message of a crash record with this one in it: a stack overflow is named.
pub fn message(recorded: &str, sp: Option<u32>) -> &str {
    match sp {
        Some(sp) if is_stack_overflow(sp) => "HardFault: stack overflow",
        _ => recorded,
    }
}

/// Whether a log line is being written, for a crash handler: a second line inside the first one panics in the logger.
///
/// Plain loads and stores, as ARMv6-M has no atomic add. An interrupt between them ends its own lines before it returns,
/// so it leaves the count as it was.
#[derive(Debug, Default)]
pub struct OpenLines(AtomicU32);

impl OpenLines {
    /// No line.
    pub const fn new() -> Self {
        OpenLines(AtomicU32::new(0))
    }

    /// Before the logger is taken.
    pub fn begin(&self) {
        let open = self.0.load(Ordering::Relaxed);
        self.0.store(open.wrapping_add(1), Ordering::Release);
    }

    /// After the logger is released.
    pub fn end(&self) {
        let open = self.0.load(Ordering::Relaxed);
        self.0.store(open.wrapping_sub(1), Ordering::Release);
    }

    /// No line is being written: a crash handler may log.
    pub fn is_none(&self) -> bool {
        self.0.load(Ordering::Acquire) == 0
    }
}

/// What an image with the feature `crash-test` does on `debug.hub_write`, for the firmware and the bring-up runner.
pub mod test_image {
    /// A register the hub does not have.
    pub const REGISTER: u8 = 0xE0;
    /// What a read of it answers.
    pub const MARK: [u8; 4] = *b"CRSH";
    /// From the call to the crash, so the answer leaves first.
    pub const DELAY_MS: u64 = 50;

    /// The crashes, by the byte written.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Crash {
        /// The stack overflows.
        StackOverflow = 4,
        /// A panic while the logger is taken.
        PanicInLogLine = 5,
        /// A HardFault while the logger is taken.
        FaultInLogLine = 6,
    }

    impl Crash {
        /// Every crash.
        pub const ALL: [Crash; 3] = [
            Crash::StackOverflow,
            Crash::PanicInLogLine,
            Crash::FaultInLogLine,
        ];

        /// The crash a write of `data` asks for.
        pub fn from_data(data: &[u8]) -> Option<Self> {
            Crash::ALL.into_iter().find(|c| data == [*c as u8])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_below_the_ram_is_an_overflow() {
        assert_eq!(FaultFrame::at(RAM_START), FaultFrame::Whole);
        // one word below: part of the frame is lost
        assert_eq!(FaultFrame::at(RAM_START - 4), FaultFrame::Overflow);
        assert_eq!(FaultFrame::at(RAM_START - 0x400), FaultFrame::Overflow);
        let end = RAM_START + RAM_LEN;
        assert_eq!(FaultFrame::at(end - FRAME_LEN), FaultFrame::Whole);
        assert_eq!(FaultFrame::at(end - FRAME_LEN + 4), FaultFrame::Elsewhere);
        assert_eq!(FaultFrame::at(u32::MAX), FaultFrame::Elsewhere);
    }

    /// Every stack pointer at which a push fails while the frame still fits is told as an overflow, and none at which
    /// both fit.
    #[test]
    fn a_push_that_does_not_fit_is_told_from_the_stack_pointer() {
        for sp in (RAM_START..RAM_START + 0x100).step_by(4) {
            let push_fails = sp - RAM_START < PUSH_MAX;
            assert_eq!(is_stack_overflow(sp), push_fails, "sp {sp:#x}");
        }
        // the record of a lost frame: zeros at the start of the RAM
        assert!(is_stack_overflow(RAM_START + FRAME_LEN));
        assert!(!is_stack_overflow(RAM_START + HANDLER_ROOM));
        let named = message("HardFault", Some(RAM_START + FRAME_LEN));
        assert_eq!(named, "HardFault: stack overflow");
        assert_eq!(message("HardFault", Some(RAM_START + 0x800)), "HardFault");
        assert_eq!(message("a panic", None), "a panic");
    }

    #[test]
    fn only_one_byte_of_the_list_asks_for_a_crash() {
        use test_image::Crash;
        for crash in Crash::ALL {
            assert_eq!(Crash::from_data(&[crash as u8]), Some(crash));
        }
        for data in [&[][..], &[0], &[1], &[7], &[4, 4]] {
            assert_eq!(Crash::from_data(data), None, "{data:?}");
        }
    }

    #[test]
    fn a_crash_inside_a_line_is_seen_until_the_line_ends() {
        let lines = OpenLines::new();
        assert!(lines.is_none());
        lines.begin();
        assert!(!lines.is_none());
        // a line of an interrupt between two steps of the first one
        lines.begin();
        lines.end();
        assert!(!lines.is_none());
        lines.end();
        assert!(lines.is_none());
    }
}
