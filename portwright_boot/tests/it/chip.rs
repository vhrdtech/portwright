//! The parts of an STM32G0B1 the boot page uses: flash with its ECC, the first RAM, and a few registers with what
//! RM0444 says about them. Anything else is a fault, as a wrong address is on the chip, and is noted in
//! [`Chip::strays`].

use portwright_boot::watchdog::{IWDG_KR, IWDG_PR, KEY_ACCESS, KEY_START};
use std::collections::BTreeMap;

pub const FLASH_START: u32 = 0x0800_0000;
const FLASH_BYTES: u32 = 512 * 1024;
const RAM_START: u32 = 0x2000_0000;
const RAM_BYTES: u32 = 144 * 1024;
/// All the boot page may use; an access above is a stray one.
const PAGE_RAM_BYTES: u32 = 1024;
pub const ROM_START: u32 = 0x1FFF_0000;
const ROM_BYTES: u32 = 0x7000;
/// The ROM's stack; every vector of the model's ROM is its reset vector.
pub const ROM_STACK: u32 = 0x2000_2000;

pub const RCC_CFGR: u32 = 0x4002_1008;
const RCC_AHBRSTR: u32 = 0x4002_1028;
pub const RCC_AHBENR: u32 = 0x4002_1038;
pub const RCC_APBENR1: u32 = 0x4002_103C;
const CRC_BIT: u32 = 1 << 12;
pub const RCC_APBENR2: u32 = 0x4002_1040;
const RCC_APBRSTR1: u32 = 0x4002_102C;
pub const UCPD1_BIT: u32 = 1 << 25;
const UCPD1_CFGR1: u32 = 0x4000_A000;
const UCPD1_CR: u32 = 0x4000_A00C;
const SYSCFG_CFGR1: u32 = 0x4001_0000;
const UCPD1_STROBE: u32 = 1 << 9;
const PWREN: u32 = 1 << 28;
const RTCAPBEN: u32 = 1 << 10;
pub const PWR_CR1: u32 = 0x4000_7000;
pub const DBP: u32 = 1 << 8;
pub const BOOT_WORD: u32 = 0x4000_B110;
/// `DBGEN` in `RCC_APBENR1`.
pub const DBGEN: u32 = 1 << 27;
pub const DBG_APB_FZ1: u32 = 0x4001_5808;
const CRC_DR: u32 = 0x4002_3000;
const CRC_CR: u32 = 0x4002_3008;
const FLASH_ECCR: u32 = 0x4002_2018;
const FLASH_ECCR2: u32 = 0x4002_201C;
const ECCD: u32 = 1 << 31;
pub const SYST_CSR: u32 = 0xE000_E010;
pub const NVIC_ISER: u32 = 0xE000_E100;
const NVIC_ICER: u32 = 0xE000_E180;
const NVIC_ICPR: u32 = 0xE000_E280;
pub const VTOR: u32 = 0xE000_ED08;
const AIRCR: u32 = 0xE000_ED0C;

/// A bus fault.
#[derive(Debug)]
pub struct Fault;

pub struct Chip {
    pub flash: Vec<u8>,
    /// Doublewords that fail their ECC.
    pub bad: Vec<u32>,
    ram: Vec<u8>,
    /// Registers, at their reset value when absent.
    regs: BTreeMap<u32, u32>,
    pub nvic_pending: u32,
    /// The boot word's register keeps what is written.
    pub is_backup_working: bool,
    pub is_nmi_pending: bool,
    pub is_reset_requested: bool,
    pub strays: Vec<u32>,
    /// When the strobe handed the receptacle's CC pins to UCPD1, a sink by then.
    pub strobed_at: Option<u64>,
    /// When UCPD1 was reset and its Rd went.
    pub rd_gone_at: Option<u64>,
    /// The watchdog runs since then; `watchdog_prescaler` is its `IWDG_PR`.
    pub watchdog_at: Option<u64>,
    pub watchdog_prescaler: u32,
    is_watchdog_open: bool,
    pub cycles: u64,
    /// When the CRC unit has taken the last word in.
    crc_free_at: u64,
}

impl Chip {
    pub fn new(flash_start: &[u8]) -> Self {
        let mut flash = vec![0xFF; FLASH_BYTES as usize];
        flash[..flash_start.len()].copy_from_slice(flash_start);
        Self {
            flash,
            bad: Vec::new(),
            ram: vec![0xA5; RAM_BYTES as usize],
            regs: BTreeMap::new(),
            nvic_pending: 0,
            is_backup_working: true,
            is_nmi_pending: false,
            is_reset_requested: false,
            strays: Vec::new(),
            strobed_at: None,
            rd_gone_at: None,
            watchdog_at: None,
            watchdog_prescaler: 0,
            is_watchdog_open: false,
            cycles: 0,
            crc_free_at: 0,
        }
    }

