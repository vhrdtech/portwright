//! The boot word and how a start is told from a jump.
//!
//! Firmware updates go through the STM32 ROM bootloader (USB DFU, AN2606): `device.boot.reboot(Updater)` writes a
//! request into the [boot word](BootWord) and resets; the boot page finds it, clears it and jumps to the ROM from
//! the reset state (AN2606 §4.1). The ROM reports [rom_serial] as its USB serial number, and so does the firmware,
//! so a host follows the board into the ROM and back. When the ROM leaves DFU it jumps to the boot page with its
//! own clocks, USB and vector table set up; [Entered::from_reset] tells that start apart, and the boot page resets
//! once to start clean.
//!
//! A firmware that crashes as it starts is caught by a count in the same word (FW-45): the boot page counts every
//! start of the firmware, a healthy one (USB configured, or [HEALTHY_AFTER_S] up) clears the count, and after
//! [BOOT_LOOP_LIMIT] starts without that mark the next one goes to the ROM bootloader.

/// TAMP_BKP4R, the last of the five TAMP backup registers (RM0444 §31.6.12): the [BootWord]. `bkp_cnt!` counters
/// get the four below it (`BKPSRAM` in `fw/portwright/memory.x`).
pub const TAMP_BKP_BOOT: u32 = 0x4000_B110;

/// Where the ROM bootloader's vector table starts on the STM32G0B1 (AN2606 Table 2, system memory): initial MSP,
/// then the reset vector.
pub const ROM_BOOTLOADER: u32 = 0x1FFF_0000;

/// Upper half of a valid boot word. Anything else (0 after a backup domain reset, noise) is [BootWord::default].
const TAG: u32 = 0xB007_0000;
/// Bit of the ROM bootloader request.
const ROM_REQUEST: u8 = 1 << 7;
/// Bit of [BootWord::fell_back].
const FELL_BACK: u8 = 1 << 6;
/// Bit of [BootWord::is_reset_once].
const RESET_ONCE: u8 = 1 << 5;
/// Bit of [BootWord::is_verified].
const VERIFIED: u8 = 1 << 4;
/// Bits of [BootWord::unhealthy_boots].
const UNHEALTHY_BOOTS: u8 = 0xF;

/// Starts in a row without a healthy mark after which the next one goes to the ROM bootloader (FW-45).
pub const BOOT_LOOP_LIMIT: u8 = 3;

/// Seconds up after which a boot is healthy even without a USB host (FW-45): a dongle that only charges never
/// configures its USB, and runs far longer than this. A firmware that crashes later than this, or after its USB was
/// configured, is not caught (the host can still reach `device.boot` then).
pub const HEALTHY_AFTER_S: u64 = 10;

/// What one start leaves for the next in [TAMP_BKP_BOOT]. Survives a system reset, not a power cycle (no VBAT on
/// B153), which clears it: no request, no count, nothing verified.
///
/// | bits  | field                                    | set by                         | cleared by                       |
/// |-------|------------------------------------------|--------------------------------|----------------------------------|
/// | 31:16 | `0xB007`, the tag                        | every write                    | a backup domain reset            |
/// | 15:8  | the inverse of bits 7:0                  | every write                    |                                  |
/// | 7     | [rom_request](Self::rom_request)         | `reboot(Updater)`              | the boot page                    |
/// | 6     | [fell_back](Self::fell_back)             | the boot page                  | `reboot(Updater)`, a power cycle |
/// | 5     | [is_reset_once](Self::is_reset_once)     | the boot page before its reset | the boot page after it           |
/// | 4     | [is_verified](Self::is_verified)         | the boot page as it starts the firmware | the boot page as it starts |
/// | 3:0   | [unhealthy_boots](Self::unhealthy_boots) | the boot page                  | the [healthy](Self::healthy) mark |
///
/// A word with a wrong tag or inverse holds nothing, so a flipped bit never reads as another flag.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct BootWord {
    /// Go to the ROM bootloader at the next start.
    pub rom_request: bool,
    /// The ROM bootloader took over after a boot loop (FW-45): `device.dfu.node` reports the last update as
    /// `Outcome::Recovery` until the next requested update or a power cycle.
    pub fell_back: bool,
    /// The boot page was entered by a jump and resets once for a clean start. It never does so twice in a row.
    pub is_reset_once: bool,
    /// The image passed its CRC since the last power-on or visit to the ROM bootloader.
    pub is_verified: bool,
    /// Boots since the last healthy mark, this one included once counted (up to 15).
    pub unhealthy_boots: u8,
}

