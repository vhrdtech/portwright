//! SWD host over the plug SBU lines (FW-15), for probe-rs over CMSIS-DAP v2 (`src/cmsis_dap.rs` carries the USB
//! side) and for the Hi-Z [`release`] used by bench power-cut tests (first use: the power-cut bench).
//!
//! Not run on B153B yet (FW-89): nothing implements [`SwdLines`] and [`SwdTarget`], the pins of its SBU path, so no
//! host is built and the CMSIS-DAP interface is not in the USB device. What does not depend on those pins is here
//! and compiled: the kernels, their calibration, the SWD transactions (bit-bang and SPI2), the `dap_rs` glue and
//! the session flow. The B153A implementation of the pins is at the tag `rev-a-final`.
//!
//! Orientation is a setting (`plug.orientation`). `Normal` and `Swapped` are used as set. `Auto` is resolved at
//! each `DAP_Connect` once the plug CC is driven (FW-70): the SBU lines get pull-ups for [`SBU_SETTLE`], and the
//! net the target pulls low carries its SWCLK (`portwright_board::sbu`). Levels that tell nothing (no target, an
//! unpowered one) count `swd_orientation_unknown` and leave `Normal`. Setting and resolution are globals, not part
//! of the pin driver's state, so [`set_orientation`] can take effect without reaching into the `dap_rs::Dap` state
//! machine, which owns the pins while a CMSIS-DAP host is connected.
//!
//! `dap_rs` is used for CMSIS-DAP command processing (request parsing, transfer retries, ack/parity handling) but
//! not its `usb` module: that targets the separate `usb-device` crate, not the bedrock_usb stack used here.
//! [`crate::cmsis_dap`] feeds it raw packets instead.
//!
//! The bit-bang kernels and how their timing is calibrated: see "Bit-bang kernels" below (FW-20). This crate has no
//! test target (`fw/portwright/Cargo.toml`, like the rest of the firmware): the timing arithmetic is unit-tested in
//! `portwright_dap::swclk`, the real clock can only be checked with a scope or logic analyzer on hardware.
//!
//! **Plug CC drive (FW-17)**: a downstream board such as B129A gates its SBU->SWD mux on CC voltage (comparators on
//! both CC lines, switching a 74LVC1G08 `SWD_SEL`), so without a driven CC it never routes the plug SBU lines to its
//! own MCU. [`SwdTarget::drive_cc`] drives it only while a CMSIS-DAP session is connected, Hi-Z everywhere else:
//! driven CC back-feeds an unpowered DUT through the comparator inputs otherwise.
#![expect(
    dead_code,
    reason = "the host runs once FW-89 implements SwdLines and SwdTarget for B153B's SBU path"
)]

use core::arch::asm;
use core::ptr::write_volatile;
use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use cnt::cnt;
use cortex_m::asm::delay as cycle_delay;
use dap_rs::dap::{Dap, DapLeds, HostStatus};
use dap_rs::swd::{self, APnDP, DPRegister, RnW};
use dap_rs::swj::{self, Dependencies};
use dap_rs::{jtag, swo};
use embassy_stm32::pac;
use embassy_stm32::pac::gpio::{Gpio, vals};
use embassy_stm32::pac::spi::vals as spi_vals;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Delay, Duration, Timer};
use portwright_api::{Orientation, SwdMode};
use portwright_dap::swclk::{Halves, KernelCost, spi_prescaler};

use crate::pins;
use portwright_board::pins::Holder;

const SYSCLK_HZ: u32 = 64_000_000;
/// Floor on SWCLK: slow enough that bit-bang jitter (task scheduling, interrupts) cannot matter.
const MIN_FREQUENCY_HZ: u32 = 10_000;
/// Ceiling on the requested SWCLK: about what the kernels do at their fastest with both clock halves equal
/// (measured 13 Oct 2026: about 3 MHz). The clock actually reached is lower when the kernels can't go that fast
/// (see [`Calibration`]); `DAP_SWJ_Clock` still answers OK then, and the boot log says what the top speed is.
const MAX_FREQUENCY_HZ: u32 = 3_000_000;
/// Default SWCLK before the host sends `DAP_SWJ_Clock`.
const DEFAULT_FREQUENCY_HZ: u32 = 400_000;
/// Idle cycles driven after each SWD register transaction, SWDIO low: more than the one bit the spec requires,
/// to give the DUT margin without a measured minimum.
const IDLE_CYCLES: u32 = 8;

/// The orientation set through `plug.orientation` (API-8): 0 = [`Orientation::Auto`], 1 = [`Orientation::Normal`],
/// 2 = [`Orientation::Swapped`]. A global rather than part of the pin driver's state: see the module doc.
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

