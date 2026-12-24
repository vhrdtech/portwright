//! Pin claims and register dumps as in the release, but no pin is ever written: rev B's rules do not fit rev A's nets.

use core::cell::{Cell, RefCell};

use embassy_stm32::pac;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use portwright_api::{Cause, GpioPort, HeaderFunction, McuPin, PinState, PortRegs, SbuFunction};
use portwright_board::pins::{self as rules, Change, Claims, Denied, Holder, PORTS, Port};
use portwright_board::{header, sbu};

static CLAIMS: Mutex<CriticalSectionRawMutex, RefCell<Claims>> =
    Mutex::new(RefCell::new(Claims::new()));
static BOOT: Mutex<CriticalSectionRawMutex, Cell<Option<[PortRegs; 6]>>> =
    Mutex::new(Cell::new(None));

/// GPIOA to GPIOF in RCC_IOPENR.
const ALL_PORTS: u32 = 0x3F;

fn read_port(port: GpioPort) -> PortRegs {
    let r = match port {
        GpioPort::A => pac::GPIOA,
        GpioPort::B => pac::GPIOB,
        GpioPort::C => pac::GPIOC,
        GpioPort::D => pac::GPIOD,
        GpioPort::E => pac::GPIOE,
        GpioPort::F => pac::GPIOF,
    };
    PortRegs {
        port,
        moder: r.moder().read().0,
        otyper: r.otyper().read().0,
        ospeedr: r.ospeedr().read().0,
        pupdr: r.pupdr().read().0,
        idr: r.idr().read().0,
        odr: r.odr().read().0,
        afrl: r.afr(0).read().0,
        afrh: r.afr(1).read().0,
    }
}

pub fn dump() -> [PortRegs; 6] {
    PORTS.map(read_port)
}

pub fn capture_boot() {
    let rcc = pac::RCC;
    let was = rcc.gpioenr().read();
    rcc.gpioenr().modify(|w| w.0 |= ALL_PORTS);
    // the clock reaches the port two AHB cycles after the enable
    let _ = rcc.gpioenr().read();
    let ports = dump();
    rcc.gpioenr().write_value(was);
    BOOT.lock(|b| b.set(Some(ports)));
}

pub fn boot() -> Option<[PortRegs; 6]> {
    BOOT.lock(Cell::get)
}

pub fn rule_port(port: GpioPort) -> Port {
    let r = read_port(port);
    Port {
        moder: r.moder,
        otyper: r.otyper,
        ospeedr: r.ospeedr,
        pupdr: r.pupdr,
        odr: r.odr,
        afrl: r.afrl,
        afrh: r.afrh,
    }
}

pub fn get(p: McuPin) -> Result<PinState, Denied> {
    if p.pin > 15 || !rules::bonded(p) {
        return Err(Denied::Invalid {
            arg: 0,
            reason: Cause::NotAPin,
        });
    }
    let port = rule_port(p.port);
    Ok(PinState {
        moder: port.mode(p.pin),
        open_drain: port.open_drain(p.pin),
        speed: port.speed(p.pin),
        pull: port.pull(p.pin),
        af: port.af(p.pin),
        input: read_port(p.port).idr >> p.pin & 1 != 0,
        output: port.output(p.pin),
    })
}

const NO_WRITES: Denied = Denied::Refused(Cause::ExpanderBus);

pub fn set(_p: McuPin, _change: Change) -> Result<PinState, Denied> {
    Err(NO_WRITES)
}

pub fn set_held(_p: McuPin, _change: Change, _holder: Holder) -> Result<PinState, Denied> {
    Err(NO_WRITES)
}

pub fn set_speed(_p: McuPin, _speed: u8, _holder: Holder) -> Result<PinState, Denied> {
    Err(NO_WRITES)
}

/// Only the loopback serial port gets lines, on paper.
pub fn claim(holder: Holder) -> Result<(), Denied> {
    if holder != Holder::SbuUart {
        return Err(NO_WRITES);
    }
    CLAIMS
        .lock(|c| c.borrow_mut().claim(holder))
        .map_err(Denied::InUse)
}

pub fn release(holder: Holder) {
    CLAIMS.lock(|c| c.borrow_mut().release(holder));
}

pub async fn header_take(holder: Holder) -> Result<(), Holder> {
    Err(holder)
}

pub fn header_function() -> HeaderFunction {
    CLAIMS.lock(|c| header::function(&c.borrow()))
}

pub fn sbu_function() -> SbuFunction {
    CLAIMS.lock(|c| sbu::function(&c.borrow(), crate::sbu_uart::owner()))
}

pub fn holds(holder: Holder) -> bool {
    CLAIMS.lock(|c| c.borrow().holds_any(holder))
}

pub fn holder_of(p: McuPin) -> Option<Holder> {
    CLAIMS.lock(|c| c.borrow().holder(p))
}

pub fn sbu_holder() -> Option<Holder> {
    CLAIMS.lock(|c| sbu::holder(&c.borrow()))
}

/// Never: PB10 is the hub's SCL on rev A.
pub fn sense_sbu() -> Result<(), Holder> {
    Err(Holder::SbuUart)
}

/// PB1 is analog from the start.
pub fn sense_h0() -> Result<(), Holder> {
    Ok(())
}
