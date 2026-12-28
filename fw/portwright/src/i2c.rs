//! `i2c[0]` (plug SBU, I2C2, or I2C1 for a swapped cable) and `i2c[1]` (header H1 / H2, I2C3) as masters (API-16). One
//! task owns the controllers: the handlers (`ww/i2c.rs`) never wait on a bus, they hand a [Request] over and wait for
//! its [Reply].
//! The claim table decides who has the pins: the handler takes them (`Holder::SbuI2c` / `Holder::HeaderI2c`) before
//! the first request, [Req::Off] gives them back with the pins analog again. The plug bus runs on the open-drain way of
//! the SBU path (`src/sbu_path.rs`, FW-97).
//!
//! The controllers run async with DMA. embassy limits, see FEATURES.md API-16: a NACK
//! does not say its byte, neighbouring operations of one direction are merged, a zero-length write is refused.

use crate::sbu_path::{self, Route, Source};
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
use portwright_api::{Cause, Orientation};
use portwright_board::i2c::{self as rules, Bus, Failure, Fault, Lines, OpShape};
use portwright_board::per_port;
use portwright_board::per_port::PerPort;
use portwright_board::pins::{Denied, Holder};
use wire_weaver::prelude::CommonError;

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
    /// Controller off, the pins analog.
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
    /// The plug bus is not connected: VIO or the I/O expander is off.
    NoPath(CommonError<'static, Cause>),
}

static REQUEST: Signal<CriticalSectionRawMutex, Request> = Signal::new();
static REPLY: Signal<CriticalSectionRawMutex, Reply> = Signal::new();
/// One call at a time: the handlers share the two signals.
static CALL: Mutex<CriticalSectionRawMutex, ()> = Mutex::new(());
/// The setting each bus runs with (for `configure`'s reply and the next `On` without one), 0 Hz for off.
static RUNNING: PerPort<BlockingMutex<CriticalSectionRawMutex, Cell<Setting>>> =
    per_port!(BlockingMutex::new(Cell::new(None)));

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
    RUNNING[bus].lock(Cell::get)
}

fn set_running(bus: Bus, v: Setting) {
    RUNNING[bus].lock(|r| r.set(v));
}

pub fn spawn(spawner: embassy_executor::Spawner, r: crate::I2cResources) {
    spawner.spawn(defmt::unwrap!(i2c_task(r)));
}

type Driver = I2c<'static, Async, Master>;

