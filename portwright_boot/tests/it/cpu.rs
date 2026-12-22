//! An ARMv6-M core: all the 16-bit instructions of the Cortex-M0+ and the 32-bit ones a program without an operating
//! system uses, exceptions, and the cycles of the Cortex-M0+ manual (table 3-1) at zero wait states.

use crate::chip::{Chip, FLASH_START, Fault, ROM_START, VTOR};
use portwright_boot::image::IMAGE_START;

const SP: usize = 13;
const LR: usize = 14;
const PC: usize = 15;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exception {
    Nmi = 2,
    HardFault = 3,
}

/// How a run ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    Firmware,
    Rom,
    Reset,
    /// A fault inside a fault: the core stands still.
    Lockup,
    /// Still in the boot page after a time it never takes.
    Hang,
}

pub struct Cpu {
    pub chip: Chip,
    pub r: [u32; 16],
    pub are_interrupts_off: bool,
    /// Active exceptions, the innermost last.
    pub active: Vec<Exception>,
    pub steps: u64,
    n: bool,
    z: bool,
    c: bool,
    v: bool,
}

impl Cpu {
    /// The core as a reset, or the ROM's jump, starts the program at the start of the flash.
    pub fn new(mut chip: Chip) -> Self {
        let mut r = [0xDEAD_BEEF; 16];
        r[SP] = chip.read(FLASH_START, 4).expect("the vector table");
        r[PC] = chip.read(FLASH_START + 4, 4).expect("the vector table") & !1;
        chip.is_nmi_pending = false;
        Self {
            chip,
            r,
            are_interrupts_off: false,
            active: Vec::new(),
            steps: 0,
            n: false,
            z: false,
            c: false,
            v: false,
        }
    }

    pub fn sp(&self) -> u32 {
        self.r[SP]
    }

    /// Runs until the program is left. `inject` raises exceptions before the steps it names.
    pub fn run(&mut self, inject: &[(u64, Exception)]) -> End {
        const MOST_STEPS: u64 = 4_000_000;
        while self.steps < MOST_STEPS {
            if let Some(end) = self.is_over() {
                return end;
            }
            let injected = inject.iter().find(|(at, _)| *at == self.steps);
            self.steps += 1;
            let raised = if let Some((_, exception)) = injected {
                Some(*exception)
            } else if self.chip.is_nmi_pending && !self.active.contains(&Exception::Nmi) {
                self.chip.is_nmi_pending = false;
                Some(Exception::Nmi)
            } else {
                None
            };
            let result = match raised {
                Some(exception) => self.enter(exception),
                None => self.step(),
            };
            if result.is_err() && self.enter(Exception::HardFault).is_err() {
                return End::Lockup;
            }
        }
        End::Hang
    }

    fn is_over(&self) -> Option<End> {
        let pc = self.r[PC];
        if self.chip.is_reset_requested {
            Some(End::Reset)
        } else if (IMAGE_START..0x0808_0000).contains(&pc) {
            Some(End::Firmware)
        } else if (ROM_START..ROM_START + 0x7000).contains(&pc) {
            Some(End::Rom)
        } else {
            None
        }
    }

    fn enter(&mut self, exception: Exception) -> Result<(), Fault> {
        let is_nested = self
            .active
            .iter()
            .any(|a| *a == exception || *a == Exception::Nmi);
        if is_nested {
            return Err(Fault);
        }
        let xpsr = u32::from(self.n) << 31
            | u32::from(self.z) << 30
            | u32::from(self.c) << 29
            | u32::from(self.v) << 28
            | 1 << 24
            | self.active.last().map_or(0, |a| *a as u32);
        let padding = self.r[SP] & 4;
        let frame = (self.r[SP] - 32) & !7;
        let pc = self.r[PC];
        let words = [
            self.r[0],
            self.r[1],
            self.r[2],
            self.r[3],
            self.r[12],
            self.r[LR],
            pc,
            xpsr | padding << 7,
        ];
        for (i, word) in words.into_iter().enumerate() {
            self.chip.write(frame + 4 * i as u32, word, 4)?;
        }
        self.r[SP] = frame;
        self.r[LR] = if self.active.is_empty() {
            0xFFFF_FFF9
        } else {
            0xFFFF_FFF1
        };
        self.active.push(exception);
        let table = self.chip.reg(VTOR);
        self.r[PC] = self.chip.read(table + 4 * exception as u32, 4)? & !1;
        self.chip.cycles += 15;
        Ok(())
    }

