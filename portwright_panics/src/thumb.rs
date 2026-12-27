//! How the instructions of an ARMv6-M image lead to each other: enough of the decoder to walk back from a call.

use std::collections::HashMap;

/// What runs after an instruction.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    /// The next one.
    Next,
    /// The next one or this address.
    Branch(u32),
    /// This address.
    Jump(u32),
    /// The function there, then the next one.
    Call(u32),
    /// Nothing the instruction itself names: a return, a jump table, an undefined instruction.
    End,
}

/// The instruction at the start of `code`, which lies at `at`, and its length in bytes. `None` when it is cut off.
fn decode(code: &[u8], at: u32) -> Option<(Flow, u32)> {
    let half = |i: usize| {
        Some(u32::from(u16::from_le_bytes([
            *code.get(i)?,
            *code.get(i + 1)?,
        ])))
    };
    let first = half(0)?;
    let pc = at.wrapping_add(4);
    // sign extension of the low `bits` of a value
    let signed = |v: u32, bits: u32| ((v << (32 - bits)) as i32 >> (32 - bits)) as u32;
    if first >> 11 >= 0b11101 {
        let second = half(2)?;
        // BL, the only 32 bit instruction of ARMv6-M that leads elsewhere (ARMv6-M manual DDI0419E, A6.7.13)
        if first >> 11 == 0b11110 && second & 0xd000 == 0xd000 {
            let s = first >> 10 & 1;
            let i1 = 1 ^ (second >> 13 & 1) ^ s;
            let i2 = 1 ^ (second >> 11 & 1) ^ s;
            let offset =
                s << 24 | i1 << 23 | i2 << 22 | (first & 0x3ff) << 12 | (second & 0x7ff) << 1;
            return Some((Flow::Call(pc.wrapping_add(signed(offset, 25))), 4));
        }
        return Some((Flow::Next, 4));
    }
    let flow = match first {
        // 14 is UDF, 15 is SVC
        0xd000..=0xddff => Flow::Branch(pc.wrapping_add(signed((first & 0xff) << 1, 9))),
        0xde00..=0xdeff => Flow::End,
        0xe000..=0xe7ff => Flow::Jump(pc.wrapping_add(signed((first & 0x7ff) << 1, 12))),
        // BX, POP with PC, and MOV and ADD to PC
        _ if first & 0xff80 == 0x4700
            || first & 0xff00 == 0xbd00
            || first & 0xff87 == 0x4687
            || first & 0xff87 == 0x4487 =>
        {
            Flow::End
        }
        _ => Flow::Next,
    };
    Some((flow, 2))
}

/// The instructions of an image and what leads to each.
#[derive(Default)]
pub struct Code {
    flow: HashMap<u32, Flow>,
    before: HashMap<u32, Vec<u32>>,
}

impl Code {
    /// Adds `code`, instructions without data between them, which lie at `at`. A `bl` to an address that is no function's
    /// `is_start` is a jump: the compiler takes it inside a long function, where `b` does not reach.
    pub fn add(&mut self, code: &[u8], mut at: u32, is_start: impl Fn(u32) -> bool) {
        let mut rest = code;
        while let Some((flow, len)) = decode(rest, at) {
            let flow = match flow {
                Flow::Call(to) if !is_start(to) => Flow::Jump(to),
                flow => flow,
            };
            let next = at.wrapping_add(len);
            self.flow.insert(at, flow);
            if matches!(flow, Flow::Next | Flow::Branch(_) | Flow::Call(_)) {
                self.before.entry(next).or_default().push(at);
            }
            if let Flow::Branch(to) | Flow::Jump(to) = flow {
                self.before.entry(to).or_default().push(at);
            }
            rest = rest.get(len as usize..).unwrap_or_default();
            at = next;
        }
    }

    /// Every instruction that goes to another function or may: a call or a jump, with where it goes.
    pub fn calls(&self) -> impl Iterator<Item = (u32, u32)> {
        self.flow.iter().filter_map(|(&at, &flow)| match flow {
            Flow::Call(to) | Flow::Jump(to) => Some((at, to)),
            _ => None,
        })
    }

    /// Whether the code from `at` on runs into a call of a function that `panics`, whatever it finds.
    fn fails(&self, mut at: u32, panics: impl Fn(u32) -> bool) -> bool {
        // longer than any of them, and an end for a loop
        for _ in 0..64 {
            match self.flow.get(&at) {
                Some(Flow::Call(to) | Flow::Jump(to)) if panics(*to) => return true,
                Some(Flow::Jump(to)) => at = *to,
                Some(Flow::Call(_)) => at = at.wrapping_add(4),
                // a wide instruction that leads nowhere else: the next one is no start of one
                Some(Flow::Next) => {
                    let narrow = at.wrapping_add(2);
                    let is_narrow = self.flow.contains_key(&narrow);
                    at = if is_narrow {
                        narrow
                    } else {
                        at.wrapping_add(4)
                    };
                }
                Some(Flow::Branch(_) | Flow::End) | None => return false,
            }
        }
        false
    }

