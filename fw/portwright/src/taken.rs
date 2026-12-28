//! The bytes behind the number that a read or a write of a driver or a pipe answers with.
//!
//! No driver answers more than the length it was given, and no type says so. Such a number is counted, `io_len_bad`, and
//! stands for no bytes.

use cnt::cnt;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;

/// The bytes of `buf` that a read of `n` filled.
pub fn taken(buf: &[u8], n: usize) -> &[u8] {
    match buf.get(..n) {
        Some(bytes) => bytes,
        None => {
            cnt!(io_len_bad: u32, warn);
            &[]
        }
    }
}

/// What is left of `data` after a write took `n` bytes.
pub fn left(data: &[u8], n: usize) -> &[u8] {
    match data.get(n..) {
        Some(rest) => rest,
        None => {
            cnt!(io_len_bad: u32, warn);
            &[]
        }
    }
}

/// The first `most` bytes of `buf`, or all of it when it is shorter: the room for a read of at most so many.
pub fn at_most(buf: &mut [u8], most: usize) -> &mut [u8] {
    if most < buf.len() {
        &mut buf[..most]
    } else {
        buf
    }
}

/// Writes all of `data` into `pipe` that has room, returns how many bytes fit. A pipe takes only the contiguous
/// space at the end of its ring per call, so a write that wraps needs two.
pub fn write_all<const N: usize>(pipe: &Pipe<CriticalSectionRawMutex, N>, data: &[u8]) -> usize {
    let mut rest = data;
    while !rest.is_empty() {
        let Ok(n) = pipe.try_write(rest) else { break };
        rest = left(rest, n);
    }
    data.len() - rest.len()
}