/// What `Auto` resolved to at the last `DAP_Connect`, coded as [ORIENTATION]: 1 = `Normal`, 2 = `Swapped`; 0 = not
/// resolved (no session, or levels that told nothing), which acts as `Normal`.
static RESOLVED: AtomicU8 = AtomicU8::new(0);

/// A CMSIS-DAP session is connected (`swd.session`).
static SESSION: AtomicBool = AtomicBool::new(false);

/// SWCLK the bit-bang kernels reach for the clock the host asked for last, in Hz (`swd.session`).
static CLOCK_HZ: AtomicU32 = AtomicU32::new(0);

/// How long the SBU pull-ups and the target's mux get before the levels are read. The mux follows the CC drive
/// through comparators and a gate (microseconds); a 40 kΩ pull-up charges the line in a few more.
const SBU_SETTLE: Duration = Duration::from_millis(1);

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
    let orientation = if swapped() {
        Orientation::Swapped
    } else {
        Orientation::Normal
    };
    Some((orientation, CLOCK_HZ.load(Ordering::Relaxed)))
}

/// An [`SwdHost`] exists: its task answers [`release`].
static HOST: AtomicBool = AtomicBool::new(false);
static RELEASE_REQUEST: Signal<CriticalSectionRawMutex, ()> = Signal::new();
static RELEASE_DONE: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// Release the SWD-host pins to Hi-Z, independent of any CMSIS-DAP session (`sbu.release`, FW-15).
/// Waits for `src/cmsis_dap.rs`'s task to have actually done it, so a caller about to cut the DUT's power can
/// rely on it.
pub async fn release() {
    if !HOST.load(Ordering::Relaxed) {
        // no task to ask, and nothing drives the SBU lines
        return;
    }
    RELEASE_REQUEST.signal(());
    RELEASE_DONE.wait().await;
}

/// Waits for a pending [`release`] request. For `src/cmsis_dap.rs`'s task, which owns the [`SwdHost`] and must
/// service requests even while otherwise waiting for a USB packet.
pub(crate) async fn wait_release_request() {
    RELEASE_REQUEST.wait().await;
}

/// Answers a [`release`] call once the pins have actually been released.
pub(crate) fn signal_release_done() {
    RELEASE_DONE.signal(());
}

// ---- Bit-bang kernels (FW-20) ----
//
// Two small loops do all the clocking, in inline assembly on a port's BSRR / BRR / IDR: one store per edge, SWCLK
// falling and the next SWDIO bit in the same BSRR write. Assembly rather than Rust because the compiler spilled the
// loop's values to the stack (about 24 cycles per bit at the least, 2.7 MHz) and its cycle count changes with the
// build profile; the assembly loops are 11-12 cycles plus 3 per spin iteration by the instruction count (about 21
// at the fastest on the scope, so about 3 MHz), the same in every build, with both clock halves the same length. They take the pin masks as arguments, so the orientation is resolved once per transfer
// ([`SwdPins::engage`]), not per edge. Each clock half is padded with a countdown loop (`subs` + `bne`, a fixed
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
/// driver runs on TIM4). Done with SWCLK/SWDIO analog: the kernels then only change the port's output data bits,
/// which reach no pin in that mode, so the plug sees nothing. Interrupts are off for the
/// few microseconds it takes. Per kernel, bits are timed in two batch sizes (the difference drops the call and
/// SysTick read overhead) with two spin counts per half (the difference is the spin cost); the arithmetic is
/// `portwright_dap::swclk`, unit-tested on the host.
#[derive(Clone, Copy)]
struct Calibration {
    out: KernelCost,
    inp: KernelCost,
}

impl Calibration {
    /// `bus` is a pair of pins in analog mode.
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