    /// The branches that decide whether `at`, a call that panics, runs: back from it over instructions that always go
    /// on, and over jumps, to each conditional branch. One that branches to another panic is a check that passed, so the
    /// walk goes on before it. `known` ends the walk at a jump too, one whose place in the source is known. Empty when the walk finds none: `at` runs whenever its function does, or a jump table leads to it.
    pub fn deciders(
        &self,
        at: u32,
        known: impl Fn(u32) -> bool,
        panics: impl Fn(u32) -> bool,
    ) -> Vec<u32> {
        let mut found = Vec::new();
        let mut seen = vec![at];
        let mut next = 0;
        while let Some(&to) = seen.get(next) {
            next += 1;
            for &from in self.before.get(&to).into_iter().flatten() {
                let ends = match self.flow.get(&from) {
                    // where both sides panic, the one it branches to is its own
                    Some(&Flow::Branch(taken)) => to == taken || !self.fails(taken, &panics),
                    Some(Flow::Jump(_)) => known(from),
                    // it does not come back
                    Some(&Flow::Call(callee)) if panics(callee) => continue,
                    _ => false,
                };
                if ends {
                    found.push(from);
                } else if !seen.contains(&from) {
                    seen.push(from);
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An address that no function starts at.
    const FAR: u32 = 0x10a;

    fn code(at: u32, halves: &[u16]) -> Code {
        let bytes: Vec<u8> = halves.iter().flat_map(|h| h.to_le_bytes()).collect();
        let mut code = Code::default();
        code.add(&bytes, at, |to| to != FAR);
        code
    }

    #[test]
    fn decodes_what_leads_elsewhere() {
        let flow = |halves: &[u16]| code(0x100, halves).flow[&0x100];
        assert_eq!(flow(&[0x2001]), Flow::Next, "movs r0, #1");
        assert_eq!(flow(&[0xd2fe]), Flow::Branch(0x100), "bhs to itself");
        assert_eq!(flow(&[0xd201]), Flow::Branch(0x106), "bhs onwards");
        assert_eq!(flow(&[0xe7fd]), Flow::Jump(0xfe), "b backwards");
        assert_eq!(flow(&[0xde00]), Flow::End, "udf");
        assert_eq!(flow(&[0xdf00]), Flow::Next, "svc");
        assert_eq!(flow(&[0x4770]), Flow::End, "bx lr");
        assert_eq!(flow(&[0x4798]), Flow::Next, "blx r3");
        assert_eq!(flow(&[0xbd10]), Flow::End, "pop {{r4, pc}}");
        assert_eq!(flow(&[0xf000, 0xf802]), Flow::Call(0x108), "bl onwards");
        assert_eq!(flow(&[0xf7ff, 0xfffe]), Flow::Call(0x100), "bl to itself");
        assert_eq!(flow(&[0xf3bf, 0x8f5f]), Flow::Next, "dmb");
    }

    #[test]
    fn a_call_that_two_checks_share_leads_back_to_both() {
        let c = code(
            0x100,
            &[
                0x4288, // 100 cmp r0, r1
                0xd204, // 102 bhs 10e
                0x4291, // 104 cmp r1, r2
                0xd200, // 106 bhs 10a
                0x4770, // 108 bx lr
                0x2000, // 10a movs r0, #0
                0xe7ff, // 10c b 10e
                0x2101, // 10e movs r1, #1
                0xf000, 0xf800, // 110 bl 114
            ],
        );
        let panics = |to| to == 0x114;
        assert_eq!(c.deciders(0x110, |_| false, panics), [0x102, 0x106]);
        assert_eq!(
            c.deciders(0x110, |at| at == 0x10c, panics),
            [0x102, 0x10c],
            "a jump whose place is known stands for what is before it"
        );
        assert!(c.deciders(0x100, |_| false, panics).is_empty(), "the start");
    }

    #[test]
    fn a_far_jump_inside_a_function_leads_back_to_its_check() {
        let c = code(
            0x100,
            &[
                0x4288, // 100 cmp r0, r1
                0xd301, // 102 blo 108
                0xf000, 0xf801, // 104 bl 10a
                0x4770, // 108 bx lr
                0xf000, 0xf811, // 10a bl 130
            ],
        );
        assert_eq!(c.deciders(FAR, |_| false, |to| to == 0x130), [0x102]);
    }

    #[test]
    fn a_check_that_passed_does_not_lead_to_the_next_panic() {
        let c = code(
            0x100,
            &[
                0x2800, // 100 cmp r0, #0
                0xd103, // 102 bne 10c
                0x4291, // 104 cmp r1, r2
                0xd202, // 106 bhs 10e
                0xf000, 0xf80a, // 108 bl 120
                0x4770, // 10c bx lr
                0xf000, 0xf80f, // 10e bl 130
            ],
        );
        let panics = |to| to == 0x120 || to == 0x130;
        assert_eq!(c.deciders(0x10e, |_| false, panics), [0x106]);
        assert_eq!(c.deciders(0x108, |_| false, panics), [0x102]);
    }
}
