//! `i2c[0]` (plug SBU, I2C1) and `i2c[1]` (header IO7 / IO8, I2C3) as masters (API-16). One task owns both
//! controllers: the handlers (`ww/i2c.rs`) never wait on a bus, they hand a [Request] over and wait for its [Reply].
//! The claim table decides who has the pins: the handler takes them (`Holder::SbuI2c` / `Holder::HeaderI2c`) before
//! the first request, [Req::Off] gives them back with the pins analog again.
//!
//! The controllers run async without DMA (the byte rate is low). embassy limits, see FEATURES.md API-16: a NACK
//! does not say its byte, neighbouring operations of one direction are merged, a zero-length write is refused.

use crate::{Irqs, pins};
use cnt::cnt;
use core::cell::Cell;
use embassy_futures::select::{Either, select};
use embassy_stm32::i2c::{self, Config, I2c, Master};
use embassy_stm32::mode::Async;
use embassy_stm32::pac::{self, gpio::vals};
use embassy_stm32::time::Hertz;
use embassy_stm32::{Peri, peripherals};
use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use embedded_hal::i2c::Operation;
use portwright_api::Orientation;
use portwright_board::i2c::{self as rules, Bus, Failure, Fault, Lines, OpShape};

/// One call's data in or out: the write bytes of all its operations, the bytes read.
pub const WRITE_BUF: usize = rules::WRITE_LEN_MAX;
pub const READ_BUF: usize = rules::READ_LEN_MAX;

/// An operation of a request: `Write(n)` takes the next `n` bytes of the request's data.
pub type Op = OpShape;

pub struct Request {
    pub bus: Bus,
    pub req: Req,
}

#[allow(clippy::large_enum_variant)] // one request is in flight at a time, in a static signal
pub enum Req {
    /// Controller on at `freq_hz`, `stretch_ms`, the plug bus's orientation `o` (ignored for the header).
    On {
        freq_hz: u32,
        stretch_ms: u32,
        o: Orientation,
    },
    /// Controller off, the pins analog (the shifter off for the plug bus).
    Off,
    Transfer(Xfer),
    Scan,
    Lines,
    Wiggle(u8),
}

pub struct Xfer {
    pub addr: u8,
    pub ops: [Op; rules::OPS_MAX],
    pub n_ops: u8,
    pub data: [u8; WRITE_BUF],
    pub delay_after_ms: u32,
}

#[allow(clippy::large_enum_variant)] // as Req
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
}

static REQUEST: Signal<CriticalSectionRawMutex, Request> = Signal::new();
static REPLY: Signal<CriticalSectionRawMutex, Reply> = Signal::new();
/// One call at a time: the handlers share the two signals.
static CALL: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());
/// The setting each bus runs with (for `configure`'s reply and the next `On` without one), 0 Hz for off.
static RUNNING: BlockingMutex<CriticalSectionRawMutex, Cell<[Setting; 2]>> =
    BlockingMutex::new(Cell::new([None, None]));

/// Hands `req` to the task and waits for its reply.
pub async fn call(bus: Bus, req: Req) -> Reply {
    let _one = CALL.lock().await;
    REPLY.reset();
    REQUEST.signal(Request { bus, req });
    REPLY.wait().await
}

/// `(freq_hz, stretch_ms, orientation)`.
type Setting = Option<(u32, u32, Orientation)>;

/// What the bus runs with now: `(freq_hz, stretch_ms, orientation)`, `None` when off.
pub fn running(bus: Bus) -> Setting {
    RUNNING.lock(|r| r.get()[bus as usize])
}

fn set_running(bus: Bus, v: Setting) {
    RUNNING.lock(|r| {
        let mut a = r.get();
        a[bus as usize] = v;
        r.set(a);
    });
}

pub fn spawn(spawner: embassy_executor::Spawner, r: crate::I2cResources) {
    spawner.spawn(defmt::unwrap!(i2c_task(r)));
}

