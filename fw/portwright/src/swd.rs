//! SWD host for probe-rs over CMSIS-DAP v2, on the plug's SBU lines (FW-15, FW-89) or the header J701 (FW-116).
//! `src/cmsis_dap.rs` carries the USB side, `portwright_dap::dap` runs the commands against [`SwdHost`].
//!
//! **A session** starts with `DAP_Connect` ([`SwdHost::connect`]) and ends with `DAP_Disconnect`, a USB reset or
//! suspend, a debugger that is silent for too long (`portwright_dap::silence`), or [`release`]. `swd.port` says where
//! the next one starts ([`set_port`]); there is one at a time. Without VIO or while another function has the lines
//! the connect fails.
//!
//! **On the plug** it claims the SBU pins, makes the plug the source of a debug accessory ([`ucpd::debug_accessory`])
//! and takes the push-pull way of the SBU path (`src/sbu_path.rs`) for [`Holder::Swd`]: both lines receive first, then
//! both transmit. When VIO or the I/O expander goes, the path lets go of the lines and every access is a protocol error
//! until it is back. `sbu.release` and a power cycle that lets go of SBU end it.
//!
//! **On the header** (`src/swd_header.rs`) it has H1 / H2, and H3 once the debugger uses the reset. It has nothing on
//! the plug, whose SBU lines and CC are free for other functions. `header.release_io` ends it.
//!
//! **SWDIO turns round** inside every access ([`sbu_path::Swdio`]). On the plug the MCU lets go before the translator
//! drives, and drives only once the translator is off; the header has no translator. Between two accesses the host
//! drives both lines low.
//!
//! **Plug CC (FW-17)**: a target such as B129A switches its SBU lines to its SWD only while both CC lines are high. When
//! a UCPD2 role or the PD source has the CC lines, the session goes on without that, which a target without such a
//! switch does not need. CC is driven only in a session: it feeds an unpowered target through its CC pins.
//!
//! **Orientation** is a setting of the plug (`plug.orientation`). `Auto` is resolved at each connect (FW-70) while both
//! lines receive: the target pulls its SWCLK low and its SWDIO high (`portwright_board::sbu`). Levels that tell nothing
//! (no target, an unpowered one) count `swd_orientation_unknown` and leave `Normal`.

use core::arch::asm;
use core::ptr::write_volatile;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use cnt::cnt;
use embassy_futures::yield_now;
use embassy_stm32::pac::GPIOB;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use portwright_api::{Cause, McuPin, Orientation, SwdPort};
use portwright_board::pins::{Denied, Holder, MODE_INPUT, PinWrite};
use portwright_board::sbu;
use portwright_board::sbu::path::Lines;
use portwright_board::sbu::turn;
use portwright_dap::dap::{Access, Fault, Gone, Host, Levels, Pace, Swdio};
use portwright_dap::silence;
use portwright_dap::swclk::{Halves, KernelCost};

use crate::sbu_path::{self, Route, Source};
use crate::{pins, swd_header, ucpd, vio};

/// Default SWCLK before the host sends `DAP_SWJ_Clock`.
const DEFAULT_FREQUENCY_HZ: u32 = 400_000;
/// Idle cycles driven after each access at least, SWDIO low: more than the one bit the spec requires, to give the DUT
/// margin without a measured minimum.
const IDLE_CYCLES: u32 = 8;
/// How long accesses run before the other tasks get a turn.
const RUN_TIME: Duration = Duration::from_millis(1);
/// How long a command retries: probe-rs gives up on its answer after 1 s.
const COMMAND_TIME: Duration = Duration::from_millis(900);
/// How long the target's CC comparators, its switch and the pull-ups on its lines get before the levels are read. They
/// take microseconds.
const SBU_SETTLE: Duration = Duration::from_millis(1);

/// The orientation set through `plug.orientation` (API-8): 0 = [`Orientation::Auto`], 1 = [`Orientation::Normal`],
/// 2 = [`Orientation::Swapped`]. A global rather than part of the host's state: the USB task owns that.
static ORIENTATION: AtomicU8 = AtomicU8::new(0);

