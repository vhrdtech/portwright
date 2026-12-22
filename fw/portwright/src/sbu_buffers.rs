//! The memory of the function on the SBU lines: one function has them at a time (`src/pins.rs`), so the plug UART's
//! receive rings and the packets of an SWD session are the same bytes.
//!
//! A function locks it after its claim and lets go when it stops. What it finds there is the other one's.

use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;

/// One buffer: a USART's receive ring, 7 ms at 1 Mbaud; a read ends at every half of it.
pub const LEN: usize = 768;

pub struct Buffers {
    /// USART3's ring, or the CMSIS-DAP request.
    pub first: [u8; LEN],
    /// USART6's ring, or the CMSIS-DAP answer.
    pub second: [u8; LEN],
}

pub static BUFFERS: Mutex<CriticalSectionRawMutex, Buffers> = Mutex::new(Buffers {
    first: [0; LEN],
    second: [0; LEN],
});
