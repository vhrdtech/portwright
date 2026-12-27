//! Crashes on demand, for a bench: `debug.hub_write` of a register the hub does not have (CORE-41). Only with the feature
//! `crash-test`, never for a release. The numbers go on from those of the rev A bench image, which has this module too.
//!
//! | Call | Does |
//! |---|---|
//! | `debug.hub_read(0xE0, 4)` | [`MARK`]: this image crashes on demand |
//! | `debug.hub_write(0xE0, [4])` | fills the stack until it overflows |
//! | `debug.hub_write(0xE0, [5])` | panics inside a log line |
//! | `debug.hub_write(0xE0, [6])` | a HardFault inside a log line |

use core::hint::black_box;
use defmt::{Format, Formatter, info};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Timer};
use portwright_board::crash::test_image::{Crash, DELAY_MS};

static CRASH: Signal<CriticalSectionRawMutex, Crash> = Signal::new();

/// Crashes in [`DELAY_MS`], once the answer has left.
pub fn ask(crash: Crash) {
    CRASH.signal(crash);
}

#[embassy_executor::task]
pub async fn crash_task() {
    let crash = CRASH.wait().await;
    Timer::after(Duration::from_millis(DELAY_MS)).await;
    match crash {
        Crash::StackOverflow => {
            info!("crash test: {=u32}", fill_the_stack(0));
        }
        Crash::PanicInLogLine => info!("crash test: {}", Broken { fault: false }),
        Crash::FaultInLogLine => info!("crash test: {}", Broken { fault: true }),
    }
}

/// Calls itself until the stack is full.
#[inline(never)]
fn fill_the_stack(depth: u32) -> u32 {
    let room = black_box([depth; 16]);
    if black_box(false) {
        return depth;
    }
    fill_the_stack(depth.wrapping_add(1)).wrapping_add(black_box(room)[0])
}

/// A value whose formatting crashes, while the logger is taken.
struct Broken {
    fault: bool,
}

impl Format for Broken {
    fn format(&self, _: Formatter<'_>) {
        if self.fault {
            cortex_m::asm::udf();
        }
        panic!("crash test: inside a log line");
    }
}
