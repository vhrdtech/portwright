//! The registers of the STM32G0B1 the boot page uses (RM0444) and the ways out of it.

use core::arch::asm;
use portwright_boot::image::HEADER_WORDS;
use portwright_boot::ucpd::{CFGR1, RECEPTACLE_SINK_CR, UCPDEN};
use portwright_boot::watchdog::{IWDG_KR, IWDG_PR, KEY_ACCESS, KEY_START, PRESCALER};
use portwright_boot::{BootWord, Entered, TAMP_BKP_BOOT};

const RCC_CFGR: u32 = 0x4002_1008;
const RCC_AHBRSTR: u32 = 0x4002_1028;
const RCC_APBRSTR1: u32 = 0x4002_102C;
const RCC_AHBENR: u32 = 0x4002_1038;
const RCC_APBENR1: u32 = 0x4002_103C;
const RCC_APBENR2: u32 = 0x4002_1040;
/// `CRCRST` in `RCC_AHBRSTR`, `CRCEN` in `RCC_AHBENR`.
const CRC_BIT: u32 = 1 << 12;
/// `PWREN` and `RTCAPBEN`.
const BACKUP_CLOCKS: u32 = 1 << 28 | 1 << 10;

/// `UCPD1RST` in `RCC_APBRSTR1`, `UCPD1EN` in `RCC_APBENR1`.
const UCPD1_BIT: u32 = 1 << 25;
/// `SYSCFGEN` in `RCC_APBENR2`.
const SYSCFGEN: u32 = 1;

/// `DBGEN` in `RCC_APBENR1`.
const DBGEN: u32 = 1 << 27;
const DBG_APB_FZ1: u32 = 0x4001_5808;
/// The watchdog stands still while a debugger halts the core.
const DBG_IWDG_STOP: u32 = 1 << 12;

const PWR_CR1: u32 = 0x4000_7000;
const DBP: u32 = 1 << 8;

const CRC_DR: u32 = 0x4002_3000;
const CRC_CR: u32 = 0x4002_3008;
/// Input reversed by word, output reversed, `RESET`: with the inversion at the end the common CRC-32.
const CRC_START: u32 = 1 << 7 | 0b11 << 5 | 1;

const UCPD1_CFGR1: u32 = 0x4000_A000;
const UCPD1_CR: u32 = 0x4000_A00C;
const SYSCFG_CFGR1: u32 = 0x4001_0000;
/// Hands the CC pins to UCPD1, once: the dead-battery Rd is gone from then on until a power-on.
const UCPD1_STROBE: u32 = 1 << 9;

/// `FLASH_ECCR`; `FLASH_ECCR2` of bank 2 is the word after it. Writing `ECCD` (bit 31) clears it.
pub const FLASH_ECCR: u32 = 0x4002_2018;

const SYST_CSR: u32 = 0xE000_E010;
const NVIC_ISER: u32 = 0xE000_E100;
const NVIC_ICER: u32 = 0xE000_E180;
const NVIC_ICPR: u32 = 0xE000_E280;
const SCB_VTOR: u32 = 0xE000_ED08;
const SCB_AIRCR: u32 = 0xE000_ED0C;
/// `VECTKEY` and `SYSRESETREQ`.
const AIRCR_RESET: u32 = 0x05FA_0004;

fn read(address: u32) -> u32 {
    // SAFETY: a register or a flash word of this chip, always readable; an ECC error raises the NMI
    unsafe { (address as *const u32).read_volatile() }
}

fn write(address: u32, value: u32) {
    // SAFETY: one of the registers above, and nothing else runs on this chip yet
    unsafe { (address as *mut u32).write_volatile(value) }
}

/// What tells a reset from the ROM's jump.
pub fn entered() -> Entered {
    Entered {
        rcc_cfgr: read(RCC_CFGR),
        rcc_apbenr1: read(RCC_APBENR1),
        vtor: read(SCB_VTOR),
        nvic_iser: read(NVIC_ISER),
    }
}

/// Clocks the backup registers and makes them writable.
pub fn open_backup() {
    write(RCC_APBENR1, read(RCC_APBENR1) | BACKUP_CLOCKS);
    // the clocks are on before the first access
    read(RCC_APBENR1);
    write(PWR_CR1, read(PWR_CR1) | DBP);
}

pub fn boot_word() -> BootWord {
    BootWord::from_word(read(TAMP_BKP_BOOT))
}

pub fn set_boot_word(word: BootWord) {
    write(TAMP_BKP_BOOT, word.word());
}

