//! The boot page against [`decide`], in every state, and with faults at every instruction.

use crate::chip::{
    BOOT_WORD, Chip, DBG_APB_FZ1, DBGEN, DBP, FLASH_START, NVIC_ISER, PWR_CR1, RCC_AHBENR,
    RCC_APBENR1, RCC_APBENR2, RCC_CFGR, ROM_STACK, ROM_START, SYST_CSR, UCPD1_BIT, VTOR,
};
use crate::cpu::{Cpu, End, Exception};
use portwright_boot::image::{
    HEADER_START, Header, IMAGE_MAX_BYTES, IMAGE_START, LAYOUT, PageInfo,
};
use portwright_boot::watchdog::PRESCALER;
use portwright_boot::{BOOT_PAGE, BootWord, Decision, Entry, ImageCheck, Next, decide};

const FIRMWARE_STACK: u32 = 0x2000_4000;
/// `USBEN` in `RCC_APBENR1`, set by the ROM.
const USBEN: u32 = 1 << 13;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Image {
    Good,
    /// One bit is not as the header says.
    Changed,
    /// A doubleword that fails its ECC: a write cut by a power loss.
    BadEcc,
    /// The header is blank.
    NoHeader,
    /// The header's last doubleword fails its ECC.
    BadHeaderEcc,
}

const IMAGES: [Image; 5] = [
    Image::Good,
    Image::Changed,
    Image::BadEcc,
    Image::NoHeader,
    Image::BadHeaderEcc,
];

impl ImageCheck for Image {
    fn is_header_right(&mut self) -> bool {
        !matches!(self, Image::NoHeader | Image::BadHeaderEcc)
    }
    fn is_image_right(&mut self) -> bool {
        *self == Image::Good
    }
}

/// An image of `bytes` bytes: a vector table, every vector in the image, then a pattern.
fn image(bytes: usize) -> Vec<u8> {
    let mut image: Vec<u8> = (0..bytes).map(|i| (i ^ (i >> 8)) as u8).collect();
    for (i, vector) in image.as_chunks_mut::<4>().0.iter_mut().take(16).enumerate() {
        let word = if i == 0 {
            FIRMWARE_STACK
        } else {
            IMAGE_START + 0x101
        };
        *vector = word.to_le_bytes();
    }
    image
}

/// The chip with the boot page and an image, just after a reset or the ROM's jump.
fn chip(entry: Entry, word: u32, image_bytes: usize, state: Image) -> Chip {
    let image = image(image_bytes);
    let header = Header::of(&image).unwrap().to_bytes();
    let at = |address: u32| (address - FLASH_START) as usize;
    let mut chip = Chip::new(BOOT_PAGE);
    chip.flash[at(HEADER_START)..][..header.len()].copy_from_slice(&header);
    chip.flash[at(IMAGE_START)..][..image.len()].copy_from_slice(&image);
    // in the middle, and not in the vector table
    let middle = (IMAGE_START + image_bytes as u32 / 2) & !7;
    match state {
        Image::Good => {}
        Image::Changed => chip.flash[at(middle)] ^= 1,
        Image::BadEcc => chip.bad.push(middle),
        Image::NoHeader => chip.flash[at(HEADER_START)..][..header.len()].fill(0xFF),
        Image::BadHeaderEcc => chip.bad.push(HEADER_START + 24),
    }
    start(&mut chip, entry, word);
    chip
}

/// Just after a reset or the ROM's jump, with this boot word.
pub fn start(chip: &mut Chip, entry: Entry, word: u32) {
    chip.set_reg(BOOT_WORD, word);
    if entry == Entry::Jump {
        chip.set_reg(VTOR, ROM_START);
        chip.set_reg(RCC_CFGR, 0b010 << 3);
        chip.set_reg(RCC_APBENR1, USBEN);
        chip.set_reg(NVIC_ISER, 1 << 8);
        chip.set_reg(SYST_CSR, 7);
        chip.nvic_pending = 1 << 8;
    }
}

/// The chip is as the program at `end` needs it.
fn assert_left_clean(cpu: &Cpu, end: End, case: &str) {
    assert_left_clean_with(FIRMWARE_STACK, cpu, end, case);
}