pub fn set_orientation(orientation: Orientation) {
    let v = match orientation {
        Orientation::Auto => 0,
        Orientation::Normal => 1,
        Orientation::Swapped => 2,
    };
    ORIENTATION.store(v, Ordering::Relaxed);
}

/// The orientation as set, `Auto` included.
pub fn orientation() -> Orientation {
    match ORIENTATION.load(Ordering::Relaxed) {
        1 => Orientation::Normal,
        2 => Orientation::Swapped,
        _ => Orientation::Auto,
    }
}

/// What `Auto` resolved to at the last connect, coded as [ORIENTATION]: 1 = `Normal`, 2 = `Swapped`; 0 = not
/// resolved (no session, or levels that told nothing), which acts as `Normal`.
static RESOLVED: AtomicU8 = AtomicU8::new(0);

/// A session runs (`swd.session`).
static SESSION: AtomicBool = AtomicBool::new(false);
/// One is starting: its lines are not all taken yet.
static CONNECTING: AtomicBool = AtomicBool::new(false);

/// `swd.port` is the header.
static HEADER_NEXT: AtomicBool = AtomicBool::new(false);
/// The session, or the last one, is on the header. Taken from [HEADER_NEXT] when a session starts.
static ON_HEADER: AtomicBool = AtomicBool::new(false);

fn port_of(header: bool) -> SwdPort {
    if header {
        SwdPort::Header
    } else {
        SwdPort::Plug
    }
}

/// Where the next session starts (`swd.port`).
pub fn port() -> SwdPort {
    port_of(HEADER_NEXT.load(Ordering::Relaxed))
}

/// Where the session is, or the last one was.
pub fn session_port() -> SwdPort {
    port_of(ON_HEADER.load(Ordering::Relaxed))
}

/// The session's lines in the claim table.
fn session_holder() -> Holder {
    if ON_HEADER.load(Ordering::Relaxed) {
        Holder::HeaderSwd
    } else {
        Holder::Swd
    }
}

/// A session runs or starts.
fn busy() -> bool {
    SESSION.load(Ordering::Relaxed) || CONNECTING.load(Ordering::Relaxed)
}

/// Sets where the next session starts. Refused while one runs or starts, unless it is there already.
pub fn set_port(to: SwdPort) -> Result<(), Denied> {
    let header = match to {
        SwdPort::Plug => false,
        SwdPort::Header => true,
        SwdPort::Unknown(_) => {
            return Err(Denied::Invalid {
                arg: 0,
                reason: Cause::UnknownMode,
            });
        }
    };
    if header != HEADER_NEXT.load(Ordering::Relaxed) && busy() {
        return Err(Denied::InUse(session_holder()));
    }
    HEADER_NEXT.store(header, Ordering::Relaxed);
    Ok(())
}

/// `swd.port` back to the plug. A session that runs stays where it is.
pub fn reset_port() {
    HEADER_NEXT.store(false, Ordering::Relaxed);
}

/// What the lines of the session feed, for the limit on a silent debugger.
pub fn silence_target() -> silence::Target {
    if ON_HEADER.load(Ordering::Relaxed) {
        silence::Target::Header
    } else {
        silence::Target::Plug
    }
}

/// SWCLK the write kernel runs at, in Hz (`swd.session`).
static CLOCK_HZ: AtomicU32 = AtomicU32::new(0);

/// The SBU lines are swapped: set so, or `Auto` resolved so.
fn swapped() -> bool {
    match ORIENTATION.load(Ordering::Relaxed) {
        2 => true,
        0 => RESOLVED.load(Ordering::Relaxed) == 2,
        _ => false,
    }
}

/// The CMSIS-DAP session, for `swd.session`: the orientation in use is never `Auto`.
pub fn session() -> Option<(Orientation, u32)> {
    if !SESSION.load(Ordering::Relaxed) {
        return None;
    }
    let orientation = if !ON_HEADER.load(Ordering::Relaxed) && swapped() {
        Orientation::Swapped
    } else {
        Orientation::Normal
    };
    Some((orientation, CLOCK_HZ.load(Ordering::Relaxed)))
}

