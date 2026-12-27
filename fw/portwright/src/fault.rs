//! The HardFault handler (FW-13, FW-129): outputs off, a crash record, a reset. Also for a stack overflow, where nothing
//! more fits on the stack.
//!
//! flip-link puts the stack at the bottom of the RAM, so an overflow is a HardFault. The core enters the handler although
//! its frame does not fit (`portwright_board::crash`, with the manuals), and the first push there would lock the core up
//! with the outputs on until the watchdog resets. So the entry pushes nothing before it has a stack: with little room
//! left it starts again at the top, over the frames of `main`, which nothing needs any more.
//!
//! What is lost with the frame: pc and lr of the overflow are 0 in the record. Its stack words are then the return
//! addresses found from the bottom of the stack up, the functions that filled it.
//!
//! Nothing here logs: the fault may have come inside a log line, and the logger panics when it is taken twice (FW-130).

use bedrock_crash::STACK_WORDS;
use core::arch::naked_asm;
use cortex_m_rt::ExceptionFrame;
use portwright_board::crash::{FRAME_LEN, FaultFrame, HANDLER_ROOM, RAM_START};

unsafe extern "C" {
    static _stack_start: u32;
    static __stext: u32;
    static __etext: u32;
}

/// The vector itself: no stack use before the stack pointer is one the handler can push on. In place of cortex-m-rt's
/// `#[exception]`, whose trampoline leaves the stack as it is. The firmware uses the main stack only.
///
/// r0 = the stack pointer at the entry, where the frame is; r1 = EXC_RETURN.
#[unsafe(naked)]
#[unsafe(export_name = "HardFault")]
unsafe extern "C" fn entry() -> ! {
    naked_asm!(
        "mrs r0, msp",
        "mov r1, lr",
        "ldr r2, ={lowest}",
        "ldr r3, =_stack_start",
        "cmp r0, r2",
        "blo 1f",
        "cmp r0, r3",
        "bls 2f",
        "1:",
        "msr msp, r3",
        "isb",
        "2:",
        "bl {handle}",
        "udf #0",
        ".ltorg",
        lowest = const RAM_START + HANDLER_ROOM,
        handle = sym handle,
    )
}

/// Every output that can feed or drive something, off: the first thing a crash does.
pub fn outputs_off() {
    crate::pwr_cut::force_off();
    crate::sbu_path::safe_state();
    crate::ucpd::safe_state();
    crate::vio::safe_state();
}

extern "C" fn handle(sp: u32, exc_return: u32) -> ! {
    outputs_off();
    let frame = match FaultFrame::at(sp) {
        FaultFrame::Whole => sp,
        FaultFrame::Overflow => {
            let mut chain = [0; STACK_WORDS];
            return_addresses(&mut chain);
            // zeros for the frame, then the addresses: the record takes its stack words from behind the frame
            write_words(RAM_START, &[0; FRAME_LEN as usize / 4]);
            write_words(RAM_START + FRAME_LEN, &chain);
            RAM_START
        }
        FaultFrame::Elsewhere => {
            // as high as the handler's room: no overflow in the record
            let lost = RAM_START + HANDLER_ROOM;
            write_words(lost, &[0; FRAME_LEN as usize / 4]);
            lost
        }
    };
    // SAFETY: a frame of the core's or of zeros, all of it in the RAM
    let frame = unsafe { &*(frame as *const ExceptionFrame) };
    // Saved for the next boot (src/last_reset.rs, served as device.last_reset), which logs it. With `probe-rs run` the
    // debugger stops at the fault, before `entry`.
    // SAFETY: called from the HardFault handler, with that frame
    unsafe {
        bedrock_crash::capture_fault(frame, exc_return, crate::last_reset::uptime_ms());
    }
    cnt::bkp_cnt!(hard_faults: u32);
    bedrock_crash::reset()
}

/// Return addresses from the bottom of the stack up, the innermost call first, as a panic's record has them.
fn return_addresses(chain: &mut [u32; STACK_WORDS]) {
    let text = (&raw const __stext) as u32..(&raw const __etext) as u32;
    let top = (&raw const _stack_start) as u32;
    // SAFETY: is_return_address reads inside `text` only, the firmware's own code
    let halfword = |a: u32| unsafe { (a as *const u16).read_volatile() };
    let mut room = chain.iter_mut();
    for at in (RAM_START..top).step_by(4) {
        // SAFETY: word aligned, inside the stack
        let word = unsafe { (at as *const u32).read_volatile() };
        if bedrock_crash::is_return_address(word, text.clone(), halfword) {
            let Some(to) = room.next() else {
                return;
            };
            *to = word;
        }
    }
}

/// Writes to the bottom of the stack, which the handler has left.
fn write_words(at: u32, words: &[u32]) {
    for (to, word) in (at..).step_by(4).zip(words) {
        // SAFETY: at most HANDLER_ROOM and a frame above the start of the RAM, where the stack is: the callers write only
        // when the entry has moved the stack pointer to its top
        unsafe { (to as *mut u32).write_volatile(*word) };
    }
}
