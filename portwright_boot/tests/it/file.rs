//! The boot page against one built firmware, in the file that goes into the flash: `just boot-check FILE`.

use std::{env, fs, thread};

use crate::chip::{BOOT_WORD, Chip, FLASH_START};
use crate::cpu::{Cpu, End};
use crate::page::{assert_left_clean_with, end_of, start};
use portwright_boot::image::{HEADER_BYTES, HEADER_START, Header, IMAGE_START};
use portwright_boot::{BOOT_PAGE, BootWord, Entry, ImageCheck, decide};

struct Good;

impl ImageCheck for Good {
    fn is_header_right(&mut self) -> bool {
        true
    }
    fn is_image_right(&mut self) -> bool {
        true
    }
}

fn at(address: u32) -> usize {
    (address - FLASH_START) as usize
}

fn start_file(flash: &[u8], entry: Entry, word: u32) -> Cpu {
    let mut chip = Chip::new(flash);
    start(&mut chip, entry, word);
    Cpu::new(chip)
}

/// The boot word is all that tells the page one reset cause from another: after a power-on it is 0 or noise, after
/// every other reset what the last start left. The page starts this firmware from each of them, unless the word asks for
/// the ROM or counts too many crashes.
#[test]
#[ignore = "needs PORTWRIGHT_FLASH_FILE: just boot-check FILE"]
fn page_starts_the_file_after_every_reset() {
    let path = env::var_os("PORTWRIGHT_FLASH_FILE").expect("PORTWRIGHT_FLASH_FILE is set");
    let flash = fs::read(path).expect("the file is readable");
    assert_eq!(&flash[..BOOT_PAGE.len()], BOOT_PAGE, "page 0");
    let header: [u8; HEADER_BYTES] = flash[at(HEADER_START)..][..HEADER_BYTES]
        .try_into()
        .expect("the length is the array's");
    let image = &flash[at(IMAGE_START)..];
    assert_eq!(Header::from_bytes(&header), Ok(Header::of(image).unwrap()));
    let stack = u32::from_le_bytes(image[..4].try_into().expect("4 bytes"));

    let noise = [
        0,
        u32::MAX,
        0xB007_8000,
        0xB007_0000,
        0x5555_5555,
        0x1234_5678,
    ];
    let kept = (0..=u8::MAX).map(|low| 0xB007_0000 | u32::from(!low) << 8 | u32::from(low));
    let words: Vec<u32> = noise.into_iter().chain(kept).collect();
    let check = |word: u32, entry: Entry| {
        let case = format!("{entry:?} {word:#010x}");
        let decision = decide(entry, BootWord::from_word(word), &mut Good);
        let mut cpu = start_file(&flash, entry, word);
        let end = cpu.run(&[]);
        assert_eq!(end, end_of(decision.next), "{case}");
        let left = BootWord::from_word(cpu.chip.reg(BOOT_WORD));
        assert_eq!(left, decision.word, "{case}");
        if end != End::Reset {
            assert_left_clean_with(stack, &cpu, end, &case);
        }
        assert_eq!(
            cpu.chip.watchdog_at.is_some(),
            end == End::Firmware,
            "{case}"
        );
    };
    thread::scope(|s| {
        for words in words.chunks(words.len().div_ceil(4)) {
            s.spawn(move || {
                for word in words {
                    check(*word, Entry::Reset);
                    check(*word, Entry::Jump);
                }
            });
        }
    });
    for word in noise {
        assert_eq!(
            start_file(&flash, Entry::Reset, word).run(&[]),
            End::Firmware
        );
    }
    // the check is real: one wrong bit anywhere and the page refuses
    for place in [at(IMAGE_START), flash.len() / 2, flash.len() - 1] {
        let mut changed = flash.clone();
        changed[place] ^= 1;
        assert_eq!(
            start_file(&changed, Entry::Reset, 0).run(&[]),
            End::Rom,
            "{place:#x}"
        );
    }
}