static RELEASE_REQUEST: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static RELEASE_DONE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Ends a session on `port`, whatever the debugger does (`sbu.release`, `header.release_io`, FW-15). It is over on
/// return, so a caller may cut the DUT's power. The debugger gets errors until it connects again.
pub async fn release(port: SwdPort) {
    let header = matches!(port, SwdPort::Header);
    if header != ON_HEADER.load(Ordering::Relaxed) || !busy() {
        return;
    }
    RELEASE_DONE.reset();
    RELEASE_REQUEST.signal(());
    RELEASE_DONE.wait().await;
}

/// Waits for a [`release`] call. For the task of `src/cmsis_dap.rs`, which owns the [`SwdHost`].
pub async fn wait_release_request() {
    RELEASE_REQUEST.wait().await;
}

/// Answers a [`release`] call once the session is over.
pub fn signal_release_done() {
    RELEASE_DONE.signal(());
}

// ---- Bit-bang kernels (FW-20) ----
//
// Two small loops do all the clocking, in inline assembly on a port's BSRR / BRR / IDR: one store per edge, SWCLK
// falling and the next SWDIO bit in the same BSRR write. Assembly rather than Rust because the compiler spilled the
// loop's values to the stack (about 24 cycles per bit at the least, 2.7 MHz) and its cycle count changes with the
// build profile; the assembly loops are 11-12 cycles plus 3 per spin iteration by the instruction count (about 21
// at the fastest on the scope, so about 3 MHz), the same in every build, with both clock halves the same length. They take the pin masks as arguments, so the orientation is resolved once per transfer
// ([`Bus::now`]), not per edge. Each clock half is padded with a countdown loop (`subs` + `bne`, a fixed
// cost per iteration, at least 1 iteration: 0 would spin 2^32 times); how many iterations give the requested
// frequency comes from [`Calibration`], which times the very same kernels with SysTick at boot, so the numbers
// hold even where a GPIO store or a flash fetch takes a cycle more than counted. The kernels are
// `#[inline(never)]`: one copy of the code, so what the calibration measured is what runs.

/// Clocks out `nbits` (0..=32) bits of `word`, LSB first: per bit SWCLK falls and SWDIO takes the bit (one BSRR
/// write), `lo` spins, SWCLK rises (the target samples), `hi` spins; SWCLK low at the end. With `dio == 0` it only
/// clocks (turnaround, idle cycles), SWDIO untouched. Branch-free per bit, so every bit costs the same. The next
/// bit's BSRR word is worked out in the low half and the loop counter runs in the high one, so with `lo == hi`
/// the two halves take the same time give or take a cycle or two (by the instruction count: 3 lo + 5 low,
/// 3 hi + 5 high, 12 + 3 * (lo + hi) per bit with single-cycle GPIO stores).
#[inline(never)]
fn out_bits(bus: Bus, dio: u32, h: Halves, word: u32, nbits: u32) {
    let (bsrr, clk) = (bus.bsrr(), bus.clk);
    let clk_low = clk << 16;
    if nbits > 0 {
        // BSRR word for a 1 bit (SWDIO set), and what turns it into the one for a 0 bit (SWDIO reset)
        let one = clk_low | dio;
        let flip = one ^ (clk_low | (dio << 16));
        let high = [h.lo, h.hi, clk];
        // SAFETY: only writes the port's BSRR, a set/reset register: just the SWCLK/SWDIO bits in the masks change.
        // `h.lo`, `h.hi` >= 1 (`Halves`), `nbits` >= 1.
        unsafe {
            asm!(
                // Only r0-r7 can be operands in Thumb-1: the spin counts, SWCLK's mask and the bit counter go to
                // r8, r10, r11, r12; `t` starts as the pointer to the first three, `v` as the bit count.
                "mov r12, {v}",
                "ldr {v}, [{t}]",
                "mov r8, {v}",
                "ldr {v}, [{t}, #4]",
                "mov r10, {v}",
                "ldr {v}, [{t}, #8]",
                "mov r11, {v}",
                // v = BSRR word of the first bit
                "lsrs {word}, {word}, #1", // C = bit
                "sbcs {v}, {v}",           // 0 for a 1 bit, all ones for a 0 bit
                "ands {v}, {flip}",
                "eors {v}, {one}",
                "2:",
                "str {v}, [{bsrr}]",       // SWCLK falls, SWDIO takes the bit
                "lsrs {word}, {word}, #1", // the next bit's word (unused after the last)
                "sbcs {v}, {v}",
                "ands {v}, {flip}",
                "eors {v}, {one}",
                "mov {t}, r8",
                "3:",
                "subs {t}, #1",
                "bne 3b",
                "mov {t}, r11",
                "str {t}, [{bsrr}]",       // SWCLK rises
                "mov {t}, r10",
                "4:",
                "subs {t}, #1",
                "bne 4b",
                "mov {t}, r12",
                "subs {t}, #1",
                "mov r12, {t}",
                "bne 2b",
                word = inout(reg) word => _,
                v = inout(reg) nbits => _,
                t = inout(reg) high.as_ptr() => _,
                flip = in(reg) flip,
                one = in(reg) one,
                bsrr = in(reg) bsrr,
                out("r8") _,
                out("r10") _,
                out("r11") _,
                out("r12") _,
                options(nostack),
            );
        }
    }
    // SAFETY: the port's BSRR, as above.
    unsafe { write_volatile(bsrr, clk_low) };
}