    /// Leaves the innermost exception.
    fn leave(&mut self, to: u32) -> Result<(), Fault> {
        self.active.pop();
        let is_right = match to {
            0xFFFF_FFF9 => self.active.is_empty(),
            0xFFFF_FFF1 => !self.active.is_empty(),
            _ => false,
        };
        if !is_right {
            return Err(Fault);
        }
        let frame = self.r[SP];
        let mut words = [0; 8];
        for (i, word) in words.iter_mut().enumerate() {
            *word = self.chip.read(frame + 4 * i as u32, 4)?;
        }
        self.r[..4].copy_from_slice(&words[..4]);
        self.r[12] = words[4];
        self.r[LR] = words[5];
        let (pc, xpsr) = (words[6], words[7]);
        if pc & 1 != 0 || xpsr & 1 << 24 == 0 {
            return Err(Fault);
        }
        self.r[PC] = pc;
        self.n = xpsr & 1 << 31 != 0;
        self.z = xpsr & 1 << 30 != 0;
        self.c = xpsr & 1 << 29 != 0;
        self.v = xpsr & 1 << 28 != 0;
        self.r[SP] = frame + 32 + (xpsr >> 7 & 4);
        self.chip.cycles += 13;
        Ok(())
    }

    /// `BX` and `POP` into the PC.
    fn jump(&mut self, to: u32) -> Result<(), Fault> {
        if to >= 0xFFFF_FFF0 && !self.active.is_empty() {
            return self.leave(to);
        }
        if to & 1 == 0 {
            return Err(Fault);
        }
        self.r[PC] = to & !1;
        Ok(())
    }

    fn set_nz(&mut self, value: u32) -> u32 {
        self.n = value >> 31 != 0;
        self.z = value == 0;
        value
    }

    /// `a + b + carry` with all flags; a subtraction adds the inverse with carry 1.
    fn add(&mut self, a: u32, b: u32, carry: bool) -> u32 {
        let wide = u64::from(a) + u64::from(b) + u64::from(carry);
        let sum = wide as u32;
        self.c = wide >> 32 != 0;
        self.v = (a ^ sum) & (b ^ sum) & 1 << 31 != 0;
        self.set_nz(sum)
    }

    fn condition(&self, condition: u32) -> bool {
        let is_met = match condition >> 1 {
            0 => self.z,
            1 => self.c,
            2 => self.n,
            3 => self.v,
            4 => self.c && !self.z,
            5 => self.n == self.v,
            6 => self.n == self.v && !self.z,
            _ => true,
        };
        is_met != (condition & 1 != 0)
    }

    /// One instruction. It takes a cycle; what takes more adds the rest.
    fn step(&mut self) -> Result<(), Fault> {
        let at = self.r[PC];
        let op = self.chip.read(at, 2)?;
        self.r[PC] = at + 2;
        self.chip.cycles += 1;
        let low = |shift: u32| (op >> shift & 7) as usize;
        match op >> 11 {
            0b00000..=0b00111 => self.add_move_shift(op),
            0b01000 => self.data_or_high(op, at)?,
            // LDR literal
            0b01001 => {
                let address = ((at + 4) & !3) + (op & 0xFF) * 4;
                self.r[low(8)] = self.load(address, 4)?;
            }
            0b01010 | 0b01011 => self.load_store_register(op)?,
            0b01100..=0b10001 => {
                let bytes = match op >> 12 {
                    0b0110 => 4,
                    0b0111 => 1,
                    _ => 2,
                };
                let address = self.r[low(3)].wrapping_add((op >> 6 & 0x1F) * bytes);
                if op & 1 << 11 != 0 {
                    self.r[low(0)] = self.load(address, bytes)?;
                } else {
                    self.store(address, self.r[low(0)], bytes)?;
                }
            }
            // STR and LDR on the stack
            0b10010 => self.store(self.r[SP] + (op & 0xFF) * 4, self.r[low(8)], 4)?,
            0b10011 => self.r[low(8)] = self.load(self.r[SP] + (op & 0xFF) * 4, 4)?,
            // ADR, ADD from the stack pointer
            0b10100 => self.r[low(8)] = ((at + 4) & !3) + (op & 0xFF) * 4,
            0b10101 => self.r[low(8)] = self.r[SP] + (op & 0xFF) * 4,
            0b10110 | 0b10111 => self.miscellaneous(op)?,
            0b11000 | 0b11001 => {
                let base = low(8);
                let is_load = op & 1 << 11 != 0;
                let mut address = self.r[base];
                for i in (0..8).filter(|i| op & 1 << i != 0) {
                    if is_load {
                        self.r[i] = self.chip.read(address, 4)?;
                    } else {
                        self.chip.write(address, self.r[i], 4)?;
                    }
                    address += 4;
                    self.chip.cycles += 1;
                }
                if !is_load || op & 1 << base == 0 {
                    self.r[base] = address;
                }
            }
            // B with a condition; 0b1110 is UDF, 0b1111 SVC
            0b11010 | 0b11011 => {
                let condition = op >> 8 & 0xF;
                if condition >= 0b1110 {
                    return Err(Fault);
                }
                if self.condition(condition) {
                    self.branch(at, (op as u8 as i8 as i32) << 1);
                }
            }
            0b11100 => self.branch(at, ((op << 21) as i32) >> 20),
            0b11110 => self.wide(op, at)?,
            _ => return Err(Fault),
        }
        Ok(())
    }