/// The same for a firmware with another stack.
pub fn assert_left_clean_with(firmware_stack: u32, cpu: &Cpu, end: End, case: &str) {
    let chip = &cpu.chip;
    let (table, stack) = match end {
        End::Rom => (ROM_START, ROM_STACK),
        End::Firmware => (IMAGE_START, firmware_stack),
        _ => panic!("{case}: {end:?}"),
    };
    assert_eq!(chip.reg(VTOR), table, "{case}");
    assert_eq!(cpu.sp(), stack, "{case}");
    assert!(!cpu.are_interrupts_off, "{case}");
    assert!(cpu.active.is_empty(), "{case}: in a handler");
    assert_eq!(chip.reg(RCC_AHBENR), 0x100, "{case}");
    // the firmware gets UCPD1 as the receptacle's sink, the ROM as a reset leaves it
    let clocks = if end == End::Firmware {
        UCPD1_BIT | DBGEN
    } else {
        0
    };
    assert_eq!(chip.reg(RCC_APBENR1) & !USBEN, clocks, "{case}");
    assert_eq!(chip.is_receptacle_sink(), end == End::Firmware, "{case}");
    assert_eq!(chip.reg(RCC_APBENR2), 0, "{case}");
    assert_eq!(chip.reg(PWR_CR1) & DBP, 0, "{case}");
    assert!(chip.crc_is_reset(), "{case}");
    assert_eq!(chip.reg(NVIC_ISER), 0, "{case}");
    assert_eq!(chip.nvic_pending, 0, "{case}");
    assert_eq!(chip.reg(SYST_CSR), 0, "{case}");
    assert_eq!(chip.strays, [], "{case}: touched something else");
}

pub fn end_of(next: Next) -> End {
    match next {
        Next::ResetOnce => End::Reset,
        Next::Rom => End::Rom,
        Next::Firmware => End::Firmware,
    }
}

#[test]
fn page_says_what_it_is() {
    let info = PageInfo::of_page(BOOT_PAGE).unwrap();
    assert_eq!(info.layout, LAYOUT);
}

/// Every boot word, entry and image: the page does what the decision says, and an ECC error ends in the ROM.
#[test]
fn every_state() {
    for low in 0..=u8::MAX {
        let word = 0xB007_0000 | u32::from(!low) << 8 | u32::from(low);
        for entry in [Entry::Reset, Entry::Jump] {
            for state in IMAGES {
                let case = format!("{entry:?} {word:#010x} {state:?}");
                let before = BootWord::from_word(word);
                let Decision { word: after, next } = decide(entry, before, &mut { state });
                let mut cpu = Cpu::new(chip(entry, word, 256, state));
                let end = cpu.run(&[]);
                assert_eq!(end, end_of(next), "{case}");
                let left = BootWord::from_word(cpu.chip.reg(BOOT_WORD));
                let is_ecc = matches!(state, Image::BadEcc | Image::BadHeaderEcc);
                if end == End::Reset {
                    assert_eq!(left, after, "{case}");
                    continue;
                }
                assert_left_clean(&cpu, end, &case);
                if end == End::Rom && is_ecc && !before.rom_request {
                    // the NMI came before the decision was written
                    assert!(!left.is_verified, "{case}");
                } else {
                    assert_eq!(left, after, "{case}");
                }
            }
        }
    }
}

/// The watchdog runs for the firmware and never for the ROM; a halted core stops it.
#[test]
fn only_the_firmware_gets_the_watchdog() {
    for low in 0..=u8::MAX {
        let word = 0xB007_0000 | u32::from(!low) << 8 | u32::from(low);
        for entry in [Entry::Reset, Entry::Jump] {
            for state in IMAGES {
                let case = format!("{entry:?} {word:#010x} {state:?}");
                let mut cpu = Cpu::new(chip(entry, word, 256, state));
                let end = cpu.run(&[]);
                let chip = &cpu.chip;
                assert_eq!(chip.watchdog_at.is_some(), end == End::Firmware, "{case}");
                if end == End::Firmware {
                    assert_eq!(chip.watchdog_prescaler, PRESCALER, "{case}");
                    assert_eq!(chip.reg(DBG_APB_FZ1), 1 << 12, "{case}");
                }
            }
        }
    }
}

/// A word that is no boot word: a power-on, noise.
#[test]
fn no_boot_word_is_a_first_start() {
    for word in [0, u32::MAX, 0xB007_8000, 0xB007_0000] {
        let mut cpu = Cpu::new(chip(Entry::Reset, word, 256, Image::Good));
        assert_eq!(cpu.run(&[]), End::Firmware);
        let left = BootWord::from_word(cpu.chip.reg(BOOT_WORD));
        assert_eq!(left.unhealthy_boots, 1);
        let mut cpu = Cpu::new(chip(Entry::Reset, word, 256, Image::Changed));
        assert_eq!(cpu.run(&[]), End::Rom);
    }
}

/// A backup register that keeps nothing: no reset loop.
#[test]
fn dead_backup_register_does_not_loop() {
    for (state, expected) in [(Image::Good, End::Firmware), (Image::Changed, End::Rom)] {
        let mut chip = chip(Entry::Jump, 0, 256, state);
        chip.is_backup_working = false;
        let mut cpu = Cpu::new(chip);
        assert_eq!(cpu.run(&[]), expected);
        assert_left_clean(&cpu, expected, "dead register");
    }
}