/// Clocks in `nbits` (0..=32) bits, LSB first: per bit SWCLK falls, `lo` spins, SWDIO (pin `dio_pin`) is sampled
/// just before SWCLK rises, as the CMSIS-DAP reference does (`SW_READ_BIT`: the target changes SWDIO on the rising
/// edge, so a sample just after it is a race), `hi` spins; SWCLK low at the end. Each sample is shifted in during
/// the next low half and the loop counter runs in the high one, so with `lo == hi` the halves take the same time
/// give or take a cycle or two (by the instruction count: 3 lo + 4 low, 3 hi + 5 high, 11 + 3 * (lo + hi) per bit
/// with single-cycle GPIO access).
#[inline(never)]
fn in_bits(bus: Bus, h: Halves, nbits: u32) -> u32 {
    let (idr, clk, dio_pin) = (bus.idr(), bus.clk, bus.dio_pin);
    let mut v = 0u32;
    if nbits > 0 {
        let high = [h.lo, h.hi, nbits];
        // shifting the IDR value right by this leaves SWDIO in the carry
        let shift = dio_pin + 1;
        // SAFETY: reads the port's IDR and writes BSRR (IDR + 8) / BRR (IDR + 0x18), set/reset registers: only SWCLK
        // changes. `h.lo`, `h.hi` >= 1 (`Halves`), `nbits` >= 1.
        unsafe {
            asm!(
                // The spin counts and the bit counter go to r8, r10, r11 (see `out_bits`).
                "ldr {b}, [{t}]",
                "mov r8, {b}",
                "ldr {b}, [{t}, #4]",
                "mov r10, {b}",
                "ldr {b}, [{t}, #8]",
                "mov r11, {b}",
                "movs {b}, #0",              // the first round shifts in a 0 before any sample
                "2:",
                "str {clk}, [{idr}, #0x18]", // BRR: SWCLK falls
                "lsrs {b}, {shift}",         // C = previous sample's SWDIO
                "adcs {v}, {v}",             // first bit ends up highest
                "mov {t}, r8",
                "3:",
                "subs {t}, #1",
                "bne 3b",
                "ldr {b}, [{idr}]",          // sample SWDIO
                "str {clk}, [{idr}, #8]",    // BSRR: SWCLK rises
                "mov {t}, r10",
                "4:",
                "subs {t}, #1",
                "bne 4b",
                "mov {t}, r11",
                "subs {t}, #1",
                "mov r11, {t}",
                "bne 2b",
                "lsrs {b}, {shift}",         // the last sample
                "adcs {v}, {v}",
                v = inout(reg) v,
                t = inout(reg) high.as_ptr() => _,
                b = out(reg) _,
                shift = in(reg) shift,
                clk = in(reg) clk,
                idr = in(reg) idr,
                out("r8") _,
                out("r10") _,
                out("r11") _,
                options(nostack),
            );
        }
    }
    // SAFETY: the port's BSRR.
    unsafe { write_volatile(bus.bsrr(), clk << 16) };
    // nbits + 1 bits shifted in, the leading 0 first: it falls off the top (nbits = 32) or above the result. A
    // shift by 32 (nbits = 0) wraps to 0, v is 0 anyway.
    v.reverse_bits().wrapping_shr(32u32.wrapping_sub(nbits))
}