type Driver = I2c<'static, Async, Master>;

/// The DMA channels of both controllers: the async driver unwraps them, so one made without DMA panics on its first
/// transfer.
struct Dma {
    i2c1_tx: Peri<'static, peripherals::DMA2_CH2>,
    i2c1_rx: Peri<'static, peripherals::DMA2_CH3>,
    i2c3_tx: Peri<'static, peripherals::DMA2_CH4>,
    i2c3_rx: Peri<'static, peripherals::DMA2_CH5>,
}

/// A bus's controller while it is on.
struct On {
    i2c: Driver,
    o: Orientation,
    freq_hz: u32,
    stretch_ms: u32,
}

#[embassy_executor::task]
async fn i2c_task(r: crate::I2cResources) {
    let mut i2c1 = r.i2c1;
    let mut i2c3 = r.i2c3;
    let mut dma = Dma {
        i2c1_tx: r.i2c1_tx_dma,
        i2c1_rx: r.i2c1_rx_dma,
        i2c3_tx: r.i2c3_tx_dma,
        i2c3_rx: r.i2c3_rx_dma,
    };
    let mut plug: Option<On> = None;
    let mut header: Option<On> = None;
    loop {
        let Request { bus, req } = REQUEST.wait().await;
        let slot = match bus {
            Bus::Plug => &mut plug,
            Bus::Header => &mut header,
        };
        let reply = match req {
            Req::Off => {
                *slot = None;
                off(bus);
                set_running(bus, None);
                Reply::Done
            }
            Req::On {
                freq_hz,
                stretch_ms,
                o,
            } => {
                // a running controller is reset first: the new setting starts from analog pins
                *slot = None;
                off(bus);
                let drv = match bus {
                    Bus::Plug => open_plug(&mut i2c1, &mut dma, o, freq_hz, stretch_ms),
                    Bus::Header => open_header(&mut i2c3, &mut dma, freq_hz, stretch_ms),
                };
                *slot = Some(On {
                    i2c: drv,
                    o,
                    freq_hz,
                    stretch_ms,
                });
                set_running(bus, Some((freq_hz, stretch_ms, o)));
                Reply::Done
            }
            Req::Lines => Reply::Lines(read_lines(
                bus,
                slot.as_ref().map_or(Orientation::Normal, |s| s.o),
            )),
            Req::Wiggle(n) => match slot.take() {
                None => Reply::Failed(Failure::Bus),
                Some(on) => {
                    let (freq_hz, stretch_ms, o) = (on.freq_hz, on.stretch_ms, on.o);
                    drop(on);
                    let after = wiggle(bus, o, n);
                    let drv = match bus {
                        Bus::Plug => open_plug(&mut i2c1, &mut dma, o, freq_hz, stretch_ms),
                        Bus::Header => open_header(&mut i2c3, &mut dma, freq_hz, stretch_ms),
                    };
                    *slot = Some(On {
                        i2c: drv,
                        o,
                        freq_hz,
                        stretch_ms,
                    });
                    Reply::Lines(after)
                }
            },
            Req::Scan => match slot.as_mut() {
                None => Reply::Failed(Failure::Bus),
                Some(on) => scan(bus, on).await,
            },
            Req::Transfer(x) => match slot.as_mut() {
                None => Reply::Failed(Failure::Bus),
                Some(on) => transfer(bus, on, &x).await,
            },
        };
        REPLY.signal(reply);
    }
}

fn config(freq_hz: u32, stretch_ms: u32) -> Config {
    let mut c = Config::default();
    c.frequency = Hertz(freq_hz);
    c.timeout = Duration::from_millis(stretch_ms as u64);
    c
}