    fn timing(&self, frequency_hz: u32) -> Timing {
        let hz = frequency_hz.clamp(MIN_FREQUENCY_HZ, MAX_FREQUENCY_HZ);
        let period = SYSCLK_HZ.div_ceil(hz);
        let (out, out_period) = self.out.halves(period);
        let (inp, _) = self.inp.halves(period);
        Timing {
            out,
            inp,
            real_hz: SYSCLK_HZ / out_period,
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

/// The pins of one transfer, on one GPIO port: resolved once from the orientation and the mode by
/// [`SwdLines::engage`].
#[derive(Clone, Copy)]
pub struct Bus {
    port: Gpio,
    /// SWCLK's mask.
    clk: u32,
    /// SWDIO's mask.
    dio: u32,
    /// SWCLK's pin number.
    clk_pin: u32,
    /// SWDIO's pin number.
    dio_pin: u32,
}

impl Bus {
    /// SWCLK on pin `clk_pin` and SWDIO on pin `dio_pin` of `port`, both 0..=15.
    pub fn new(port: Gpio, clk_pin: u8, dio_pin: u8) -> Self {
        debug_assert!(clk_pin < 16 && dio_pin < 16, "not a pin of a port");
        let (clk_pin, dio_pin) = (u32::from(clk_pin & 15), u32::from(dio_pin & 15));
        Self {
            port,
            clk: 1 << clk_pin,
            dio: 1 << dio_pin,
            clk_pin,
            dio_pin,
        }
    }

    fn bsrr(&self) -> *mut u32 {
        self.port.bsrr().as_ptr() as *mut u32
    }

    fn idr(&self) -> *mut u32 {
        self.port.idr().as_ptr() as *mut u32
    }

    /// SWDIO driven by the host, starting at `level`.
    fn dio_drive(&self, level: bool) {
        self.drive(self.dio_pin, level);
    }

    /// Pin `pin` of the port an output at `level`: output data set before the mode, so no glitch.
    fn drive(&self, pin: u32, level: bool) {
        let d = pin as usize;
        cortex_m::interrupt::free(|_| {
            self.port.bsrr().write(|w| {
                if level {
                    w.set_bs(d, true)
                } else {
                    w.set_br(d, true)
                }
            });
            self.port
                .moder()
                .modify(|w| w.set_moder(d, vals::Moder::Output));
        });
    }

    /// SWDIO released to the target, a pull-up on the line holding it high meanwhile ([`SwdLines::engage`]).
    fn dio_release(&self) {
        let d = self.dio_pin as usize;
        cortex_m::interrupt::free(|_| {
            self.port
                .moder()
                .modify(|w| w.set_moder(d, vals::Moder::Input))
        });
    }

    /// The levels of SWCLK and SWDIO.
    fn levels(&self) -> (bool, bool) {
        let idr = self.port.idr().read();
        (
            idr.idr(self.clk_pin as usize) == vals::Idr::High,
            idr.idr(self.dio_pin as usize) == vals::Idr::High,
        )
    }
}

/// The board's pins the SWD host clocks. Every method leaves the pins it does not name alone.
pub trait SwdLines {
    /// Whether SPI2 reaches the plug in this orientation ([`SwdMode::Spi`]); else the session bit-bangs.
    fn has_spi(&self, swapped: bool) -> bool;

    /// The pins for this orientation, on SPI2's when `spi`, without touching them.
    fn bus(&self, swapped: bool, spi: bool) -> Bus;

    /// Puts [`bus`](Self::bus)'s SWCLK out as a GPIO, push-pull and low, and lets the level shifters pass it to the
    /// plug, only ever with driven levels. SWDIO's direction stays, an input the first time, with a pull-up on the
    /// line for the turnarounds. With `spi`, SPI2's pins have their alternate functions selected.
    fn engage(&mut self, swapped: bool, spi: bool) -> Bus;

    /// SPI2 to SCK (`sck`) and MOSI (`mosi`) on their pins, or the GPIO modes: SCK a plain output (driven low: its
    /// output data stays low, and SPI2 idles SCK low too, so the switch is glitch-free), MOSI an input.
    fn spi_modes(&mut self, sck: bool, mosi: bool);

    /// Cuts the level shifters off first, then puts every pin of the host in analog mode without a pull. Idempotent.
    fn hi_z(&mut self);
}

/// What the SWD host needs from the plug besides its lines, to see a target behind a CC-gated mux.
pub trait SwdTarget {
    /// Whether [`drive_cc`](Self::drive_cc) drives the plug CC, so a target behind it can be seen on SBU (FW-70).
    const DRIVES_CC: bool;

    /// Both plug CC lines high, or Hi-Z.
    fn drive_cc(&mut self, on: bool);

    /// The SBU lines inputs with pull-ups (`on`), or analog without.
    fn sense_sbu(&mut self, on: bool);

    /// The levels of the SBU1 and SBU2 nets.
    fn sbu_levels(&self) -> (bool, bool);
}

// ---- SPI-driven SWD (FW-21) ----
//
// SWCLK = SPI2_SCK, SWDIO = SPI2_MOSI and SPI2_MISO on the same net, full duplex: MOSI is switched to input (MODER)
// while the target drives, so MISO hears the target. The pins, and in which orientation they reach the plug, are the
// board's ([`SwdLines::has_spi`]); without them the session bit-bangs.
//
// Every frame is CPOL 0 / CPHA 0, LSB first: MOSI changes on the falling edge and the target samples on the rising
// one, as SWD wants; MISO is sampled on the rising edge, which reads the bit the target put out on the previous
// rising edge: the same point as the bit-bang's sample just before the edge, with the propagation through the
// shifter, the cable and the target's output delay as the hold margin. Frames are 4..16 bits, so a transaction is
// cut as: request 8 | turnaround + ack 4 | then for a read data 16 + 14 + (2 data + parity + turnaround) 4, idle 8
// with MOSI back on; for a write (turnaround + 15 data) 16 + 16 + (1 data + parity + idle 8) 10.
//
// Who drives SWDIO when, so the host never fights the target: MOSI goes back on only where the target is either
// done (after a read's last turnaround) or driving the same level. For a write, the frame after the ack starts with
// the turnaround bit while the target may still be driving its last ack bit; that bit is 0 for OK, and MOSI then
// outputs 0 too (the SPI keeps the last bit sent, 0 from the receive frames). A WAIT or FAULT ack is followed by a
// bit-banged turnaround and idle on the same pins ([`out_bits`]), released exactly like the bit-bang path.
// Sequences (line reset, JTAG-to-SWD, any bit count) and clocks under PCLK / 256 bit-bang on the same pins.

/// Ceiling on the SPI-driven SWCLK: 4 MHz worked on B153A + B129A (13 Oct 2026), 8 MHz failed there (protocol errors:
/// weak highs through the shifter against the DUT's network, see FEATURES.md FW-21).
const SPI_MAX_HZ: u32 = 4_000_000;
/// SPI2's kernel clock: PCLK, APB undivided (`src/main.rs`).
const PCLK_HZ: u32 = SYSCLK_HZ;
/// Polls of SPI2's status per frame before giving up: a 16-bit frame at 250 kHz takes about 4100 CPU cycles.
const SPI_POLL_LIMIT: u32 = 20_000;
/// `false` = [`SwdMode::BitBang`], `true` = [`SwdMode::Spi`]. Global like the orientation; the `swd-spi` build
/// feature makes SPI the default.
static MODE_SPI: AtomicBool = AtomicBool::new(cfg!(feature = "swd-spi"));

pub fn set_mode(mode: SwdMode) {
    MODE_SPI.store(mode == SwdMode::Spi, Ordering::Relaxed);
}

pub fn mode() -> SwdMode {
    if MODE_SPI.load(Ordering::Relaxed) {
        SwdMode::Spi
    } else {
        SwdMode::BitBang
    }
}

/// SPI2 on as the master, 8-bit frames, with prescaler `br`.
fn spi_start(br: u8) {
    embassy_stm32::rcc::enable_and_reset::<embassy_stm32::peripherals::SPI2>();
    let spi = pac::SPI2;
    spi.cr1().write(|w| {
        w.set_mstr(spi_vals::Mstr::Master);
        w.set_ssm(true);
        w.set_ssi(true);
        w.set_lsbfirst(spi_vals::Lsbfirst::LsbFirst);
        w.set_br(spi_vals::Br::from_bits(br));
    });
    spi.cr2().write(|w| {
        w.set_ds(spi_vals::Ds::Bits8);
        w.set_frxth(spi_vals::Frxth::Quarter);
    });
    spi.cr1().modify(|w| w.set_spe(true));
}

/// One SPI2 frame of `bits` (4..=16), LSB first, full duplex: sends `tx`, returns what MISO saw at each rising
/// edge, once the frame is completely over (BSY clear: the last SCK edge is out). Only called while idle between
/// frames, which is when the data size may change. `AckProtocol` if SPI2 does not finish in time, which only a
/// misconfiguration could cause (counted).
fn spi_frame(bits: u32, tx: u32) -> swd::Result<u32> {
    let spi = pac::SPI2;
    let small = bits <= 8;
    spi.cr2().modify(|w| {
        w.set_ds(spi_vals::Ds::from_bits(bits as u8 - 1));
        w.set_frxth(if small {
            spi_vals::Frxth::Quarter
        } else {
            spi_vals::Frxth::Half
        });
    });
    // A data-register access as wide as the frame: a 16-bit write of a frame of 8 bits or less sends two.
    if small {
        spi.dr8().write_value(tx as u8);
    } else {
        spi.dr16().write_value(tx as u16);
    }
    let wait = |done: &dyn Fn() -> bool| {
        for _ in 0..SPI_POLL_LIMIT {
            if done() {
                return Ok(());
            }
        }
        cnt!(swd_spi_timeouts: u32);
        Err(swd::Error::AckProtocol)
    };
    wait(&|| spi.sr().read().rxne())?;
    let rx = if small {
        spi.dr8().read() as u32
    } else {
        spi.dr16().read() as u32
    };
    wait(&|| !spi.sr().read().bsy())?;
    Ok(rx & ((1 << bits) - 1))
}

/// SWD pins: implements `dap_rs`'s `swj::Dependencies`, `swd::Swd` and `jtag::Jtag` all on one type (DEPS = SWD =
/// JTAG), relying on the standard library's blanket `impl<T> From<T> for T` to satisfy the `From` bounds those
/// traits ask for.
pub struct SwdPins<L> {
    lines: L,
    /// The SPI pins are engaged and SPI2 is on.
    on_spi: bool,
    /// SPI2 prescaler for the current clock, `None` under PCLK / 256 (bit-bang on SPI2's pins then).
    spi_br: Option<u8>,
    cal: Calibration,
    timing: Timing,
}

impl<L: SwdLines> SwdPins<L> {
    fn new(mut lines: L) -> Self {
        // Hi-Z first: the calibration toggles the output data bits, which must not reach the plug.
        lines.hi_z();
        let cal = Calibration::measure(lines.bus(false, false));
        let timing = cal.timing(DEFAULT_FREQUENCY_HZ);
        CLOCK_HZ.store(timing.real_hz, Ordering::Relaxed);
        let top = cal.timing(MAX_FREQUENCY_HZ).real_hz;
        let Calibration { out, inp } = cal;
        defmt::info!(
            "swd: cycles per bit out {}+{}/spin, in {}+{}/spin, top SWCLK {} Hz",
            out.base,
            out.per_spin,
            inp.base,
            inp.per_spin,
            top
        );
        SwdPins {
            lines,
            on_spi: false,
            spi_br: spi_prescaler(PCLK_HZ, DEFAULT_FREQUENCY_HZ.min(SPI_MAX_HZ)),
            cal,
            timing,
        }
    }

    /// SPI2's pins carry this transfer: SPI mode asked for, and a cable it works with.
    fn use_spi(&self) -> bool {
        MODE_SPI.load(Ordering::Relaxed) && self.lines.has_spi(swapped())
    }

    /// Resolves the orientation and the mode for one transfer and engages those pins, releasing the others. Every
    /// clocking path calls it: after reset or a release the pins are inputs, and probe-rs starts with SWJ_Sequence,
    /// not SWJ_Pins. SWCLK is always push-pull: whichever net carries it, this driver is the only one on the plug
    /// SBU lines (the claim table). SWDIO's direction is left as it is.
    fn engage(&mut self) -> Bus {
        let spi = self.use_spi();
        if self.on_spi && !spi {
            self.release_spi();
        }
        if spi && !self.on_spi {
            self.lines.hi_z();
            spi_start(self.spi_br.unwrap_or(7));
            self.on_spi = true;
        }
        self.lines.engage(swapped(), spi)
    }

    /// Off SPI2's pins: they let go before SPI2 stops, so the plug never sees SWCLK pulled up. Idempotent.
    fn release_spi(&mut self) {
        self.lines.hi_z();
        if self.on_spi {
            pac::SPI2.cr1().modify(|w| w.set_spe(false));
            self.on_spi = false;
        }
    }

    fn write_bits(&mut self, nbits: usize, data: &[u8]) {
        let bus = self.engage();
        bus.dio_drive(data.first().is_some_and(|b| b & 1 != 0));
        for (i, chunk) in data.chunks(4).enumerate() {
            let n = nbits.saturating_sub(i * 32).min(32) as u32;
            if n == 0 {
                break;
            }
            let mut word = [0u8; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            out_bits(bus, bus.dio, self.timing.out, u32::from_le_bytes(word), n);
        }
    }

    fn read_bits(&mut self, nbits: usize, data: &mut [u8]) {
        let bus = self.engage();
        bus.dio_release();
        let len = nbits.div_ceil(8).min(data.len());
        for (i, chunk) in data[..len].chunks_mut(4).enumerate() {
            let n = nbits.saturating_sub(i * 32).min(32) as u32;
            let word = in_bits(bus, self.timing.inp, n).to_le_bytes();
            chunk.copy_from_slice(&word[..chunk.len()]);
        }
    }

    /// One ARM ADIv5 SWD register transaction: 8-bit request, turnaround, 3-bit ack, then (on ack OK) a 32-bit
    /// data phase with parity, in the direction given by `rnw`. On a read, returns the data; `write_value` is
    /// ignored. On a write, `write_value` is sent; the return value is unused.
    fn transaction(
        &mut self,
        apndp: APnDP,
        rnw: RnW,
        a: DPRegister,
        write_value: u32,
    ) -> swd::Result<u32> {
        let bus = self.engage();
        if self.on_spi && self.spi_br.is_some() {
            return self.spi_transaction(bus, apndp, rnw, a, write_value);
        }
        let Timing { out, inp, .. } = self.timing;
        let request = swd::make_request(apndp, rnw, a);
        // A request starts with its start bit, 1.
        bus.dio_drive(true);
        out_bits(bus, bus.dio, out, request as u32, 8);

        // Turnaround: host releases SWDIO so the target can drive the ack.
        bus.dio_release();
        out_bits(bus, 0, out, 0, 1);

        let ack = in_bits(bus, inp, 3) as u8;
        let ack_result = swd::Ack::try_ok(ack);

        // Exactly one more turnaround happens in this transaction, at the one point where the direction
        // changes again: back to the target->host direction for a read's data phase (none needed, same
        // direction as the ack just read), or back to host->target before a write's data phase or before the
        // idle cycles below.
        let result = match (ack_result, rnw) {
            (Ok(()), RnW::R) => {
                let data = in_bits(bus, inp, 32);
                let parity = in_bits(bus, inp, 1) != 0;
                out_bits(bus, 0, out, 0, 1);
                if parity != (data.count_ones() % 2 == 1) {
                    Err(swd::Error::BadParity)
                } else {
                    Ok(data)
                }
            }
            (Ok(()), RnW::W) => {
                out_bits(bus, 0, out, 0, 1);
                bus.dio_drive(write_value & 1 != 0);
                out_bits(bus, bus.dio, out, write_value, 32);
                out_bits(bus, bus.dio, out, write_value.count_ones() & 1, 1);
                Ok(0)
            }
            (Err(e), _) => {
                // No data phase on WAIT/FAULT.
                out_bits(bus, 0, out, 0, 1);
                Err(e)
            }
        };

        bus.dio_drive(false);
        out_bits(bus, bus.dio, out, 0, IDLE_CYCLES);
        result
    }

    /// [`Self::transaction`] through SPI2 (FW-21): the frame cut and who drives when are in "SPI-driven SWD" above.
    /// `bus` is SPI2's pins, SCK a GPIO output (from [`Self::engage`]).
    fn spi_transaction(
        &mut self,
        bus: Bus,
        apndp: APnDP,
        rnw: RnW,
        a: DPRegister,
        write_value: u32,
    ) -> swd::Result<u32> {
        self.lines.spi_modes(true, true);
        spi_frame(8, swd::make_request(apndp, rnw, a) as u32)?;
        self.lines.spi_modes(true, false);
        // turnaround (junk: nobody drives yet), then the three ack bits
        let ack = ((spi_frame(4, 0)? >> 1) & 0b111) as u8;
        match (swd::Ack::try_ok(ack), rnw) {
            (Ok(()), RnW::R) => {
                let low = spi_frame(16, 0)?;
                let mid = spi_frame(14, 0)?;
                // the last two data bits, parity, turnaround (the target lets go)
                let tail = spi_frame(4, 0)?;
                self.lines.spi_modes(true, true);
                spi_frame(IDLE_CYCLES, 0)?;
                let data = low | (mid << 16) | ((tail & 0b11) << 30);
                let parity = (tail >> 2) & 1 != 0;
                if parity != (data.count_ones() % 2 == 1) {
                    Err(swd::Error::BadParity)
                } else {
                    Ok(data)
                }
            }
            (Ok(()), RnW::W) => {
                // MOSI drives 0 from here, the level of the OK ack's last bit the target may still be driving
                self.lines.spi_modes(true, true);
                let parity = write_value.count_ones() & 1;
                spi_frame(16, (write_value << 1) & 0xFFFF)?;
                spi_frame(16, (write_value >> 15) & 0xFFFF)?;
                spi_frame(2 + IDLE_CYCLES, (write_value >> 31) | (parity << 1))?;
                Ok(0)
            }
            (Err(e), _) => {
                // No data phase. Turnaround and idle bit-banged: released for the turnaround, then driven low.
                self.lines.spi_modes(false, false);
                out_bits(bus, 0, self.timing.out, 0, 1);
                bus.dio_drive(false);
                out_bits(bus, bus.dio, self.timing.out, 0, IDLE_CYCLES);
                Err(e)
            }
        }
    }
}

impl<L: SwdLines> swj::Dependencies<Self, Self> for SwdPins<L> {
    fn high_impedance_mode(&mut self) {
        // analog without pulls: the plug GPIO bank's idle state too (`portwright_board::gpio::idle`)
        self.release_spi();
    }

    fn process_swj_pins(&mut self, output: swj::Pins, mask: swj::Pins, wait_us: u32) -> swj::Pins {
        // On SPI2's pins the levels only reach the plug once they are engaged.
        let spi = self.use_spi();
        let bus = if spi {
            self.engage()
        } else {
            self.lines.bus(swapped(), false)
        };
        // Of the pins of `DAP_SWJ_Pins` only SWCLK and SWDIO are on SBU. Not timing-critical.
        if mask.contains(swj::Pins::SWCLK) {
            bus.drive(bus.clk_pin, output.contains(swj::Pins::SWCLK));
        }
        if mask.contains(swj::Pins::SWDIO) {
            bus.dio_drive(output.contains(swj::Pins::SWDIO));
        }
        if wait_us > 0 {
            cycle_delay(wait_us.saturating_mul(SYSCLK_HZ / 1_000_000));
        }
        let (clk_high, dio_high) = bus.levels();
        let mut result = swj::Pins::NRESET; // not wired: report as never asserted
        if clk_high {
            result |= swj::Pins::SWCLK;
        }
        if dio_high {
            result |= swj::Pins::SWDIO;
        }
        result
    }

    fn process_swj_sequence(&mut self, data: &[u8], nbits: usize) {
        self.write_bits(nbits, data);
    }

    fn process_swj_clock(&mut self, max_frequency: u32) -> bool {
        self.timing = self.cal.timing(max_frequency);
        self.spi_br = spi_prescaler(PCLK_HZ, max_frequency.min(SPI_MAX_HZ));
        CLOCK_HZ.store(self.timing.real_hz, Ordering::Relaxed);
        crate::ww::OBSERVE.mark_changed_swd_session();
        if self.on_spi {
            // between transfers, SPI2 idle
            if let Some(br) = self.spi_br {
                pac::SPI2
                    .cr1()
                    .modify(|w| w.set_br(spi_vals::Br::from_bits(br)));
            }
        }
        defmt::debug!(
            "swd: SWCLK {} Hz asked, {} Hz bit-bang, {} Hz SPI",
            max_frequency,
            self.timing.real_hz,
            self.spi_br.map_or(0, |br| PCLK_HZ >> (br + 1))
        );
        true
    }
}

impl<L: SwdLines> swd::Swd<Self> for SwdPins<L> {
    const AVAILABLE: bool = true;

    fn read_inner(&mut self, apndp: APnDP, a: DPRegister) -> swd::Result<u32> {
        self.transaction(apndp, RnW::R, a, 0)
    }

    fn write_inner(&mut self, apndp: APnDP, a: DPRegister, data: u32) -> swd::Result<()> {
        self.transaction(apndp, RnW::W, a, data).map(|_| ())
    }

    fn set_clock(&mut self, max_frequency: u32) -> bool {
        self.process_swj_clock(max_frequency)
    }

    fn write_sequence(&mut self, num_bits: usize, data: &[u8]) -> swd::Result<()> {
        self.write_bits(num_bits, data);
        Ok(())
    }

    fn read_sequence(&mut self, num_bits: usize, data: &mut [u8]) -> swd::Result<()> {
        self.read_bits(num_bits, data);
        Ok(())
    }
}

/// JTAG is not wired on this SBU path (only SWCLK/SWDIO, see the module doc): `AVAILABLE = false` means
/// `dap_rs` never calls into these, `DAP_Connect(JTAG)` fails cleanly instead.
impl<L: SwdLines> jtag::Jtag<Self> for SwdPins<L> {
    const AVAILABLE: bool = false;

    fn sequences(&mut self, _data: &[u8], _rxbuf: &mut [u8]) -> u32 {
        0
    }

    fn set_clock(&mut self, max_frequency: u32) -> bool {
        self.process_swj_clock(max_frequency)
    }
}

/// SWO (trace) is not wired on this SBU path either: `dap_rs` still needs a concrete type for the generic
/// parameter even unused, since `Dap::new` is called with `None::<NoSwo>`.
pub(crate) struct NoSwo;

impl swo::Swo for NoSwo {
    fn set_transport(&mut self, _transport: swo::SwoTransport) {}
    fn set_mode(&mut self, _mode: swo::SwoMode) {}
    fn set_baudrate(&mut self, _baudrate: u32) -> u32 {
        0
    }
    fn set_control(&mut self, _control: swo::SwoControl) {}
    fn polling_data(&mut self, _buf: &mut [u8]) -> u32 {
        0
    }
    fn streaming_data(&mut self) {}
    fn is_active(&self) -> bool {
        false
    }
    fn bytes_available(&self) -> u32 {
        0
    }
    fn buffer_size(&self) -> u32 {
        0
    }
    fn support(&self) -> swo::SwoSupport {
        swo::SwoSupport {
            uart: false,
            manchester: false,
        }
    }
    fn status(&mut self) -> swo::SwoStatus {
        swo::SwoStatus {
            active: false,
            trace_error: false,
            trace_overrun: false,
            bytes_available: 0,
        }
    }
}

/// The portwright status LED already carries device heartbeat / USB state (`src/led.rs`); not repurposing it here
/// without a design decision, so host-connect / host-running status from CMSIS-DAP is only logged.
pub(crate) struct NoLeds;

impl DapLeds for NoLeds {
    fn react_to_host_status(&mut self, host_status: HostStatus) {
        match host_status {
            HostStatus::Connected(true) => defmt::debug!("swd: probe-rs session connected"),
            HostStatus::Connected(false) => defmt::debug!("swd: probe-rs session disconnected"),
            HostStatus::Running(running) => defmt::trace!("swd: target running: {}", running),
        }
    }
}

pub type DapHandler<L> = Dap<'static, SwdPins<L>, NoLeds, Delay, SwdPins<L>, SwdPins<L>, NoSwo>;

/// The `dap_rs` handler on the board's pins. Used by `src/cmsis_dap.rs`, which owns it, drives
/// [`DapHandler::process_command`] from the CMSIS-DAP v2 USB endpoints, and services [`release`] requests via
/// [`SwdHost::release`].
pub struct SwdHost<L: SwdLines + 'static, T> {
    pub dap: DapHandler<L>,
    target: T,
}

impl<L: SwdLines, T: SwdTarget> SwdHost<L, T> {
    /// The host on `lines`, Hi-Z. From here on [`release`] waits for the task that runs it.
    pub fn new(lines: L, target: T) -> Self {
        HOST.store(true, Ordering::Relaxed);
        SwdHost {
            dap: Dap::new(
                SwdPins::new(lines),
                NoLeds,
                Delay,
                None,
                "portwright-swd 0.1",
            ),
            target,
        }
    }

    /// A `DAP_Connect` went through: the session holds the SBU pins in the claim table (`src/pins.rs`, API-18), and
    /// the plug CC lines too unless a UCPD2 role holds them; only then are they driven ([SwdTarget::drive_cc])
    /// and, with `Auto`, the orientation read from the SBU levels ([detect_orientation](Self::detect_orientation)).
    pub async fn connected(&mut self) {
        if let Err(d) = pins::claim(Holder::Swd) {
            cnt!(swd_claim_refused: u32, warn);
            defmt::warn!("SWD session: pins refused, {}", d);
        }
        RESOLVED.store(0, Ordering::Relaxed);
        match pins::claim(Holder::SwdCc) {
            Ok(()) => {
                self.target.drive_cc(true);
                if orientation() == Orientation::Auto && T::DRIVES_CC {
                    self.detect_orientation().await;
                }
            }
            Err(_) => {
                cnt!(swd_cc_held: u32);
            }
        }
        SESSION.store(true, Ordering::Relaxed);
        crate::ww::OBSERVE.mark_changed_swd_session();
    }

    /// Resolves `Auto` from the SBU idle levels with the plug CC driven (FW-70, see the module doc). The SBU lines
    /// are Hi-Z here (released before every connect, and `DAP_Connect` drives nothing); they get their pull-ups only
    /// for the read and float again after it.
    async fn detect_orientation(&mut self) {
        self.target.sense_sbu(true);
        Timer::after(SBU_SETTLE).await;
        let (sbu1_high, sbu2_high) = self.target.sbu_levels();
        self.target.sense_sbu(false);
        match portwright_board::sbu::orientation_from_levels(sbu1_high, sbu2_high) {
            Some(Orientation::Swapped) => {
                RESOLVED.store(2, Ordering::Relaxed);
                defmt::info!("swd: orientation auto -> swapped");
            }
            Some(_) => {
                RESOLVED.store(1, Ordering::Relaxed);
                defmt::info!("swd: orientation auto -> normal");
            }
            None => {
                cnt!(swd_orientation_unknown: u32);
                defmt::warn!(
                    "swd: orientation auto, SBU1 {} SBU2 {}: unknown, normal",
                    sbu1_high,
                    sbu2_high
                );
            }
        }
    }

    /// Before a `DAP_Connect`: `false` while another function holds the SBU pins (the plug GPIO bank, API-15), so
    /// the connect fails and the pins stay as that function set them. Else the connect starts from released pins,
    /// undoing what `debug.pin_set` left on the SBU lines (API-18).
    pub fn prepare_connect(&mut self) -> bool {
        if !self.claim_pins() {
            return false;
        }
        self.release();
        true
    }

    /// Before any other command that moves the SWD pins: takes them in the claim table, `false` while another
    /// function holds the SBU pins. A command after `swd release` takes them back, as it drives them again.
    pub fn claim_pins(&mut self) -> bool {
        match pins::claim(Holder::Swd) {
            Ok(()) => true,
            Err(d) => {
                cnt!(swd_pins_refused: u32, warn);
                defmt::warn!("SWD command refused: pins {}", d);
                false
            }
        }
    }

    /// Hi-Z the SWD-host pins and the plug CC lines, independent of any CMSIS-DAP session, and give them back in
    /// the claim table. The SBU pins stay as they are while another function holds them (the plug GPIO bank,
    /// API-15): a host's `DAP_Disconnect` after a refused connect must not undo its levels. Idempotent.
    pub fn release(&mut self) {
        if pins::claim(Holder::Swd).is_ok() {
            // `suspend` ends in `high_impedance_mode`: every SWD pin Hi-Z
            self.dap.suspend();
        }
        // the plug CC lines only when this session drove them: else a UCPD2 role holds them
        if pins::holds(Holder::SwdCc) {
            self.target.drive_cc(false);
        }
        pins::release(Holder::SwdCc);
        pins::release(Holder::Swd);
        if SESSION.load(Ordering::Relaxed) {
            SESSION.store(false, Ordering::Relaxed);
            crate::ww::OBSERVE.mark_changed_swd_session();
        }
        RESOLVED.store(0, Ordering::Relaxed);
    }
}
