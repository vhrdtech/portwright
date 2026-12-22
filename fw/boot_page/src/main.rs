//! The boot page (FW-104): page 0 of the flash. At every start it checks the firmware image behind it and goes to the
//! firmware or to the STM32 ROM bootloader; the decision is `portwright_boot::decide`, tested on the host.
//!
//! - Every fault, NMI (a flash ECC error among them), interrupt and panic goes to the ROM bootloader, never to a halt.
//! - UCPD1 shows Rd on the receptacle once the header is right: before the check of the image, which takes tens of
//!   milliseconds, and the firmware gets it running (FW-103). Without a right header or on a ROM request nothing is strobed, so the dead-battery Rd of a
//!   power-on lasts until the ROM's own sink.
//! - Untouched: every pin, UCPD2 and its strobe, the reset cause (`RCC_CSR`), the RAM above the first KiB, the backup
//!   registers but the boot word.
//! - The watchdog starts right before the firmware, never before the ROM (`portwright_boot::watchdog`).
//! - What else it uses it puts back before it goes on, so the firmware and the ROM find the chip as the reset left it.
//!
//! `just boot-page` builds it into `portwright_boot/boot_page.bin`, which the firmware image takes in.
#![no_std]
#![no_main]

mod regs;

use core::arch::naked_asm;
use portwright_boot::image::{FLASH_START, HEADER_START, Header, IMAGE_START, LAYOUT, PageInfo};
use portwright_boot::{BootWord, Entry, ImageCheck, Next, ROM_BOOTLOADER, decide};

/// Counted up with every change of the program.
const VERSION: u16 = 1;

#[unsafe(link_section = ".page_info")]
#[used]
static PAGE_INFO: [u32; 2] = PageInfo {
    layout: LAYOUT,
    version: VERSION,
}
.to_words();

/// Exceptions and interrupts of the STM32G0B1.
const VECTORS: usize = 16 + 32;

/// One word of the vector table.
#[derive(Clone, Copy)]
#[repr(C)]
union Vector {
    code: unsafe extern "C" fn(),
    address: *const u32,
}

// SAFETY: read by the CPU only
unsafe impl Sync for Vector {}

unsafe extern "C" {
    static __stack_top: u32;
}

#[unsafe(link_section = ".vectors")]
#[used]
static TABLE: [Vector; VECTORS] = {
    let mut table = [Vector { code: fault }; VECTORS];
    table[0] = Vector {
        address: &raw const __stack_top,
    };
    table[1] = Vector { code: reset };
    table
};

/// Entered by a reset or by the ROM bootloader's leave, then with interrupts on and some of them pending.
#[unsafe(no_mangle)]
#[unsafe(naked)]
unsafe extern "C" fn reset() {
    naked_asm!(
        "cpsid i",
        "movs r0, #0",
        "msr control, r0",
        "isb",
        "ldr r0, ={stack}",
        "msr msp, r0",
        "bl {start}",
        "udf #0",
        stack = sym __stack_top,
        start = sym start,
    )
}

/// Every exception. The ROM bootloader does not work from inside a handler, so this returns from it: into [`to_rom`]
/// on a fresh stack, with a frame made here.
///
/// An NMI on top of another handler returns to that one, which then does the same. A flash ECC error stays pending
/// until its flag is cleared, so that comes first.
#[unsafe(naked)]
unsafe extern "C" fn fault() {
    naked_asm!(
        "ldr r0, ={eccr}",
        "movs r1, #1",
        "lsls r1, r1, #31",
        "str r1, [r0]",
        "str r1, [r0, #4]",
        // EXC_RETURN bit 3: thread mode was interrupted
        "mov r0, lr",
        "lsls r0, r0, #28",
        "bmi 1f",
        "bx lr",
        "1:",
        "ldr r0, ={stack}",
        "subs r0, #32",
        "ldr r1, ={to_rom}",
        // the frame's program counter has no Thumb bit, xPSR has it
        "lsrs r1, r1, #1",
        "lsls r1, r1, #1",
        "str r1, [r0, #24]",
        "movs r1, #1",
        "lsls r1, r1, #24",
        "str r1, [r0, #28]",
        "msr msp, r0",
        // thread mode, main stack
        "movs r0, #6",
        "mvns r0, r0",
        "bx r0",
        eccr = const regs::FLASH_ECCR,
        stack = sym __stack_top,
        to_rom = sym to_rom,
    )
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    to_rom()
}

extern "C" fn start() -> ! {
    // before anything changes them
    let entry = if regs::entered().from_reset(FLASH_START) {
        Entry::Reset
    } else {
        Entry::Jump
    };
    regs::set_vectors(FLASH_START);

    regs::open_backup();
    let before = regs::boot_word();
    // without the verified bit from here on: every way into the ROM leaves it clear
    let word = BootWord {
        is_verified: false,
        ..before
    };
    regs::set_boot_word(word);

    let mut decision = decide(entry, before, &mut Flash);
    regs::set_boot_word(decision.word);
    if decision.next == Next::ResetOnce {
        if regs::boot_word() == decision.word {
            regs::reset()
        }
        // the word does not hold: a reset would come back here for ever
        decision = decide(Entry::Reset, word, &mut Flash);
        regs::set_boot_word(decision.word);
    }
    match decision.next {
        Next::Firmware => {
            regs::put_back();
            regs::start_watchdog();
            regs::start_at(IMAGE_START)
        }
        Next::Rom | Next::ResetOnce => to_rom(),
    }
}

/// The way of every fault and of a refused image.
extern "C" fn to_rom() -> ! {
    regs::release_receptacle();
    regs::put_back();
    regs::start_at(ROM_BOOTLOADER)
}

/// The image in the flash, checked with the chip's CRC unit.
struct Flash;

impl Flash {
    fn header() -> Option<Header> {
        let words = regs::flash_words(HEADER_START);
        let crc = regs::crc(
            HEADER_START,
            portwright_boot::image::HEADER_CRC_WORDS as u32,
        );
        Header::from_words(&words, crc).ok()
    }
}

impl ImageCheck for Flash {
    fn is_header_right(&mut self) -> bool {
        let is_right = Self::header().is_some();
        if is_right {
            regs::show_receptacle_rd();
        }
        is_right
    }

    fn is_image_right(&mut self) -> bool {
        Self::header().is_some_and(|h| regs::crc(IMAGE_START, h.image_bytes / 4) == h.image_crc)
    }
}
