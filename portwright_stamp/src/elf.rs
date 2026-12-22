//! What is loaded into the flash, from the program headers of a 32-bit little-endian ELF.

use crate::Error;

const PT_LOAD: u32 = 1;

/// Bytes of the ELF that go into the flash.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Segment {
    /// Where in the flash (the load address: `.data` runs in RAM and is loaded from the flash).
    pub address: u32,
    /// Where in the ELF.
    pub offset: usize,
    pub bytes: usize,
}

/// The loaded segments, by address. An overlap is refused.
pub fn segments(elf: &[u8]) -> Result<Vec<Segment>, Error> {
    if elf.get(..6) != Some(b"\x7fELF\x01\x01") {
        return Err(Error::Elf("no 32-bit little-endian ELF"));
    }
    let table = word(elf, 28)? as usize;
    let entry_bytes = usize::from(half(elf, 42)?);
    let entries = usize::from(half(elf, 44)?);
    let mut segments = Vec::new();
    for i in 0..entries {
        let at = table + i * entry_bytes;
        let bytes = word(elf, at + 16)? as usize;
        if word(elf, at)? != PT_LOAD || bytes == 0 {
            continue;
        }
        let segment = Segment {
            address: word(elf, at + 12)?,
            offset: word(elf, at + 4)? as usize,
            bytes,
        };
        if elf.len() < segment.offset.saturating_add(bytes) {
            return Err(Error::Elf("a segment ends behind the file"));
        }
        segments.push(segment);
    }
    segments.sort_by_key(|s| s.address);
    let is_overlapping = |pair: &[Segment]| {
        u64::from(pair[0].address) + pair[0].bytes as u64 > u64::from(pair[1].address)
    };
    if segments.windows(2).any(is_overlapping) {
        return Err(Error::Elf("its segments overlap"));
    }
    Ok(segments)
}

fn half(elf: &[u8], at: usize) -> Result<u16, Error> {
    let bytes = elf.get(at..at + 2).and_then(|b| b.try_into().ok());
    bytes
        .map(u16::from_le_bytes)
        .ok_or(Error::Elf("the file is cut"))
}

fn word(elf: &[u8], at: usize) -> Result<u32, Error> {
    let bytes = elf.get(at..at + 4).and_then(|b| b.try_into().ok());
    bytes
        .map(u32::from_le_bytes)
        .ok_or(Error::Elf("the file is cut"))
}