impl BootWord {
    /// The word as read from the register.
    pub fn from_word(word: u32) -> Self {
        let [low, inverse, ..] = word.to_le_bytes();
        if word & 0xFFFF_0000 != TAG || inverse != !low {
            return Self::default();
        }
        Self::from_low(low)
    }

    pub(crate) fn from_low(low: u8) -> Self {
        Self {
            rom_request: low & ROM_REQUEST != 0,
            fell_back: low & FELL_BACK != 0,
            is_reset_once: low & RESET_ONCE != 0,
            is_verified: low & VERIFIED != 0,
            unhealthy_boots: low & UNHEALTHY_BOOTS,
        }
    }

    /// The word to write to the register.
    pub fn word(self) -> u32 {
        let flag = |is_set: bool, bit: u8| if is_set { bit } else { 0 };
        let low = flag(self.rom_request, ROM_REQUEST)
            | flag(self.fell_back, FELL_BACK)
            | flag(self.is_reset_once, RESET_ONCE)
            | flag(self.is_verified, VERIFIED)
            | self.unhealthy_boots.min(UNHEALTHY_BOOTS);
        TAG | u32::from(!low) << 8 | u32::from(low)
    }

    /// This boot is healthy (USB configured, or [HEALTHY_AFTER_S] up): the count starts over.
    pub fn healthy(self) -> Self {
        Self {
            unhealthy_boots: 0,
            ..self
        }
    }

    /// What `device.boot.reboot` writes: into the ROM bootloader (`rom`) or the firmware. A requested update ends
    /// the story of an earlier fallback; a reboot into the firmware keeps it and the count.
    pub fn reboot(self, rom: bool) -> Self {
        Self {
            rom_request: rom,
            fell_back: self.fell_back && !rom,
            ..self
        }
    }
}

/// RCC_CFGR.SWS when the system clock is HSISYS, as after any reset (RM0444 §5.4.3, bits 5:3).
const SWS_HSISYS: u32 = 0;

/// The registers that say how the firmware was entered, read before anything is changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entered {
    /// RCC_CFGR.
    pub rcc_cfgr: u32,
    /// RCC_APBENR1 (USBEN, bit 13, among the peripheral clocks).
    pub rcc_apbenr1: u32,
    /// SCB.VTOR.
    pub vtor: u32,
    /// NVIC_ISER: interrupts enabled.
    pub nvic_iser: u32,
}

/// RCC_APBENR1.USBEN.
const USBEN: u32 = 1 << 13;

impl Entered {
    /// The firmware started from a reset: system clock HSISYS, the USB clock off, no interrupt enabled and VTOR on
    /// address 0 (its reset value, flash aliased there) or on the firmware's own vector table at `own_vectors`. A
    /// jump from the ROM bootloader's leave fails at least one: it runs from HSI48 or the PLL, with its USB and
    /// its vector table.
    pub fn from_reset(&self, own_vectors: u32) -> bool {
        let sws = (self.rcc_cfgr >> 3) & 0b111;
        sws == SWS_HSISYS
            && self.rcc_apbenr1 & USBEN == 0
            && self.nvic_iser == 0
            && (self.vtor == 0 || self.vtor == own_vectors)
    }
}

/// Length of [rom_serial] in ASCII.
pub const SERIAL_LEN: usize = 12;