/// What the two kernels cost on this chip and build, measured once at boot with SysTick (free: embassy's time
/// driver runs on TIM4). Done before any function has the SBU pins: they are no outputs then, so the kernels only
/// change output data bits and the plug sees nothing. Interrupts are off for the
/// few microseconds it takes. Per kernel, bits are timed in two batch sizes (the difference drops the call and
/// SysTick read overhead) with two spin counts per half (the difference is the spin cost); the arithmetic is
/// `portwright_dap::swclk`, unit-tested on the host.
#[derive(Clone, Copy)]
struct Calibration {
    out: KernelCost,
    inp: KernelCost,
}

impl Calibration {
    /// `bus` is a pair of pins that are no outputs; their output data bits end low.
    fn measure(bus: Bus) -> Self {
        cortex_m::interrupt::free(|_| {
            let syst = unsafe { &*cortex_m::peripheral::SYST::PTR };
            // SAFETY: SysTick is unused in this firmware; started here from the core clock and stopped again.
            unsafe {
                syst.rvr.write(0x00FF_FFFF);
                syst.cvr.write(0);
                syst.csr.write(0b101); // ENABLE, CLKSOURCE = processor clock, no interrupt
            }
            let time = |f: &dyn Fn()| {
                let t0 = syst.cvr.read();
                f();
                let t1 = syst.cvr.read();
                t0.wrapping_sub(t1) & 0x00FF_FFFF
            };
            let cost = |kernel: &dyn Fn(Halves, u32)| {
                let (fast, slow) = (1, 1 + KernelCost::EXTRA);
                let sample = |spins: u32, bits: u32| {
                    time(&|| {
                        kernel(
                            Halves {
                                lo: spins,
                                hi: spins,
                            },
                            bits,
                        )
                    })
                };
                let n = KernelCost::BATCH;
                KernelCost::from_samples(
                    sample(fast, n),
                    sample(fast, 2 * n),
                    sample(slow, n),
                    sample(slow, 2 * n),
                )
            };
            let out = cost(&|h, n| out_bits(bus, bus.dio, h, 0x5555_5555, n));
            let inp = cost(&|h, n| {
                core::hint::black_box(in_bits(bus, h, n));
            });
            // SAFETY: back to SysTick's reset state.
            unsafe { syst.csr.write(0) };
            Calibration { out, inp }
        })
    }

    /// For `asked_hz` at most, within what the kernels and the lines of the session's port can do at VIO as it is.
    fn timing(&self, asked_hz: u32) -> Timing {
        let hz = turn::swclk_hz(session_port(), asked_hz, vio::line_mv());
        let period = crate::HCLK_HZ.div_ceil(hz.get());
        let (out, out_period) = self.out.halves(period);
        let (inp, _) = self.inp.halves(period);
        Timing {
            out,
            inp,
            real_hz: crate::HCLK_HZ / out_period,
        }
    }
}

/// Spin counts for one SWCLK frequency.
#[derive(Clone, Copy)]
struct Timing {
    out: Halves,
    inp: Halves,
    /// SWCLK the write kernel actually runs at (the read kernel is within a cycle or two of it).
    real_hz: u32,
}