/// A fault or an NMI before any instruction, and a second one in the handler, end in the ROM or, once the decision is
/// carried out, where that says.
#[test]
fn a_fault_at_every_instruction_ends_in_the_rom() {
    let healthy = BootWord {
        is_verified: true,
        ..BootWord::default()
    };
    for (entry, state, word) in [
        (Entry::Reset, Image::Good, BootWord::default()),
        (Entry::Reset, Image::Good, healthy),
        (Entry::Reset, Image::NoHeader, healthy),
        (Entry::Jump, Image::Good, healthy),
    ] {
        let start = || Cpu::new(chip(entry, word.word(), 64, state));
        let mut undisturbed = start();
        let planned = undisturbed.run(&[]);
        for at in 0..undisturbed.steps {
            for first in [Exception::HardFault, Exception::Nmi] {
                for second in [None, Some(Exception::Nmi)] {
                    if first == Exception::Nmi && second.is_some() {
                        continue; // an NMI waits for the one that runs
                    }
                    let case = format!("{entry:?} {state:?} {first:?} at {at}, then {second:?}");
                    let mut inject = vec![(at, first)];
                    inject.extend(second.map(|e| (at + 3, e)));
                    let mut cpu = start();
                    let end = cpu.run(&inject);
                    // the last instructions of the way out: the vectors are the next program's already
                    let is_handed_over = end == planned && end != End::Rom;
                    assert!(end == End::Rom || is_handed_over, "{case}: {end:?}");
                    if end == End::Rom && cpu.active.is_empty() {
                        assert_left_clean(&cpu, end, &case);
                    }
                }
            }
        }
    }
}

/// FW-103: Rd is on the receptacle within 50 us of the start whenever the image is checked or the firmware started, a
/// power-on included, and goes only for the ROM, a few instructions before it. The chip model refuses a strobe while
/// UCPD1 is no sink. Without a strobe the dead-battery Rd of a power-on stays.
#[test]
fn receptacle_rd_comes_first() {
    let mut latest = 0;
    let mut longest_gap = 0;
    let words = (0..=u8::MAX).map(|low| 0xB007_0000 | u32::from(!low) << 8 | u32::from(low));
    for word in words.chain([0, u32::MAX]) {
        for entry in [Entry::Reset, Entry::Jump] {
            for state in IMAGES {
                let case = format!("{entry:?} {word:#010x} {state:?}");
                let mut cpu = Cpu::new(chip(entry, word, 256, state));
                let end = cpu.run(&[]);
                let chip = &cpu.chip;
                match chip.strobed_at {
                    Some(at) => latest = latest.max(at),
                    // straight to the ROM or to the one reset
                    None => assert!(matches!(end, End::Rom | End::Reset), "{case}: {end:?}"),
                }
                if state == Image::Changed && end == End::Rom {
                    let before = BootWord::from_word(word);
                    assert_eq!(chip.strobed_at.is_none(), before.rom_request, "{case}");
                }
                if let Some(gone) = chip.rd_gone_at {
                    assert_eq!(end, End::Rom, "{case}");
                    longest_gap = longest_gap.max(chip.cycles - gone);
                }
            }
        }
    }
    println!("Rd after {latest} cycles at most, gone {longest_gap} before the ROM");
    assert!(latest < 50 * 16, "{latest} cycles");
    assert!(longest_gap < 20 * 16, "{longest_gap} cycles");
}

/// From the reset to the firmware's first instruction with the image verified: under 100 us at 16 MHz.
#[test]
fn a_verified_start_is_quick() {
    let healthy = BootWord {
        is_verified: true,
        ..BootWord::default()
    };
    let bytes = IMAGE_MAX_BYTES as usize;
    let mut cpu = Cpu::new(chip(Entry::Reset, healthy.word(), bytes, Image::Good));
    assert_eq!(cpu.run(&[]), End::Firmware);
    let cycles = cpu.chip.cycles;
    println!("verified start: {cycles} cycles, {} us", cycles / 16);
    assert!(cycles < 1600, "{cycles} cycles");
}

/// The full check of the longest image: under 40 ms at 16 MHz.
#[test]
fn the_full_check_takes_tens_of_milliseconds() {
    let bytes = IMAGE_MAX_BYTES as usize;
    let mut cpu = Cpu::new(chip(Entry::Reset, 0, bytes, Image::Good));
    assert_eq!(cpu.run(&[]), End::Firmware);
    let cycles = cpu.chip.cycles;
    println!("full check: {cycles} cycles, {} us", cycles / 16);
    assert!(cycles < 16_000 * 40, "{cycles} cycles");
}