    pub fn reg(&self, address: u32) -> u32 {
        let reset = match address {
            RCC_AHBENR => 0x100,
            PWR_CR1 => 0x208,
            CRC_DR => u32::MAX,
            _ => 0,
        };
        self.regs.get(&address).copied().unwrap_or(reset)
    }

    pub fn set_reg(&mut self, address: u32, value: u32) {
        self.regs.insert(address, value);
    }

    pub fn crc_is_reset(&self) -> bool {
        !self.regs.contains_key(&CRC_CR) && !self.regs.contains_key(&CRC_DR)
    }

    pub fn is_receptacle_sink(&self) -> bool {
        self.reg(RCC_APBENR1) & UCPD1_BIT != 0
            && self.reg(UCPD1_CFGR1) == 0x8002_3C0C
            && self.reg(UCPD1_CR) == 0xE00
    }

    fn has_backup_clocks(&self) -> bool {
        self.reg(RCC_APBENR1) & (PWREN | RTCAPBEN) == PWREN | RTCAPBEN
    }

    /// Memory at `address`: which array, and where in it. The flash is also at address 0.
    fn memory(&self, address: u32, bytes: u32) -> Option<(&[u8], usize)> {
        let within = |start: u32, size: u32| {
            let offset = address.checked_sub(start)?;
            (offset + bytes <= size).then_some(offset as usize)
        };
        within(FLASH_START, FLASH_BYTES)
            .or_else(|| within(0, FLASH_BYTES))
            .map(|at| (&self.flash[..], at))
            .or_else(|| within(RAM_START, RAM_BYTES).map(|at| (&self.ram[..], at)))
    }

    fn stray<T>(&mut self, address: u32) -> Result<T, Fault> {
        self.strays.push(address);
        Err(Fault)
    }

    /// Reads 1, 2 or 4 bytes.
    pub fn read(&mut self, address: u32, bytes: u32) -> Result<u32, Fault> {
        if !address.is_multiple_of(bytes) {
            return self.stray(address);
        }
        if let Some((memory, at)) = self.memory(address, bytes) {
            let value = (0..bytes as usize).rfold(0, |v, i| v << 8 | u32::from(memory[at + i]));
            if self.bad.contains(&(address & !7)) {
                let eccr = if address < FLASH_START + FLASH_BYTES / 2 {
                    FLASH_ECCR
                } else {
                    FLASH_ECCR2
                };
                self.is_nmi_pending |= self.reg(eccr) & ECCD == 0;
                self.set_reg(eccr, ECCD);
            }
            if (RAM_START + PAGE_RAM_BYTES..RAM_START + RAM_BYTES).contains(&address) {
                self.strays.push(address);
            }
            return Ok(value);
        }
        if (ROM_START..ROM_START + ROM_BYTES).contains(&address) {
            let is_stack = address == ROM_START;
            return Ok(if is_stack {
                ROM_STACK
            } else {
                ROM_START + 0x401
            });
        }
        if bytes != 4 {
            return self.stray(address);
        }
        match address {
            RCC_CFGR | RCC_AHBRSTR | RCC_AHBENR | RCC_APBENR1 | RCC_APBENR2 | SYST_CSR
            | NVIC_ISER | VTOR => Ok(self.reg(address)),
            SYSCFG_CFGR1 if self.reg(RCC_APBENR2) & 1 != 0 => Ok(self.reg(address)),
            PWR_CR1 if self.reg(RCC_APBENR1) & PWREN != 0 => Ok(self.reg(address)),
            DBG_APB_FZ1 if self.reg(RCC_APBENR1) & DBGEN != 0 => Ok(self.reg(address)),
            BOOT_WORD if self.has_backup_clocks() => Ok(self.reg(address)),
            CRC_DR if self.reg(RCC_AHBENR) & CRC_BIT != 0 => {
                // zlib's order: input and output reversed, as CRC_CR says
                assert_eq!(self.reg(CRC_CR), 0xE0, "the CRC set-up");
                Ok(self.reg(CRC_DR).reverse_bits())
            }
            _ => self.stray(address),
        }
    }

