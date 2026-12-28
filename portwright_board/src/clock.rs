//! What `clock.info` answers: the local clock, TIM4 at 1 MHz.

use shrink_wrap::{MaxLen, RefVec};
use ww_si::ww_numeric::NumericValue;
use ww_si::{Prefix, Second};
use ww_timebase::ClockInfo;

/// Local or shared time as the API's `Clock` writes it: `U32` microseconds, which start over every 71.6 minutes, and
/// the host counts the turns during a connection (FW-124).
/// `now()`, `info()`, `time_map` and `sync_status` share this function on purpose: a host writes its `steer` points in
/// the prefix and storage that `now()` answered with, and refuses a clock that changes them.
pub fn to_second(us: u64) -> Second {
    Second::from_parts(Prefix::Micro, NumericValue::U32(us as u32))
}

/// What `clock.info` answers. The board has no sync line.
pub fn info() -> ClockInfo<'static> {
    ClockInfo {
        resolution: to_second(1),
        source: MaxLen::new_unchecked("TIM4"),
        sync_formats: MaxLen::new_unchecked(RefVec::Slice { slice: &[] }),
    }
}