/// The USB serial number the STM32 ROM bootloader reports in DFU mode for the 96-bit unique id `uid` (UID[31:0],
/// UID[63:32], UID[95:64]), in the form of ST's USB device library (wire_weaver `ww_stm32_dfu::rom_serial`): the sum
/// of the first and third word as 8 hex digits, then the upper 16 bits of the second word as 4, upper case.
pub fn rom_serial(uid: [u32; 3]) -> [u8; SERIAL_LEN] {
    let value = ((uid[0].wrapping_add(uid[2]) as u64) << 16) | (uid[1] >> 16) as u64;
    let mut out = [0; SERIAL_LEN];
    for (i, digit) in out.iter_mut().enumerate() {
        let nibble = (value >> (4 * (SERIAL_LEN - 1 - i))) & 0xF;
        *digit = b"0123456789ABCDEF"[nibble as usize];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boot_word_round_trip() {
        for low in 0..=u8::MAX {
            let word = BootWord::from_low(low);
            assert_eq!(word.word() as u8, low);
            assert_eq!(BootWord::from_word(word.word()), word);
        }
        let full = BootWord {
            unhealthy_boots: 200,
            ..BootWord::default()
        };
        assert_eq!(full.word(), 0xB007_F00F);
    }

    /// One flipped bit never turns into another flag: the word is empty then.
    #[test]
    fn a_flipped_bit_empties_the_word() {
        for low in 0..=u8::MAX {
            for bit in 0..32 {
                let word = BootWord::from_low(low).word() ^ (1 << bit);
                assert_eq!(BootWord::from_word(word), BootWord::default(), "{word:#x}");
            }
        }
    }

    #[test]
    fn reboot_requests() {
        let fell_back = BootWord {
            fell_back: true,
            unhealthy_boots: 1,
            ..BootWord::default()
        };
        // a requested update ends the fallback's story, a reboot into the firmware keeps it
        assert_eq!(
            fell_back.reboot(true),
            BootWord {
                rom_request: true,
                unhealthy_boots: 1,
                ..BootWord::default()
            }
        );
        assert_eq!(fell_back.reboot(false), fell_back);
    }

    #[test]
    fn boot_word_without_tag_is_empty() {
        // a backup domain reset, noise, or a word without the inverse
        for word in [0, 0xFFFF_FFFF, 0x0000_7F80, 0xB006_7F80, 0xB007_8000] {
            assert_eq!(BootWord::from_word(word), BootWord::default());
        }
    }

    const OWN: u32 = 0x0800_0000;

    fn reset() -> Entered {
        Entered {
            rcc_cfgr: 0,
            rcc_apbenr1: 0,
            vtor: 0,
            nvic_iser: 0,
        }
    }

    #[test]
    fn from_reset() {
        assert!(reset().from_reset(OWN));
        assert!(
            Entered {
                vtor: OWN,
                ..reset()
            }
            .from_reset(OWN)
        );
    }

    #[test]
    fn jumped_from_the_rom() {
        // each fact alone gives the jump away
        assert!(
            !Entered {
                vtor: ROM_BOOTLOADER,
                ..reset()
            }
            .from_reset(OWN)
        );
        assert!(
            !Entered {
                rcc_cfgr: 0b010 << 3,
                ..reset()
            }
            .from_reset(OWN)
        );
        assert!(
            !Entered {
                rcc_apbenr1: USBEN,
                ..reset()
            }
            .from_reset(OWN)
        );
        assert!(
            !Entered {
                nvic_iser: 1 << 8,
                ..reset()
            }
            .from_reset(OWN)
        );
        // SW (bits 2:0) asking for another clock does not count, SWS (5:3) does
        assert!(
            Entered {
                rcc_cfgr: 0b010,
                ..reset()
            }
            .from_reset(OWN)
        );
    }

    #[test]
    fn rom_serial_on_a_b153a() {
        // B153A on a dev PC, 21 Oct 2026: firmware serial (the UID as 24 hex) 530016000A50315448313520, ROM DFU
        // serial 204B319B5431
        assert_eq!(
            &rom_serial([0x0016_0053, 0x5431_500A, 0x2035_3148]),
            b"204B319B5431"
        );
    }

    #[test]
    fn rom_serial_vectors() {
        // the vectors of ww_stm32_dfu::rom_serial
        assert_eq!(
            &rom_serial([0x0000_0010, 0x1234_5678, 0x0000_0001]),
            b"000000111234"
        );
        assert_eq!(
            &rom_serial([0xFFFF_FFFF, 0xABCD_0000, 0x0000_0002]),
            b"00000001ABCD"
        );
    }
}