/// The pins of one transfer.
#[derive(Clone, Copy)]
struct Bus {
    /// SWCLK's mask.
    clk: u32,
    /// SWDIO's mask.
    dio: u32,
    /// SWDIO's pin number.
    dio_pin: u32,
}

impl Bus {
    /// The session's lines, all on port B.
    fn now() -> Self {
        let (clk, dio) = lines();
        Self {
            clk: 1 << (clk.pin & 15),
            dio: 1 << (dio.pin & 15),
            dio_pin: (dio.pin & 15) as u32,
        }
    }

    fn bsrr(&self) -> *mut u32 {
        GPIOB.bsrr().as_ptr() as *mut u32
    }

    fn idr(&self) -> *mut u32 {
        GPIOB.idr().as_ptr() as *mut u32
    }
}

/// The MCU's pins of SWCLK and SWDIO: the header's, or on the plug those for the orientation in use.
fn lines() -> (McuPin, McuPin) {
    if ON_HEADER.load(Ordering::Relaxed) {
        (swd_header::SWCLK, swd_header::SWDIO)
    } else if swapped() {
        (sbu::SBU2_PP, sbu::SBU1_PP)
    } else {
        (sbu::SBU1_PP, sbu::SBU2_PP)
    }
}

/// SWDIO of the session's port, `Err` while its lines are not up (counted).
fn swdio() -> Result<sbu_path::Swdio, Gone> {
    let line = if ON_HEADER.load(Ordering::Relaxed) {
        swd_header::swdio()
    } else {
        sbu_path::swdio(swapped())
    };
    if line.is_none() {
        cnt!(swd_path_lost: u32);
    }
    line.ok_or(Gone)
}

/// The output level of `p` on the plug, for a line that transmits now or next.
fn set_level(p: McuPin, high: bool) {
    sbu_path::write_pin(
        p,
        PinWrite {
            output: Some(high),
            open_drain: false,
            pull: 0,
            af: None,
            mode: MODE_INPUT,
        },
    );
}

/// The wire side of the CMSIS-DAP commands and the session around it. `src/cmsis_dap.rs` owns the only one.
pub struct SwdHost {
    cal: Calibration,
    timing: Timing,
    asked_hz: u32,
    /// SWDIO while a sequence of the debugger has the target drive it. [`Host::pace`] never waits then.
    target_drives: Option<sbu_path::Swdio>,
    /// When the command began, and when the other tasks last had a turn.
    began: Instant,
    turned: Instant,
}

impl SwdHost {
    /// Times the kernels: before any function has the SBU pins. The header's lines are on the same GPIO port, so the
    /// numbers hold for them too.
    pub fn new() -> Self {
        let cal = Calibration::measure(Bus::now());
        let timing = cal.timing(DEFAULT_FREQUENCY_HZ);
        CLOCK_HZ.store(timing.real_hz, Ordering::Relaxed);
        let Calibration { out, inp } = cal;
        defmt::info!(
            "swd: cycles per bit out {}+{}/spin, in {}+{}/spin, top SWCLK {} Hz",
            out.base,
            out.per_spin,
            inp.base,
            inp.per_spin,
            cal.timing(turn::SWCLK_LOOP_HZ).real_hz
        );
        let now = Instant::now();
        Self {
            cal,
            timing,
            asked_hz: DEFAULT_FREQUENCY_HZ,
            target_drives: None,
            began: now,
            turned: now,
        }
    }

    /// A command starts now: the time it may take counts from here.
    pub fn begin(&mut self) {
        self.began = Instant::now();
        self.turned = self.began;
    }

    fn retime(&mut self) {
        self.timing = self.cal.timing(self.asked_hz);
        CLOCK_HZ.store(self.timing.real_hz, Ordering::Relaxed);
        crate::ww::OBSERVE.mark_changed_swd_session();
    }

    /// The header's lines for a new session, `false` when they are not to be had (counted).
    async fn take_header(&mut self) -> bool {
        if vio::check_on().is_err() {
            cnt!(swd_no_supply: u32, warn);
            return false;
        }
        if let Err(by) = swd_header::take().await {
            return refused(Denied::InUse(by));
        }
        true
    }

