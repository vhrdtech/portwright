//! `i2c[]`: both buses refuse.

use portwright_api::{Cause, Orientation};
pub use portwright_board::i2c::Bus;
use portwright_board::i2c::{Data, Failure, Found, Lines, Xfer};
use portwright_board::pins::Denied;
use wire_weaver::prelude::CommonError;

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

#[expect(dead_code, reason = "the release's src/ww/i2c.rs matches on it")]
#[expect(clippy::large_enum_variant, reason = "never stored")]
pub enum Reply {
    Done,
    Read {
        start_us: u32,
        end_us: u32,
        data: Data,
    },
    Time {
        start_us: u32,
        end_us: u32,
    },
    Scan {
        found: Found,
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