    fn branch(&mut self, at: u32, offset: i32) {
        self.r[PC] = (at + 4).wrapping_add_signed(offset);
        self.chip.cycles += 1;
    }

    fn load(&mut self, address: u32, bytes: u32) -> Result<u32, Fault> {
        self.chip.cycles += 1;
        self.chip.read(address, bytes)
    }

    fn store(&mut self, address: u32, value: u32, bytes: u32) -> Result<(), Fault> {
        self.chip.cycles += 1;
        self.chip.write(address, value, bytes)
    }

    /// LSL, LSR, ASR, ADD, SUB, MOV and CMP with low registers and immediates.
    fn add_move_shift(&mut self, op: u32) {
        let low = |shift: u32| (op >> shift & 7) as usize;
        let (d, m) = (low(0), low(3));
        let immediate = op & 0xFF;
        match op >> 11 {
            kind @ 0..=2 => {
                let by = op >> 6 & 0x1F;
                // LSR and ASR by 0 mean by 32
                let by = if kind != 0 && by == 0 { 32 } else { by };
                self.r[d] = self.shift(kind, self.r[m], by);
            }
            3 => {
                let b = if op & 1 << 10 != 0 {
                    op >> 6 & 7
                } else {
                    self.r[low(6)]
                };
                self.r[d] = if op & 1 << 9 != 0 {
                    self.add(self.r[m], !b, true)
                } else {
                    self.add(self.r[m], b, false)
                };
            }
            4 => self.r[low(8)] = self.set_nz(immediate),
            5 => {
                self.add(self.r[low(8)], !immediate, true);
            }
            6 => self.r[low(8)] = self.add(self.r[low(8)], immediate, false),
            _ => self.r[low(8)] = self.add(self.r[low(8)], !immediate, true),
        }
    }

    /// LSL (0), LSR (1) or ASR (2) with the carry they leave.
    fn shift(&mut self, kind: u32, value: u32, by: u32) -> u32 {
        if by == 0 {
            return self.set_nz(value);
        }
        let by = by.min(33);
        let wide = match kind {
            0 => u64::from(value) << by,
            1 => (u64::from(value) << 32) >> by,
            _ => ((i64::from(value as i32) << 32) >> by) as u64,
        };
        let result = if kind == 0 {
            self.c = wide >> 32 & 1 != 0;
            wide as u32
        } else {
            self.c = wide >> 31 & 1 != 0;
            (wide >> 32) as u32
        };
        self.set_nz(result)
    }

    /// Data processing with low registers; ADD, CMP, MOV with high ones; BX and BLX.
    fn data_or_high(&mut self, op: u32, at: u32) -> Result<(), Fault> {
        let (d, m) = ((op & 7) as usize, (op >> 3 & 7) as usize);
        if op & 1 << 10 == 0 {
            let (a, b) = (self.r[d], self.r[m]);
            match op >> 6 & 0xF {
                0 => self.r[d] = self.set_nz(a & b),
                1 => self.r[d] = self.set_nz(a ^ b),
                2 => self.r[d] = self.shift(0, a, b & 0xFF),
                3 => self.r[d] = self.shift(1, a, b & 0xFF),
                4 => self.r[d] = self.shift(2, a, b & 0xFF),
                5 => self.r[d] = self.add(a, b, self.c),
                6 => self.r[d] = self.add(a, !b, self.c),
                7 => {
                    let result = a.rotate_right(b & 31);
                    if b & 0xFF != 0 {
                        self.c = result >> 31 != 0;
                    }
                    self.r[d] = self.set_nz(result);
                }
                8 => {
                    self.set_nz(a & b);
                }
                9 => self.r[d] = self.add(0, !b, true),
                10 => {
                    self.add(a, !b, true);
                }
                11 => {
                    self.add(a, b, false);
                }
                12 => self.r[d] = self.set_nz(a | b),
                13 => self.r[d] = self.set_nz(a.wrapping_mul(b)),
                14 => self.r[d] = self.set_nz(a & !b),
                _ => self.r[d] = self.set_nz(!b),
            }
            return Ok(());
        }
        let m = (op >> 3 & 0xF) as usize;
        let d = d | (op >> 4 & 8) as usize;
        let value = |r: usize| if r == PC { at + 4 } else { self.r[r] };
        let (a, b) = (value(d), value(m));
        match op >> 8 & 3 {
            kind @ (0 | 2) => {
                let result = if kind == 0 { a.wrapping_add(b) } else { b };
                match d {
                    PC => {
                        self.r[PC] = result & !1;
                        self.chip.cycles += 1;
                    }
                    SP => self.r[SP] = result & !3,
                    _ => self.r[d] = result,
                }
            }
            1 => {
                self.add(a, !b, true);
            }
            _ => {
                if op & 1 << 7 != 0 {
                    self.r[LR] = (at + 2) | 1;
                }
                self.chip.cycles += 1;
                self.jump(b)?;
            }
        }
        Ok(())
    }