    /// The SBU lines and the plug CC for a new session, `false` when they are not to be had (counted).
    async fn take_plug(&mut self) -> bool {
        if sbu_path::check_supplies().is_err() {
            cnt!(swd_no_supply: u32, warn);
            return false;
        }
        if let Err(d) = pins::claim(Holder::Swd) {
            return refused(d);
        }
        if !ucpd::debug_accessory() {
            cnt!(swd_cc_held: u32);
        }
        let (clk, dio) = (sbu::SBU1_PP, sbu::SBU2_PP);
        // what both lines drive first
        set_level(clk, false);
        set_level(dio, false);
        sbu_path::set_route(Holder::Swd, Route::PushPull(Lines::RECEIVE), Source::Output);
        if sbu_path::ready().await.is_err() {
            cnt!(swd_path_errors: u32, warn);
            return false;
        }
        Timer::after(SBU_SETTLE).await;
        if orientation() == Orientation::Auto {
            resolve_orientation();
        }
        sbu_path::set_route(
            Holder::Swd,
            Route::PushPull(Lines::TRANSMIT),
            Source::Output,
        );
        true
    }

    /// One access: request, turnaround, acknowledge, the data with its parity, idle cycles.
    fn transaction(&self, access: Access, data: u32, idle: u32) -> Result<u32, Fault> {
        let mut dio = swdio().map_err(|Gone| Fault::Protocol)?;
        let bus = Bus::now();
        let Timing { out, inp, .. } = self.timing;
        // the start bit is 1
        dio.transmit(true);
        out_bits(bus, bus.dio, out, u32::from(access.request()), 8);
        dio.receive();
        out_bits(bus, 0, out, 0, 1);
        let ack = Fault::from_ack(in_bits(bus, inp, 3));
        // one more turnaround, where the direction changes back
        let result = match ack {
            Ok(()) if access.is_read() => {
                let value = in_bits(bus, inp, 32);
                let parity = in_bits(bus, inp, 1);
                out_bits(bus, 0, out, 0, 1);
                if parity == value.count_ones() & 1 {
                    Ok(value)
                } else {
                    cnt!(swd_parity_errors: u32);
                    Err(Fault::Protocol)
                }
            }
            Ok(()) => {
                out_bits(bus, 0, out, 0, 1);
                dio.transmit(data & 1 != 0);
                out_bits(bus, bus.dio, out, data, 32);
                out_bits(bus, bus.dio, out, data.count_ones() & 1, 1);
                Ok(0)
            }
            Err(e) => {
                if e == Fault::Protocol {
                    // the target may have acknowledged and send its data now: SWDIO is its own until that is over
                    out_bits(bus, 0, out, 0, 32);
                    out_bits(bus, 0, out, 0, 1);
                }
                out_bits(bus, 0, out, 0, 1);
                Err(e)
            }
        };
        dio.transmit(false);
        let mut left = idle.max(IDLE_CYCLES);
        while left > 0 {
            let n = left.min(32);
            out_bits(bus, bus.dio, out, 0, n);
            left -= n;
        }
        result
    }
}

/// Another function has pins of the session: always `false`.
pub fn refused(d: Denied) -> bool {
    cnt!(swd_pins_refused: u32, warn);
    defmt::warn!("SWD refused: pins {}", d);
    false
}

/// Resolves `Auto` from the levels the target gives the SBU lines, both of which receive (FW-70).
fn resolve_orientation() {
    let (sbu1_high, sbu2_high) = sbu_path::levels();
    let code = match sbu::orientation_from_levels(sbu1_high, sbu2_high) {
        Some(Orientation::Swapped) => 2,
        Some(_) => 1,
        None => {
            cnt!(swd_orientation_unknown: u32);
            0
        }
    };
    defmt::info!(
        "swd: orientation auto, SBU1 {} SBU2 {}: {}",
        sbu1_high,
        sbu2_high,
        ["unknown, normal", "normal", "swapped"][code as usize]
    );
    RESOLVED.store(code, Ordering::Relaxed);
}

