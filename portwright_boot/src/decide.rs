//! Where a start goes.

use crate::word::{BOOT_LOOP_LIMIT, BootWord};

/// How the boot page was entered ([`crate::Entered::from_reset`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Entry {
    /// By a reset.
    Reset,
    /// By a jump: the ROM bootloader left, its clocks and its USB are still set up.
    Jump,
}

/// The checks of the image behind the boot page, each done only when the decision needs it.
pub trait ImageCheck {
    /// The header is whole and for this layout.
    fn is_header_right(&mut self) -> bool;
    /// The image matches the CRC in its header: tens of milliseconds.
    fn is_image_right(&mut self) -> bool;
}

/// Where the boot page goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// A system reset, once: only when the word reads back as written, else [`decide`] again as [`Entry::Reset`].
    ResetOnce,
    /// The STM32 ROM bootloader.
    Rom,
    /// The firmware.
    Firmware,
}

/// What [`decide`] says: `word` is written first, then the boot page goes to `next`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Decision {
    pub word: BootWord,
    pub next: Next,
}

/// Where a start with the boot word `word` goes.
///
/// The boot page writes the word back without [`BootWord::is_verified`] before it calls this. So that bit is clear in
/// the ROM on every way there, faults included; only a start of the firmware sets it.
pub fn decide(entry: Entry, word: BootWord, image: &mut impl ImageCheck) -> Decision {
    // one ROM session: the count starts over with what is written there
    let rom = BootWord {
        rom_request: false,
        unhealthy_boots: 0,
        is_reset_once: false,
        is_verified: false,
        ..word
    };
    if entry == Entry::Jump && !word.is_reset_once {
        return Decision {
            word: BootWord {
                is_reset_once: true,
                is_verified: false,
                ..word
            },
            next: Next::ResetOnce,
        };
    }
    if word.rom_request || !image.is_header_right() {
        return Decision {
            word: rom,
            next: Next::Rom,
        };
    }
    if word.unhealthy_boots >= BOOT_LOOP_LIMIT {
        return Decision {
            word: BootWord {
                fell_back: true,
                ..rom
            },
            next: Next::Rom,
        };
    }
    // the CRC once per power-on, and again after a start that did not end healthy or a visit to the ROM
    let is_known_good = entry == Entry::Reset && word.is_verified && word.unhealthy_boots == 0;
    if !is_known_good && !image.is_image_right() {
        return Decision {
            word: rom,
            next: Next::Rom,
        };
    }
    Decision {
        word: BootWord {
            unhealthy_boots: word.unhealthy_boots + 1,
            is_reset_once: false,
            is_verified: true,
            ..word
        },
        next: Next::Firmware,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image that is right or not, and which checks were asked for.
    #[derive(Clone, Copy)]
    struct Fake {
        header: bool,
        image: bool,
        image_checks: u32,
    }

    impl ImageCheck for Fake {
        fn is_header_right(&mut self) -> bool {
            self.header
        }
        fn is_image_right(&mut self) -> bool {
            assert!(self.header, "the image is read only behind a right header");
            self.image_checks += 1;
            self.image
        }
    }

    const GOOD: Fake = Fake {
        header: true,
        image: true,
        image_checks: 0,
    };
    const DAMAGED: Fake = Fake {
        image: false,
        ..GOOD
    };
    const CUT: Fake = Fake {
        header: false,
        ..DAMAGED
    };

    /// Every word with every image and both entries, against the rules one by one.
    #[test]
    fn every_state() {
        for low in 0..=u8::MAX {
            let word = BootWord::from_low(low);
            for entry in [Entry::Reset, Entry::Jump] {
                for image in [GOOD, DAMAGED, CUT] {
                    let mut asked = image;
                    let d = decide(entry, word, &mut asked);
                    if entry == Entry::Jump && !word.is_reset_once {
                        assert_eq!(d.next, Next::ResetOnce, "{word:?}");
                        assert!(d.word.is_reset_once && !d.word.is_verified, "{word:?}");
                        assert_eq!(d.word.rom_request, word.rom_request, "{word:?}");
                        assert_eq!(d.word.unhealthy_boots, word.unhealthy_boots, "{word:?}");
                        continue;
                    }
                    // never two resets in a row, and one request is one visit
                    assert_ne!(d.next, Next::ResetOnce, "{word:?}");
                    assert!(!d.word.is_reset_once && !d.word.rom_request, "{word:?}");
                    assert_eq!(d.word.is_verified, d.next == Next::Firmware, "{word:?}");
                    let is_looping = word.unhealthy_boots >= BOOT_LOOP_LIMIT;
                    let trusts_the_bit =
                        entry == Entry::Reset && word.is_verified && word.unhealthy_boots == 0;
                    let starts = image.header
                        && !word.rom_request
                        && !is_looping
                        && (image.image || trusts_the_bit);
                    assert_eq!(d.next == Next::Firmware, starts, "{entry:?} {word:?}");
                    if starts {
                        assert_eq!(d.word.unhealthy_boots, word.unhealthy_boots + 1);
                        assert_eq!(d.word.fell_back, word.fell_back);
                        assert_eq!(asked.image_checks, u32::from(!trusts_the_bit));
                    } else {
                        assert_eq!(d.word.unhealthy_boots, 0, "{word:?}");
                        let is_rescue = image.header && !word.rom_request && is_looping;
                        assert_eq!(d.word.fell_back, word.fell_back || is_rescue, "{word:?}");
                    }
                }
            }
        }
    }

    /// Resets until the boot page goes somewhere else than the firmware, at most `most`.
    fn starts_until_rom(mut word: BootWord, mut image: Fake, most: usize) -> (usize, BootWord) {
        for starts in 0..most {
            let d = decide(Entry::Reset, BootWord::from_word(word.word()), &mut image);
            word = d.word;
            if d.next == Next::Rom {
                return (starts, word);
            }
        }
        (most, word)
    }

    #[test]
    fn crash_loop_ends_in_the_rom() {
        // after a power cycle: three failed starts, then the ROM, which remembers why
        let (starts, word) = starts_until_rom(BootWord::default(), GOOD, 10);
        assert_eq!(starts, usize::from(BOOT_LOOP_LIMIT));
        assert!(word.fell_back);
        // the ROM's leave: one reset, then the new image, whose healthy mark keeps the fallback to be reported
        let d = decide(Entry::Jump, word, &mut { GOOD });
        assert_eq!(d.next, Next::ResetOnce);
        let d = decide(Entry::Reset, d.word, &mut { GOOD });
        assert_eq!(d.next, Next::Firmware);
        assert!(d.word.healthy().fell_back);
        // the same crashing image left in place loops into the ROM again
        assert_eq!(starts_until_rom(word, GOOD, 10).0, 3);
    }

    #[test]
    fn healthy_boots_never_fall_back() {
        let mut word = BootWord::default();
        let mut image = GOOD;
        for _ in 0..100 {
            let d = decide(Entry::Reset, word, &mut image);
            assert_eq!(d.next, Next::Firmware);
            word = d.word.healthy();
        }
        assert_eq!(image.image_checks, 1, "the CRC runs once per power-on");
    }

    /// An image changed behind the boot page's back, with the bit still set: one start at most.
    #[test]
    fn a_damaged_image_that_slips_past_the_bit_starts_once() {
        let d = decide(Entry::Reset, BootWord::default(), &mut { GOOD });
        assert_eq!(starts_until_rom(d.word.healthy(), DAMAGED, 10).0, 1);
        assert_eq!(starts_until_rom(d.word, DAMAGED, 10).0, 0);
        assert_eq!(starts_until_rom(d.word.healthy(), CUT, 10).0, 0);
    }

    /// The register does not keep what is written: the boot page goes on as after a reset, and does not reset again.
    #[test]
    fn a_register_that_keeps_nothing_starts_the_firmware() {
        let d = decide(Entry::Jump, BootWord::default(), &mut { GOOD });
        assert_eq!(d.next, Next::ResetOnce);
        let d = decide(Entry::Reset, BootWord::default(), &mut { GOOD });
        assert_eq!(d.next, Next::Firmware);
    }
}