/// Rd on the receptacle (FW-103): UCPD1 a sink, then the strobe that hands it the CC pins (RM0444 7.3.16: "first
/// configure the peripheral"). A second time it changes nothing. PA8 and PB15 are analog, as a reset leaves them.
pub fn show_receptacle_rd() {
    write(RCC_APBENR1, read(RCC_APBENR1) | UCPD1_BIT);
    read(RCC_APBENR1);
    write(UCPD1_CFGR1, CFGR1);
    write(UCPD1_CFGR1, CFGR1 | UCPDEN);
    write(UCPD1_CR, RECEPTACLE_SINK_CR);
    write(RCC_APBENR2, read(RCC_APBENR2) | SYSCFGEN);
    read(RCC_APBENR2);
    write(SYSCFG_CFGR1, read(SYSCFG_CFGR1) | UCPD1_STROBE);
}

/// UCPD1 as a reset leaves them. The ROM makes UCPD1 a sink itself.
pub fn release_receptacle() {
    write(RCC_APBRSTR1, UCPD1_BIT);
    write(RCC_APBRSTR1, 0);
    write(RCC_APBENR1, read(RCC_APBENR1) & !UCPD1_BIT);
}

/// The words of the header at `address`.
pub fn flash_words(address: u32) -> [u32; HEADER_WORDS] {
    let mut words = [0; HEADER_WORDS];
    let mut from = address;
    for word in &mut words {
        *word = read(from);
        from += 4;
    }
    words
}

/// The CRC-32 of `words` words of the flash from `address` on, 4 cycles a word.
pub fn crc(address: u32, words: u32) -> u32 {
    write(RCC_AHBENR, read(RCC_AHBENR) | CRC_BIT);
    read(RCC_AHBENR);
    write(CRC_CR, CRC_START);
    let end = address + 4 * words;
    let mut from = address;
    // SAFETY: reads the flash up to `end`, writes CRC_DR; the block changes only the registers it names
    unsafe {
        asm!(
            "2:",
            "cmp {from}, {end}",
            "bhs 3f",
            "ldm {from}!, {{r2, r3, r4, r5}}",
            "str r2, [{dr}]",
            "str r3, [{dr}]",
            "str r4, [{dr}]",
            "str r5, [{dr}]",
            "b 2b",
            "3:",
            from = inout(reg) from,
            end = in(reg) address + 4 * (words & !3),
            dr = in(reg) CRC_DR,
            out("r2") _,
            out("r3") _,
            out("r4") _,
            out("r5") _,
            options(nostack),
        );
    }
    while from < end {
        write(CRC_DR, read(from));
        from += 4;
    }
    !read(CRC_DR)
}

/// The peripherals used here as a reset leaves them, and no interrupt left from who ran before.
pub fn put_back() {
    write(RCC_APBENR2, read(RCC_APBENR2) & !SYSCFGEN);
    write(RCC_AHBRSTR, CRC_BIT);
    write(RCC_AHBRSTR, 0);
    write(RCC_AHBENR, read(RCC_AHBENR) & !CRC_BIT);
    write(RCC_APBENR1, read(RCC_APBENR1) | BACKUP_CLOCKS);
    read(RCC_APBENR1);
    write(PWR_CR1, read(PWR_CR1) & !DBP);
    write(RCC_APBENR1, read(RCC_APBENR1) & !(BACKUP_CLOCKS | DBGEN));
    write(SYST_CSR, 0);
    write(NVIC_ICER, u32::MAX);
    write(NVIC_ICPR, u32::MAX);
}

/// The watchdog, for the firmware only: nothing but a reset stops it.
pub fn start_watchdog() {
    write(RCC_APBENR1, read(RCC_APBENR1) | DBGEN);
    read(RCC_APBENR1);
    write(DBG_APB_FZ1, read(DBG_APB_FZ1) | DBG_IWDG_STOP);
    write(IWDG_KR, KEY_START);
    write(IWDG_KR, KEY_ACCESS);
    write(IWDG_PR, PRESCALER);
}

pub fn set_vectors(table: u32) {
    write(SCB_VTOR, table);
    // SAFETY: barriers
    unsafe { asm!("dsb", "isb", options(nostack, preserves_flags)) };
}

/// Starts the program whose vector table is at `table`: its stack, interrupts on as after a reset, its reset vector.
/// The table is read before the vectors move there, so an ECC error in it still ends in the boot page's handler.
pub fn start_at(table: u32) -> ! {
    // SAFETY: `table` is the firmware's, checked, or the ROM's
    unsafe {
        asm!(
            "ldr r2, [r0]",
            "ldr r3, [r0, #4]",
            "dsb",
            "str r0, [r1]",
            "dsb",
            "isb",
            "msr msp, r2",
            "isb",
            "cpsie i",
            "bx r3",
            in("r0") table,
            in("r1") SCB_VTOR,
            options(noreturn),
        )
    }
}

pub fn reset() -> ! {
    // SAFETY: barriers around the reset request, then wait for it
    unsafe { asm!("dsb", options(nostack, preserves_flags)) };
    write(SCB_AIRCR, AIRCR_RESET);
    loop {
        // SAFETY: a barrier
        unsafe { asm!("dsb", options(nostack, preserves_flags)) };
    }
}