/// The controllers and their DMA channels: the async driver unwraps the channels, so one made without DMA panics on its
/// first transfer. The plug bus has I2C1 or I2C2, never both.
struct Controllers {
    i2c1: Peri<'static, peripherals::I2C1>,
    i2c2: Peri<'static, peripherals::I2C2>,
    i2c3: Peri<'static, peripherals::I2C3>,
    plug_tx: Peri<'static, peripherals::DMA2_CH2>,
    plug_rx: Peri<'static, peripherals::DMA2_CH3>,
    header_tx: Peri<'static, peripherals::DMA2_CH4>,
    header_rx: Peri<'static, peripherals::DMA2_CH5>,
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
    let mut controllers = Controllers {
        i2c1: r.i2c1,
        i2c2: r.i2c2,
        i2c3: r.i2c3,
        plug_tx: r.plug_tx_dma,
        plug_rx: r.plug_rx_dma,
        header_tx: r.header_tx_dma,
        header_rx: r.header_rx_dma,
    };
    let mut plug: Option<On> = None;
    let mut header: Option<On> = None;
    loop {
        let Request { bus, req } = REQUEST.wait().await;
        let slot = match bus {
            Bus::Plug => &mut plug,
            Bus::Header => &mut header,
        };
        let no_path = match (bus, &req) {
            (Bus::Header, _) | (_, Req::Off | Req::On { .. }) => None,
            (Bus::Plug, _) => sbu_path::check().err(),
        };
        // by reference: a moved transfer would be in the task's future twice
        let reply = match &req {
            _ if let Some(e) = no_path => Reply::NoPath(e),
            Req::Off => {
                *slot = None;
                off(bus);
                set_running(bus, None);
                Reply::Done
            }
            &Req::On {
                freq_hz,
                stretch_ms,
                o,
            } => {
                // a running controller lets go of its pins before the path changes
                *slot = None;
                let connected = match bus {
                    Bus::Plug => connect_plug().await,
                    Bus::Header => Ok(()),
                };
                match connected {
                    Ok(()) => {
                        *slot = Some(On {
                            i2c: controllers.open(bus, o, freq_hz, stretch_ms),
                            o,
                            freq_hz,
                            stretch_ms,
                        });
                        set_running(bus, Some((freq_hz, stretch_ms, o)));
                        Reply::Done
                    }
                    Err(e) => {
                        off(bus);
                        set_running(bus, None);
                        Reply::NoPath(e)
                    }
                }
            }
            Req::Lines => Reply::Lines(read_lines(
                bus,
                slot.as_ref().map_or(Orientation::Normal, |s| s.o),
            )),
            &Req::Wiggle(n) => match slot.take() {
                None => Reply::Failed(Failure::Bus),
                Some(on) => {
                    let (freq_hz, stretch_ms, o) = (on.freq_hz, on.stretch_ms, on.o);
                    drop(on);
                    let after = wiggle(bus, o, n);
                    *slot = Some(On {
                        i2c: controllers.open(bus, o, freq_hz, stretch_ms),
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
                Some(on) => transfer(bus, on, x).await,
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

impl Controllers {
    /// The controller of `bus`, for the plug bus the one whose pins fit `o`. The caller dropped the one before.
    fn open(&mut self, bus: Bus, o: Orientation, freq_hz: u32, stretch_ms: u32) -> Driver {
        let mut c = config(freq_hz, stretch_ms);
        // SAFETY: `clone_unchecked` of the controllers and channels: the task drops the old driver of a bus before it
        // makes a new one, and I2C1 and I2C2 are both the plug bus's. The pins are shared through the claim table, and
        // nobody else touches them until `Off` made them analog again: the handler took `Holder::SbuI2c` for the
        // plug's, and `Holder::HeaderI2c` for H1 / H2, which `uart[1]` gave up (`pins::header_take_i2c`).
        unsafe {
            match (bus, o) {
                (Bus::Plug, Orientation::Swapped) => {
                    hold_high(&mut c);
                    I2c::new(
                        self.i2c1.clone_unchecked(),
                        peripherals::PB6::steal(),
                        peripherals::PB7::steal(),
                        self.plug_tx.clone_unchecked(),
                        self.plug_rx.clone_unchecked(),
                        Irqs,
                        c,
                    )
                }
                (Bus::Plug, _) => {
                    hold_high(&mut c);
                    I2c::new(
                        self.i2c2.clone_unchecked(),
                        peripherals::PB10::steal(),
                        peripherals::PB11::steal(),
                        self.plug_tx.clone_unchecked(),
                        self.plug_rx.clone_unchecked(),
                        Irqs,
                        c,
                    )
                }
                (Bus::Header, _) => I2c::new(
                    self.i2c3.clone_unchecked(),
                    peripherals::PB3::steal(),
                    peripherals::PB4::steal(),
                    self.header_tx.clone_unchecked(),
                    self.header_rx.clone_unchecked(),
                    Irqs,
                    c,
                ),
            }
        }
    }
}

/// Weak pull-ups at the MCU: the controller sees an idle bus while the path is off (VIO went), not noise.
fn hold_high(c: &mut Config) {
    c.scl_pullup = true;
    c.sda_pullup = true;
}

/// The plug bus's way to the MCU, or why there is none.
async fn connect_plug() -> Result<(), CommonError<'static, Cause>> {
    sbu_path::set_route(Holder::SbuI2c, Route::OpenDrain, Source::Output);
    sbu_path::listen();
    sbu_path::ready().await.inspect_err(|_| {
        cnt!(i2c_plug_no_path: u32, warn);
    })
}

/// The pins of `bus` analog, for the plug's with the path off and the claim given back.
fn off(bus: Bus) {
    match bus {
        Bus::Plug => sbu_path::release(Holder::SbuI2c),
        Bus::Header => critical_section::with(|_| {
            for pb in [3usize, 4] {
                pac::GPIOB
                    .moder()
                    .modify(|w| w.set_moder(pb, vals::Moder::Analog));
                pac::GPIOB
                    .pupdr()
                    .modify(|w| w.set_pupdr(pb, vals::Pupdr::Floating));
            }
        }),
    }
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
    if bus == Bus::Plug {
        // behind the translators: the open-drain side reads high below 3.3 V only by the MCU's own pull-ups
        let (sbu1, sbu2) = sbu_path::levels();
        let (scl, sda) = if o == Orientation::Swapped {
            (sbu2, sbu1)
        } else {
            (sbu1, sbu2)
        };
        return Lines { scl, sda };
    }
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
pub async fn take(bus: Bus) -> Result<(), Denied> {
    match bus {
        Bus::Plug => pins::claim(Holder::SbuI2c),
        Bus::Header => pins::header_take(rules::holder(Bus::Header))
            .await
            .map_err(Denied::InUse),
    }
}

/// Ends `bus`: the controller off, the pins given back (the header ones to `uart[1]`, which starts again).
pub async fn release(bus: Bus) {
    if running(bus).is_some() {
        let _ = call(bus, Req::Off).await;
    }
    match bus {
        // the task did, unless the bus never ran
        Bus::Plug => sbu_path::release(Holder::SbuI2c),
        Bus::Header => {
            if pins::holds(rules::holder(Bus::Header)) {
                pins::header_give_back();
            }
        }
    }
}