    fn load_store_register(&mut self, op: u32) -> Result<(), Fault> {
        let low = |shift: u32| (op >> shift & 7) as usize;
        let address = self.r[low(3)].wrapping_add(self.r[low(6)]);
        let t = low(0);
        match op >> 9 & 7 {
            0 => self.store(address, self.r[t], 4)?,
            1 => self.store(address, self.r[t], 2)?,
            2 => self.store(address, self.r[t], 1)?,
            3 => self.r[t] = self.load(address, 1)? as u8 as i8 as u32,
            4 => self.r[t] = self.load(address, 4)?,
            5 => self.r[t] = self.load(address, 2)?,
            6 => self.r[t] = self.load(address, 1)?,
            _ => self.r[t] = self.load(address, 2)? as u16 as i16 as u32,
        }
        Ok(())
    }

    fn miscellaneous(&mut self, op: u32) -> Result<(), Fault> {
        let (d, m) = ((op & 7) as usize, (op >> 3 & 7) as usize);
        let value = self.r[m];
        match op >> 8 & 0xF {
            0 => {
                let by = (op & 0x7F) * 4;
                self.r[SP] = if op & 1 << 7 != 0 {
                    self.r[SP] - by
                } else {
                    self.r[SP] + by
                };
            }
            2 => {
                self.r[d] = match op >> 6 & 3 {
                    0 => value as u16 as i16 as u32,
                    1 => value as u8 as i8 as u32,
                    2 => value & 0xFFFF,
                    _ => value & 0xFF,
                }
            }
            // PUSH
            4 | 5 => {
                let list = op & 0xFF | (op & 1 << 8) << 6;
                self.r[SP] -= 4 * list.count_ones();
                let mut address = self.r[SP];
                for i in (0..16).filter(|i| list & 1 << i != 0) {
                    self.store(address, self.r[i], 4)?;
                    address += 4;
                }
            }
            // CPSIE i, CPSID i
            6 if op & 0xEF == 0x62 => self.are_interrupts_off = op & 1 << 4 != 0,
            10 => {
                self.r[d] = match op >> 6 & 3 {
                    0 => value.swap_bytes(),
                    1 => value.swap_bytes().rotate_right(16),
                    3 => value.swap_bytes() as i16 as u32,
                    _ => return Err(Fault),
                }
            }
            // POP
            12 | 13 => {
                let mut address = self.r[SP];
                for i in (0..8).filter(|i| op & 1 << i != 0) {
                    self.r[i] = self.load(address, 4)?;
                    address += 4;
                }
                let is_return = op & 1 << 8 != 0;
                self.r[SP] = address + if is_return { 4 } else { 0 };
                if is_return {
                    self.chip.cycles += 2;
                    let to = self.load(address, 4)?;
                    self.jump(to)?;
                }
            }
            // NOP and the other hints
            15 => {}
            _ => return Err(Fault),
        }
        Ok(())
    }

    /// BL, MSR, MRS and the barriers.
    fn wide(&mut self, op: u32, at: u32) -> Result<(), Fault> {
        let second = self.chip.read(at + 2, 2)?;
        self.r[PC] = at + 4;
        self.chip.cycles += 2;
        if second & 0xD000 == 0xD000 {
            let s = op >> 10 & 1;
            let i1 = !(second >> 13 ^ s) & 1;
            let i2 = !(second >> 11 ^ s) & 1;
            let offset = s << 24 | i1 << 23 | i2 << 22 | (op & 0x3FF) << 12 | (second & 0x7FF) << 1;
            self.r[LR] = (at + 4) | 1;
            self.r[PC] = (at + 4).wrapping_add_signed(((offset << 7) as i32) >> 7);
            return Ok(());
        }
        let register = second & 0xFF;
        match op & 0xFFF0 {
            // MSR: CONTROL to 0 and MSP are all there is to write
            0xF380 => {
                let value = self.r[(op & 0xF) as usize];
                match register {
                    8 => self.r[SP] = value & !3,
                    20 => assert_eq!(value, 0, "CONTROL: privileged, main stack"),
                    _ => return Err(Fault),
                }
            }
            // DSB, DMB, ISB
            0xF3B0 if matches!(second >> 4 & 0xF, 4..=6) => {}
            _ => return Err(Fault),
        }
        Ok(())
    }
}