fn open_plug(
    i2c1: &mut Peri<'static, peripherals::I2C1>,
    dma: &mut Dma,
    o: Orientation,
    freq_hz: u32,
    stretch_ms: u32,
) -> Driver {
    let p = rules::plug_pins(o);
    // the shifter on: PA0 / PA1 floating inputs first, then SBU_OE high (like the plug UART's `shifter`)
    critical_section::with(|_| {
        for a in [p.scl_direct, p.sda_direct] {
            let pin = a.pin as usize;
            pac::GPIOA
                .pupdr()
                .modify(|w| w.set_pupdr(pin, vals::Pupdr::Floating));
            pac::GPIOA
                .moder()
                .modify(|w| w.set_moder(pin, vals::Moder::Input));
        }
        pac::GPIOB
            .bsrr()
            .write(|w| w.set_bs(portwright_board::sbu::SBU_OE.pin as usize, true));
    });
    let c = config(freq_hz, stretch_ms);
    // SAFETY: `clone_unchecked` of the controller: the task drops the old driver before it makes a new one. The pins are SBU1_VT / SBU2_VT, shared with the SWD host and the plug UART through the claim table:
    // the handler took `Holder::SbuI2c` before the first `On`, nobody else touches them until `Off` made them
    // analog again.
    unsafe {
        if o == Orientation::Swapped {
            I2c::new(
                i2c1.clone_unchecked(),
                peripherals::PB6::steal(),
                peripherals::PB7::steal(),
                dma.i2c1_tx.clone_unchecked(),
                dma.i2c1_rx.clone_unchecked(),
                Irqs,
                c,
            )
        } else {
            I2c::new(
                i2c1.clone_unchecked(),
                peripherals::PB8::steal(),
                peripherals::PB9::steal(),
                dma.i2c1_tx.clone_unchecked(),
                dma.i2c1_rx.clone_unchecked(),
                Irqs,
                c,
            )
        }
    }
}

fn open_header(
    i2c3: &mut Peri<'static, peripherals::I2C3>,
    dma: &mut Dma,
    freq_hz: u32,
    stretch_ms: u32,
) -> Driver {
    // SAFETY: `clone_unchecked` as above. IO7 / IO8: `uart[1]` stopped and gave them up (`pins::header_take_i2c`), `Holder::HeaderI2c` holds them.
    unsafe {
        I2c::new(
            i2c3.clone_unchecked(),
            peripherals::PB3::steal(),
            peripherals::PB4::steal(),
            dma.i2c3_tx.clone_unchecked(),
            dma.i2c3_rx.clone_unchecked(),
            Irqs,
            config(freq_hz, stretch_ms),
        )
    }
}

/// The pins of `bus` analog; the plug bus's shifter off and PA0 / PA1 analog.
fn off(bus: Bus) {
    critical_section::with(|_| match bus {
        Bus::Plug => {
            pac::GPIOB
                .bsrr()
                .write(|w| w.set_br(portwright_board::sbu::SBU_OE.pin as usize, true));
            for pb in [6usize, 7, 8, 9] {
                pac::GPIOB
                    .moder()
                    .modify(|w| w.set_moder(pb, vals::Moder::Analog));
                pac::GPIOB
                    .pupdr()
                    .modify(|w| w.set_pupdr(pb, vals::Pupdr::Floating));
            }
            for pa in [0usize, 1] {
                pac::GPIOA
                    .moder()
                    .modify(|w| w.set_moder(pa, vals::Moder::Analog));
                pac::GPIOA
                    .pupdr()
                    .modify(|w| w.set_pupdr(pa, vals::Pupdr::Floating));
            }
        }
        Bus::Header => {
            for pb in [3usize, 4] {
                pac::GPIOB
                    .moder()
                    .modify(|w| w.set_moder(pb, vals::Moder::Analog));
                pac::GPIOB
                    .pupdr()
                    .modify(|w| w.set_pupdr(pb, vals::Pupdr::Floating));
            }
        }
    });
}

fn pins_of(bus: Bus, o: Orientation) -> (usize, usize) {
    match bus {
        Bus::Plug => {
            let p = rules::plug_pins(o);
            (p.scl.pin as usize, p.sda.pin as usize)
        }
        Bus::Header => (
            rules::HEADER_SCL.pin as usize,
            rules::HEADER_SDA.pin as usize,
        ),
    }
}

