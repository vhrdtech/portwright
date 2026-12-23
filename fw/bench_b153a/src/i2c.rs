//! `i2c[]`: both buses refuse.

use portwright_api::{Cause, Orientation};
pub use portwright_board::i2c::Bus;
use portwright_board::i2c::{self as rules, Failure, Lines, OpShape};
use portwright_board::pins::Denied;
use wire_weaver::prelude::CommonError;

pub const WRITE_BUF: usize = rules::WRITE_LEN_MAX;
pub const READ_BUF: usize = rules::READ_LEN_MAX;

pub type Op = OpShape;

#[expect(dead_code, reason = "the release's src/ww/i2c.rs fills it in")]
#[expect(clippy::large_enum_variant, reason = "never stored")]
pub enum Req {
    On {
        freq_hz: u32,
        stretch_ms: u32,
        o: Orientation,
    },
    Off,
    Transfer(Xfer),
    Scan,
    Lines,
    Wiggle(u8),
}

#[expect(dead_code, reason = "the release's src/ww/i2c.rs fills it in")]
pub struct Xfer {
    pub addr: u8,
    pub ops: [Op; rules::OPS_MAX],
    pub n_ops: u8,
    pub data: [u8; WRITE_BUF],
    pub delay_after_ms: u32,
}

#[expect(dead_code, reason = "the release's src/ww/i2c.rs matches on it")]
#[expect(clippy::large_enum_variant, reason = "never stored")]
pub enum Reply {
    Done,
    Read {
        start_us: u32,
        end_us: u32,
        len: u16,
        data: [u8; READ_BUF],
    },
    Time {
        start_us: u32,
        end_us: u32,
    },
    Scan {
        found: [u8; 16],
    },
    Lines(Lines),
    Failed(Failure),
    NoPath(CommonError<'static, Cause>),
}

pub async fn call(_bus: Bus, _req: Req) -> Reply {
    Reply::NoPath(crate::vio::refused())
}

pub fn running(_bus: Bus) -> Option<(u32, u32, Orientation)> {
    None
}

pub async fn take(_bus: Bus) -> Result<(), Denied> {
    Err(Denied::Refused(Cause::ExpanderBus))
}

pub async fn release(_bus: Bus) {}
