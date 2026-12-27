//! The defmt log (API-10): `ww_defmt_logger` is the global logger. Every frame goes to the RTT channel `defmt`, so
//! `probe-rs` / `cnt run` show the log as before, and into a ring in RAM that the WireWeaver server task empties
//! ([pump]) into `device.log.frames` (`ww_log::LogDefmt`), a reliable stream whose store sits in `.uninit` RAM.
//!
//! The store keeps the log while no host is connected (the stream's session starts at boot, a host resumes it) and
//! across a soft reset: a crash (`HardFault`, panic, both reset, FW-13) leaves it as it was, and the next boot takes
//! it up again, so the lines before the crash reach the host after it. A power cut loses it. What is still in the
//! logger's ring when the MCU resets (logged since the last [pump], e.g. by the panic handler itself) is lost; the
//! crash record (`device.last_reset`) has the crash, and the next boot logs it.

use core::mem::MaybeUninit;
use defmt::{info, warn};
use portwright_board::crash::OpenLines;
use rtt_target::{ChannelMode, rtt_init};
use ww_defmt_logger::DefmtLogger;
use ww_stream::store::{FullPolicy, PersistentRamRing, RamArea};
use ww_stream::tx::Reliable;

/// The ring between the logging code and [pump]: holds what is logged between two pumps (the boot log until the
/// server task runs, at most [PUMP_PERIOD] after that). A frame that doesn't fit is dropped and counted. A boot logs
/// about 1 KiB, 1.2 KiB after a crash, estimated from the source (API-10).
const RING_LEN: usize = 2048;
static LOG: DefmtLogger<RING_LEN> = DefmtLogger::new();
/// Lines being written, for the panic handler ([is_free]).
static OPEN: OpenLines = OpenLines::new();

/// `ww_defmt_logger::global_logger!` with [OPEN] around it.
#[defmt::global_logger]
struct GlobalLogger;

// SAFETY: `LOG` is the implementation, called as defmt calls this one: acquire, write, release
unsafe impl defmt::Logger for GlobalLogger {
    fn acquire() {
        OPEN.begin();
        LOG.acquire();
    }
    unsafe fn flush() {}
    unsafe fn release() {
        // SAFETY: once after each acquire
        unsafe { LOG.release() };
        OPEN.end();
    }
    unsafe fn write(bytes: &[u8]) {
        // SAFETY: between acquire and release
        unsafe { LOG.write(bytes) }
    }
}

/// Whether a crash handler may log. Not after a crash inside a log line: the logger would panic, and so on until the
/// stack is full (FW-130).
pub fn is_free() -> bool {
    OPEN.is_none()
}

/// Bytes of log the store keeps until a host acknowledges them; the oldest go first when full.
/// The stack has the rest (FW-105).
pub const STORE_LEN: usize = 4096;
pub type Store = PersistentRamRing<'static, STORE_LEN>;
pub type Stream = Reliable<Store>;

/// How often the server task moves the ring into the store.
pub const PUMP_PERIOD: embassy_time::Duration = embassy_time::Duration::from_millis(10);

/// Left alone by the startup code (cortex-m-rt's `.uninit`), so it survives a reset; the store checks it at boot.
#[unsafe(link_section = ".uninit.portwright_log")]
static mut AREA: MaybeUninit<RamArea<STORE_LEN>> = MaybeUninit::uninit();

/// The RTT channel `defmt`, the logger's tee. First thing in main: nothing logged before it reaches RTT (it still
/// goes into the ring).
pub fn init_rtt() {
    // Never blocks (FW-27): the logger writes each frame whole or skips it, in NoBlockSkip even when probe-rs
    // switches the channel to blocking on attach, so the firmware runs the same with or without a probe. A burst
    // faster than the probe reads loses lines on RTT only; the USB log has them.
    let channels = rtt_init! {
        up: {
            0: {
                size: 1024,
                mode: ChannelMode::NoBlockSkip,
                name: "defmt"
            }
        }
    };
    LOG.set_rtt_channel(channels.up.0);
}

/// The stream of `device.log.frames` on the store kept in `.uninit`: the session of the boot before goes on (its
/// log from before a reset is still there), or a new one starts as `session` when there is none (a power-on).
/// Call once.
pub async fn stream(session: u32) -> Stream {
    // safety: called once (the StaticCell of the server state), nothing else uses AREA
    let area = unsafe { RamArea::from_uninit(&mut *core::ptr::addr_of_mut!(AREA)) };
    let store = PersistentRamRing::attach(area).with_policy(FullPolicy::DropOldest);
    let recovery = store.recovery();
    let mut stream = Reliable::new(store);
    stream.continue_stored_session();
    match stream.session() {
        Some(kept) => info!(
            "log store: session {=u32:x} continued, {=u64} log frames from before, clock epoch {=u32}, {=u32} B cut off",
            kept,
            stream.next_pos(),
            recovery.clock_epoch,
            recovery.truncated_bytes
        ),
        None => {
            if stream.start_session(session).await.is_err() {
                // a RAM store never fails
                warn!("log store: no session");
            }
            info!("log store: new session {=u32:x}", session);
        }
    }
    stream
}

/// Moves what was logged since the last call into the store. Called by the server task every [PUMP_PERIOD] and
/// before it sends the stream.
pub async fn pump(stream: &mut Stream) {
    if LOG.pump(stream).await.is_err() {
        cnt::cnt!(log_store_errors: u32);
    }
}

/// Encoding of the frames, for `device.log.DEFMT`.
pub fn encoding() -> ww_log::DefmtEncoding {
    ww_defmt_logger::encoding()
}