fn read_lines(bus: Bus, o: Orientation) -> Lines {
    let (scl, sda) = pins_of(bus, o);
    let idr = pac::GPIOB.idr().read();
    Lines {
        scl: idr.idr(scl) == vals::Idr::High,
        sda: idr.idr(sda) == vals::Idr::High,
    }
}

/// SCL pulses as open-drain output with the controller off, then a stop: frees a slave that holds SDA low.
fn wiggle(bus: Bus, o: Orientation, n: u8) -> Lines {
    let (scl, sda) = pins_of(bus, o);
    let n = n.min(rules::WIGGLE_MAX);
    let half = Duration::from_micros(rules::WIGGLE_HALF_PERIOD_US as u64);
    critical_section::with(|_| {
        pac::GPIOB
            .otyper()
            .modify(|w| w.set_ot(scl, vals::Ot::OpenDrain));
        pac::GPIOB
            .moder()
            .modify(|w| w.set_moder(scl, vals::Moder::Output));
        for _ in 0..n {
            pac::GPIOB.bsrr().write(|w| w.set_br(scl, true));
            spin(half);
            pac::GPIOB.bsrr().write(|w| w.set_bs(scl, true));
            spin(half);
        }
        // a stop condition: SDA low then high while SCL is high
        pac::GPIOB
            .otyper()
            .modify(|w| w.set_ot(sda, vals::Ot::OpenDrain));
        pac::GPIOB.bsrr().write(|w| w.set_br(sda, true));
        pac::GPIOB
            .moder()
            .modify(|w| w.set_moder(sda, vals::Moder::Output));
        spin(half);
        pac::GPIOB.bsrr().write(|w| w.set_bs(sda, true));
        spin(half);
    });
    let after = read_lines(bus, o);
    cnt!(i2c_wiggles: u32);
    after
}

fn spin(d: Duration) {
    let end = Instant::now() + d;
    while Instant::now() < end {}
}

fn fault(e: i2c::Error) -> Fault {
    match e {
        i2c::Error::Nack => Fault::Nack,
        i2c::Error::Arbitration => Fault::Arbitration,
        i2c::Error::Bus => Fault::Bus,
        i2c::Error::Timeout => Fault::Timeout,
        i2c::Error::Crc => Fault::Crc,
        i2c::Error::Overrun => Fault::Overrun,
        // refused before the controller by `check_ops`
        i2c::Error::ZeroLengthTransfer => Fault::Bus,
    }
}

fn failed(bus: Bus, on: &On, e: i2c::Error, op: u8) -> Reply {
    let f = rules::classify(fault(e), op, read_lines(bus, on.o));
    count(&f);
    Reply::Failed(f)
}

fn count(f: &Failure) {
    match f {
        Failure::Nack { .. } => {
            cnt!(i2c_nacks: u32);
        }
        Failure::Arbitration => {
            cnt!(i2c_arbitration_lost: u32, warn);
        }
        Failure::Bus => {
            cnt!(i2c_bus_errors: u32, warn);
        }
        Failure::ClockStretch => {
            cnt!(i2c_clock_stretch: u32, warn);
        }
        Failure::BusStuck { .. } => {
            cnt!(i2c_bus_stuck: u32, warn);
        }
        Failure::Timeout => {
            cnt!(i2c_timeouts: u32, warn);
        }
        Failure::NoPower => {
            cnt!(i2c_no_power: u32);
        }
    }
}

fn us() -> u32 {
    Instant::now().as_micros() as u32
}