impl Host for SwdHost {
    async fn connect(&mut self) -> bool {
        self.disconnect();
        CONNECTING.store(true, Ordering::Relaxed);
        let header = HEADER_NEXT.load(Ordering::Relaxed);
        ON_HEADER.store(header, Ordering::Relaxed);
        let taken = if header {
            self.take_header().await
        } else {
            self.take_plug().await
        };
        if taken {
            SESSION.store(true, Ordering::Relaxed);
            self.retime();
        } else {
            self.disconnect();
        }
        CONNECTING.store(false, Ordering::Relaxed);
        taken
    }

    fn disconnect(&mut self) {
        self.target_drives = None;
        if ON_HEADER.load(Ordering::Relaxed) {
            swd_header::let_go();
        } else {
            sbu_path::release(Holder::Swd);
            ucpd::debug_accessory_off();
        }
        RESOLVED.store(0, Ordering::Relaxed);
        if SESSION.load(Ordering::Relaxed) {
            SESSION.store(false, Ordering::Relaxed);
            crate::ww::OBSERVE.mark_changed_swd_session();
        }
    }

    fn connected(&self) -> bool {
        SESSION.load(Ordering::Relaxed)
    }

    fn set_clock(&mut self, hz: u32) {
        self.asked_hz = hz;
        self.retime();
        defmt::debug!("swd: SWCLK {} Hz asked, {} Hz", hz, self.timing.real_hz);
    }

    fn access(&mut self, access: Access, data: u32, idle: u8) -> Result<u32, Fault> {
        self.transaction(access, data, u32::from(idle))
    }

    fn clock_out(&mut self, word: u32, bits: u32) -> Result<(), Gone> {
        let mut dio = swdio()?;
        let bus = Bus::now();
        dio.transmit(word & 1 != 0);
        out_bits(bus, bus.dio, self.timing.out, word, bits);
        Ok(())
    }

    fn clock_in(&mut self, bits: u32) -> Result<u32, Gone> {
        if self.target_drives.is_none() {
            return Err(Gone);
        }
        Ok(in_bits(Bus::now(), self.timing.inp, bits))
    }

    fn turn(&mut self, to: Swdio) {
        self.target_drives = match (to, self.target_drives.take()) {
            (Swdio::Host, _) => None,
            (Swdio::Target, Some(d)) => Some(d),
            (Swdio::Target, None) => swdio().ok().map(|mut d| {
                d.receive();
                d
            }),
        };
    }

    fn take_reset(&mut self) -> bool {
        swd_header::take_reset()
    }

    fn set_levels(&mut self, swclk: Option<bool>, swdio: Option<bool>, nreset: Option<bool>) {
        // the output levels only: the modes are the path's or were set by the connect
        let (clk, dio) = lines();
        if let Some(high) = swclk {
            sbu_path::write_level(clk, high);
        }
        if let Some(high) = swdio {
            sbu_path::write_level(dio, high);
        }
        if let Some(high) = nreset {
            swd_header::set_reset(high);
        }
    }

    fn levels(&self) -> Levels {
        let (clk, dio) = lines();
        Levels {
            swclk: sbu_path::is_high(clk),
            swdio: sbu_path::is_high(dio),
            nreset: swd_header::reset_high(),
        }
    }

    async fn pace(&mut self) -> Pace {
        // the path must stay as it is while the target drives SWDIO: at most 64 bits a time
        if self.target_drives.is_none() && self.turned.elapsed() >= RUN_TIME {
            yield_now().await;
            self.turned = Instant::now();
        }
        self.pace_now()
    }

    async fn sleep(&mut self, us: u32) -> Pace {
        Timer::after_micros(u64::from(us)).await;
        self.turned = Instant::now();
        self.pace_now()
    }
}

impl SwdHost {
    fn pace_now(&self) -> Pace {
        if RELEASE_REQUEST.signaled() {
            Pace::Ended
        } else if self.began.elapsed() >= COMMAND_TIME {
            Pace::Late
        } else {
            Pace::Go
        }
    }
}