    pub fn write(&mut self, address: u32, value: u32, bytes: u32) -> Result<(), Fault> {
        if !address.is_multiple_of(bytes) {
            return self.stray(address);
        }
        if let Some(at) = address.checked_sub(RAM_START)
            && at + bytes <= RAM_BYTES
        {
            if at >= PAGE_RAM_BYTES {
                self.strays.push(address);
            }
            let at = at as usize;
            self.ram[at..at + bytes as usize]
                .copy_from_slice(&value.to_le_bytes()[..bytes as usize]);
            return Ok(());
        }
        if bytes != 4 {
            return self.stray(address);
        }
        match address {
            RCC_AHBRSTR => {
                assert_eq!(value & !CRC_BIT, 0, "resets only the CRC unit");
                if value & CRC_BIT != 0 {
                    self.regs.remove(&CRC_CR);
                    self.regs.remove(&CRC_DR);
                }
                self.set_reg(address, value);
            }
            RCC_APBRSTR1 => {
                assert_eq!(value & !UCPD1_BIT, 0, "resets only UCPD1");
                if value & UCPD1_BIT != 0 {
                    self.rd_gone_at = self.strobed_at.map(|_| self.cycles);
                    self.regs.remove(&UCPD1_CFGR1);
                    self.regs.remove(&UCPD1_CR);
                }
            }
            UCPD1_CFGR1 if self.reg(RCC_APBENR1) & UCPD1_BIT != 0 => {
                // the other fields only while UCPDEN is 0
                let is_on = self.reg(address) >> 31 != 0;
                if !is_on || value >> 31 == 0 {
                    self.set_reg(address, value);
                }
            }
            UCPD1_CR if self.reg(RCC_APBENR1) & UCPD1_BIT != 0 => self.set_reg(address, value),
            SYSCFG_CFGR1 if self.reg(RCC_APBENR2) & 1 != 0 => {
                assert_eq!(
                    value, UCPD1_STROBE,
                    "strobes only UCPD1; the bit reads back as 0"
                );
                assert!(self.is_receptacle_sink(), "strobed before UCPD1 is a sink");
                self.strobed_at = self.strobed_at.or(Some(self.cycles));
            }
            RCC_AHBENR | RCC_APBENR1 | RCC_APBENR2 | SYST_CSR | VTOR => {
                self.set_reg(address, value);
            }
            PWR_CR1 if self.reg(RCC_APBENR1) & PWREN != 0 => self.set_reg(address, value),
            DBG_APB_FZ1 if self.reg(RCC_APBENR1) & DBGEN != 0 => self.set_reg(address, value),
            IWDG_KR => match value {
                KEY_START => self.watchdog_at = self.watchdog_at.or(Some(self.cycles)),
                KEY_ACCESS => self.is_watchdog_open = true,
                // any other key closes IWDG_PR again (RM0444 28.4.1)
                _ => self.is_watchdog_open = false,
            },
            IWDG_PR => {
                assert!(self.is_watchdog_open, "IWDG_PR without its key");
                self.watchdog_prescaler = value;
            }
            BOOT_WORD if self.has_backup_clocks() => {
                if self.reg(PWR_CR1) & DBP != 0 && self.is_backup_working {
                    self.set_reg(address, value);
                }
            }
            CRC_CR if self.reg(RCC_AHBENR) & CRC_BIT != 0 => {
                self.set_reg(CRC_CR, value & !1);
                if value & 1 != 0 {
                    self.set_reg(CRC_DR, u32::MAX);
                }
            }
            CRC_DR if self.reg(RCC_AHBENR) & CRC_BIT != 0 => {
                // 4 cycles a word with room for one more word meanwhile (RM0444 CRC, "input buffer")
                self.cycles = self.cycles.max(self.crc_free_at.saturating_sub(4));
                self.crc_free_at = self.crc_free_at.max(self.cycles) + 4;
                let mut crc = self.reg(CRC_DR) ^ value.reverse_bits();
                for _ in 0..32 {
                    crc = (crc << 1) ^ (0x04C1_1DB7 & (crc >> 31).wrapping_neg());
                }
                self.set_reg(CRC_DR, crc);
            }
            FLASH_ECCR | FLASH_ECCR2 => {
                let left = self.reg(address) & !(value & ECCD);
                self.set_reg(address, left);
            }
            NVIC_ICER => self.set_reg(NVIC_ISER, self.reg(NVIC_ISER) & !value),
            NVIC_ICPR => self.nvic_pending &= !value,
            AIRCR => {
                assert_eq!(value, 0x05FA_0004, "a system reset");
                self.is_reset_requested = true;
            }
            _ => return self.stray(address),
        }
        Ok(())
    }
}