async fn transfer(bus: Bus, on: &mut On, x: &Xfer) -> Reply {
    if let Some(stuck) = rules::stuck(read_lines(bus, on.o)) {
        count(&stuck);
        return Reply::Failed(stuck);
    }
    let mut data = [0u8; READ_BUF];
    let ops = &x.ops[..x.n_ops as usize];
    let mut reads = 0usize;
    let result = {
        // the operations as embedded-hal's, writes cut from the request's data, reads from the reply's buffer
        let mut wr = &x.data[..];
        let mut rd = &mut data[..];
        let mut hal: [Operation<'_>; rules::OPS_MAX] =
            core::array::from_fn(|_| Operation::Write(&[]));
        for (slot, op) in hal.iter_mut().zip(ops) {
            *slot = match *op {
                Op::Write(n) => {
                    let (a, rest) = wr.split_at(n.min(wr.len()));
                    wr = rest;
                    Operation::Write(a)
                }
                Op::Read(n) => {
                    reads += n;
                    let (a, rest) = core::mem::take(&mut rd).split_at_mut(n.min(READ_BUF));
                    rd = rest;
                    Operation::Read(a)
                }
            };
        }
        let start_us = us();
        let r = on.i2c.transaction(x.addr, &mut hal[..ops.len()]).await;
        (r, start_us)
    };
    let (result, start_us) = result;
    let end_us = us();
    if let Err(e) = result {
        return failed(bus, on, e, 0);
    }
    if x.delay_after_ms > 0 {
        Timer::after(Duration::from_millis(x.delay_after_ms as u64)).await;
    }
    if reads > 0 {
        Reply::Read {
            start_us,
            end_us,
            len: reads as u16,
            data,
        }
    } else {
        Reply::Time { start_us, end_us }
    }
}

/// A one-byte read at every address of [rules::SCAN_RANGE]: a device that acknowledges is there (a zero-length write
/// is not possible on this controller). The found addresses go into a 128-bit mask.
async fn scan(bus: Bus, on: &mut On) -> Reply {
    if let Some(stuck) = rules::stuck(read_lines(bus, on.o)) {
        count(&stuck);
        return Reply::Failed(stuck);
    }
    let mut found = [0u8; 16];
    let mut b = [0u8; 1];
    for addr in rules::SCAN_RANGE.0..=rules::SCAN_RANGE.1 {
        match select(
            on.i2c.read(addr, &mut b),
            Timer::after(Duration::from_millis(50)),
        )
        .await
        {
            Either::First(Ok(())) => found[addr as usize / 8] |= 1 << (addr % 8),
            Either::First(Err(i2c::Error::Nack)) => {}
            Either::First(Err(e)) => {
                let f = rules::classify(fault(e), 0, read_lines(bus, on.o));
                count(&f);
                return Reply::Failed(f);
            }
            Either::Second(()) => {
                cnt!(i2c_scan_timeouts: u32, warn);
                return Reply::Failed(Failure::Timeout);
            }
        }
    }
    Reply::Scan { found }
}

/// Takes the pins for `bus` (the plug bus: the SBU lines from every other function; the header: from `uart[1]`,
/// which stops first). `Err` names the holder.
pub async fn take(bus: Bus) -> Result<(), portwright_board::pins::Holder> {
    match bus {
        Bus::Plug => pins::claim(portwright_board::pins::Holder::SbuI2c),
        Bus::Header => {
            if pins::holds(Bus::Header.holder()) {
                return Ok(());
            }
            // the UART stops first: its halves are dropped, the pins analog, only then the claim moves
            crate::uart::suspend().await;
            match pins::header_take_i2c() {
                Ok(()) => Ok(()),
                Err(by) => {
                    crate::uart::resume();
                    Err(by)
                }
            }
        }
    }
}

/// Ends `bus`: the controller off, the pins given back (the header ones to `uart[1]`, which starts again).
pub async fn release(bus: Bus) {
    if running(bus).is_some() {
        let _ = call(bus, Req::Off).await;
    }
    match bus {
        Bus::Plug => pins::release(portwright_board::pins::Holder::SbuI2c),
        Bus::Header => {
            if pins::header_give_back() {
                crate::uart::resume();
            }
        }
    }
}
