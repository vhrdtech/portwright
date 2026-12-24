//! MCU pins for the `debug` level (API-18): the GPIO registers as the reset left them ([capture_boot]), the pin
//! claim table ([CLAIMS], `portwright_board::pins::Claims`) and the pin changes a host asks for ([set]), checked by
//! `portwright_board::pins::check` (refused pins, pins a running function holds, pin states that fight the board).
//!
//! The writes go to the GPIO registers directly, in one critical section with the check (the claim table's lock): the pins `debug` may
//! change are the ones no driver holds, and embassy's own GPIO writes take a critical section too, so a
//! read-modify-write here never races one of them.

use core::cell::{Cell, RefCell};
use portwright_api::Cause;

use embassy_stm32::pac;
use embassy_stm32::pac::gpio::Gpio;
#[cfg(feature = "adc-api")]
use embassy_stm32::pac::gpio::vals;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use portwright_api::{GpioPort, McuPin, PinState, PortRegs};
use portwright_board::pins::{
    self as rules, Change, Claims, Denied, Holder, PORTS, PinWrite, Port, Ports,
};
use portwright_board::{header, sbu};

/// Who holds which pin now: what runs from boot, and an SWD session or a UCPD role while it runs.
static CLAIMS: Mutex<CriticalSectionRawMutex, RefCell<Claims>> =
    Mutex::new(RefCell::new(Claims::boot()));

/// GPIOA..F as [capture_boot] found them.
static BOOT: Mutex<CriticalSectionRawMutex, Cell<Option<[PortRegs; 6]>>> =
    Mutex::new(Cell::new(None));

const fn regs(port: GpioPort) -> Gpio {
    match port {
        GpioPort::A => pac::GPIOA,
        GpioPort::B => pac::GPIOB,
        GpioPort::C => pac::GPIOC,
        GpioPort::D => pac::GPIOD,
        GpioPort::E => pac::GPIOE,
        GpioPort::F => pac::GPIOF,
    }
}

fn read_port(port: GpioPort) -> PortRegs {
    let r = regs(port);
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

/// GPIOA..F registers now. The GPIO clocks are on from `embassy_stm32::init` on (all six ports).
pub fn dump() -> [PortRegs; 6] {
    PORTS.map(read_port)
}

/// Reads GPIOA..F before anything sets a pin up (verify_b153a SYS-1): first thing in `main`. Turns the port clocks
/// on for the read (GPIOENR bit 4, GPIOE, has no field in the PAC) and back to what they were.
pub fn capture_boot() {
    let rcc = pac::RCC;
    let was = rcc.gpioenr().read().0;
    rcc.gpioenr().modify(|w| w.0 |= 0x3F);
    // the clock reaches the port two AHB cycles after the enable (RM0444 §5.2.17): the read back covers them
    let _ = rcc.gpioenr().read();
    let ports = dump();
    rcc.gpioenr().write(|w| w.0 = was);
    BOOT.lock(|b| b.set(Some(ports)));
}

/// GPIOA..F as the reset left them, `None` before [capture_boot] ran.
pub fn boot() -> Option<[PortRegs; 6]> {
    BOOT.lock(|b| b.get())
}

fn rule_ports(dump: &[PortRegs; 6]) -> Ports {
    dump.map(|r| Port {
        moder: r.moder,
        otyper: r.otyper,
        ospeedr: r.ospeedr,
        pupdr: r.pupdr,
        odr: r.odr,
        afrl: r.afrl,
        afrh: r.afrh,
    })
}

fn pin_state(r: &PortRegs, pin: u8) -> PinState {
    let two = 2 * pin as u32;
    let afr = if pin < 8 { r.afrl } else { r.afrh };
    PinState {
        moder: ((r.moder >> two) & 3) as u8,
        open_drain: (r.otyper >> pin) & 1 != 0,
        speed: ((r.ospeedr >> two) & 3) as u8,
        pull: ((r.pupdr >> two) & 3) as u8,
        af: ((afr >> (4 * (pin as u32 % 8))) & 0xF) as u8,
        input: (r.idr >> pin) & 1 != 0,
        output: (r.odr >> pin) & 1 != 0,
    }
}

/// A pin's registers; `InvalidArgument` for one not on the LQFP48.
pub fn get(p: McuPin) -> Result<PinState, Denied> {
    if p.pin > 15 || !rules::bonded(p) {
        return Err(Denied::Invalid {
            arg: 0,
            reason: Cause::NotAPin,
        });
    }
    Ok(pin_state(&read_port(p.port), p.pin))
}

/// Makes `change` on `p` when the rules allow it, and answers the pin's registers after it.
pub fn set(p: McuPin, change: Change) -> Result<PinState, Denied> {
    CLAIMS.lock(|claims| {
        let now = dump();
        let write = rules::check(p, change, &claims.borrow(), &rule_ports(&now))?;
        apply(p, write);
        Ok(pin_state(&read_port(p.port), p.pin))
    })
}

/// Makes `change` on `p`, one of `holder`'s pins, for that function: it takes its pins for a change out of analog
/// mode, and lets go of them once every one of them is analog again (H1 / H2 go back to `uart[1]`, which starts
/// again). Same rules as [set], but the pins `holder` holds are its own. H1 / H2 are taken from `uart[1]` by
/// [header_take] first: here `uart[1]` holding them refuses the change.
pub fn set_held(p: McuPin, change: Change, holder: Holder) -> Result<PinState, Denied> {
    let (result, uart_back) = self::change(|claims| {
        let held_before = holder_holds(claims, holder);
        claims.claim(holder).map_err(Denied::InUse)?;
        let result = rules::check_by(p, change, claims, &rule_ports(&dump()), Some(holder));
        if let Ok(write) = result {
            apply(p, write);
        }
        let mut uart_back = false;
        if portwright_board::gpio::idle(holder, &rule_ports(&dump()))
            || (!held_before && result.is_err())
        {
            uart_back = header::let_go(claims, holder);
        }
        Ok((
            result.map(|_| pin_state(&read_port(p.port), p.pin)),
            uart_back,
        ))
    })?;
    if uart_back {
        crate::uart::resume();
    }
    result
}

/// Sets `p`'s drive strength (OSPEEDR 0..=3) for `holder`: refused while another function holds the pin.
pub fn set_speed(p: McuPin, speed: u8, holder: Holder) -> Result<PinState, Denied> {
    CLAIMS.lock(|claims| {
        if let Some(other) = claims.borrow().holder(p)
            && other != holder
        {
            return Err(Denied::InUse(other));
        }
        let pin = p.pin as u32 & 15;
        regs(p.port)
            .ospeedr()
            .modify(|w| w.0 = (w.0 & !(3 << (2 * pin))) | ((speed as u32 & 3) << (2 * pin)));
        Ok(pin_state(&read_port(p.port), p.pin))
    })
}

/// A port's registers in the form of the board rules.
pub fn rule_port(port: GpioPort) -> Port {
    rule_ports(&dump())[rules::port_index(port)]
}

fn holder_holds(claims: &Claims, holder: Holder) -> bool {
    portwright_board::pins::holder_pins(holder)
        .first()
        .is_some_and(|p| claims.holder(*p) == Some(holder))
}

/// Writes `p` for the function that holds it, which knows its own rules: the SBU path (`src/sbu_path.rs`).
pub fn write(p: McuPin, write: PinWrite) {
    CLAIMS.lock(|_| apply(p, write));
}

/// Writes a checked change to `p`'s registers, inside the claim table's lock.
fn apply(p: McuPin, write: PinWrite) {
    let r = regs(p.port);
    let pin = p.pin as usize;
    if !matches!(write.mode, rules::MODE_INPUT | rules::MODE_OUTPUT) {
        crate::pin_events::leave(p);
    }
    {
        // in the order of PinWrite's doc: ODR, OTYPER, PUPDR, AFR, MODER
        if let Some(high) = write.output {
            r.bsrr().write(|w| {
                if high {
                    w.set_bs(pin, true)
                } else {
                    w.set_br(pin, true)
                }
            });
        }
        r.otyper()
            .modify(|w| w.0 = (w.0 & !(1 << pin)) | ((write.open_drain as u32) << pin));
        r.pupdr()
            .modify(|w| w.0 = (w.0 & !(3 << (2 * pin))) | ((write.pull as u32 & 3) << (2 * pin)));
        if let Some(af) = write.af {
            let shift = 4 * (pin % 8);
            r.afr(pin / 8)
                .modify(|w| w.0 = (w.0 & !(0xF << shift)) | ((af as u32 & 0xF) << shift));
        }
        r.moder()
            .modify(|w| w.0 = (w.0 & !(3 << (2 * pin))) | ((write.mode as u32 & 3) << (2 * pin)));
    }
}

/// `holder` takes its pins, or names the function that holds one of them.
pub fn claim(holder: Holder) -> Result<(), Denied> {
    change(|c| c.claim(holder)).map_err(Denied::InUse)
}

/// `holder` lets go of its pins.
pub fn release(holder: Holder) {
    change(|c| c.release(holder))
}

/// Changes the claim table with `f`; a change of who holds SBU or H1 / H2 is a change of `sbu.function` or
/// `header.io_function` for its observers.
fn change<R>(f: impl FnOnce(&mut Claims) -> R) -> R {
    let (r, sbu_changed, header_changed) = CLAIMS.lock(|c| {
        let mut c = c.borrow_mut();
        let owner = crate::sbu_uart::owner();
        let before = (sbu::function(&c, owner), header::function(&c));
        let r = f(&mut c);
        (
            r,
            sbu::function(&c, owner) != before.0,
            header::function(&c) != before.1,
        )
    });
    if sbu_changed {
        crate::ww::OBSERVE.mark_changed_sbu_function();
    }
    if header_changed {
        crate::ww::OBSERVE.mark_changed_header_io_function();
    }
    r
}

/// `holder`, `i2c[1]` or the GPIO bank, takes H1 / H2: `uart[1]` stops first when it has them, and starts again
/// when the take fails. `Err` names who holds them now; a function other than `uart[1]` keeps them.
pub async fn header_take(holder: Holder) -> Result<(), Holder> {
    match CLAIMS.lock(|c| c.borrow().holder(header::H1)) {
        Some(h) if h == holder => return Ok(()),
        Some(Holder::HeaderUart) | None => {}
        Some(other) => {
            cnt::cnt!(header_take_in_use: u32);
            return Err(other);
        }
    }
    // the UART stops first: its halves are dropped, the pins analog, only then the claim moves
    crate::uart::suspend().await;
    match change(|c| header::take(c, holder)) {
        Ok(t) => {
            if t == header::Taken::AlreadyHeld {
                cnt::cnt!(header_take_already_held: u32);
            }
            Ok(())
        }
        Err(by) => {
            cnt::cnt!(header_take_refused: u32, warn);
            crate::uart::resume();
            Err(by)
        }
    }
}

/// `i2c[1]` or the GPIO bank lets go: H1 / H2 are `uart[1]`'s again, and it starts. `false` when neither held them
/// (counted).
pub fn header_give_back() -> bool {
    let ok = change(header::give_back);
    if ok {
        crate::uart::resume();
    } else {
        cnt::cnt!(header_give_back_unheld: u32, warn);
    }
    ok
}

/// Who has H1 / H2 (`header.io_function`).
pub fn header_function() -> portwright_api::HeaderFunction {
    CLAIMS.lock(|c| header::function(&c.borrow()))
}

/// Who has the plug SBU lines (`sbu.function`).
pub fn sbu_function() -> portwright_api::SbuFunction {
    CLAIMS.lock(|c| sbu::function(&c.borrow(), crate::sbu_uart::owner()))
}

/// Nobody holds SBU. Every function on it stopped before (`sbu_path::release_all`).
pub fn release_sbu() {
    change(sbu::release);
}

/// Whether `holder` holds its pins now.
pub fn holds(holder: Holder) -> bool {
    CLAIMS.lock(|c| holder_holds(&c.borrow(), holder))
}

/// The function that drives UCPD2 by itself (`portwright_board::ucpd::ucpd2_driver`).
pub fn ucpd2_driver() -> Option<Holder> {
    CLAIMS.lock(|c| portwright_board::ucpd::ucpd2_driver(&c.borrow()))
}

/// The role bits UCPD2 has by itself (`portwright_board::ucpd::plug_cr`).
pub fn plug_cr(gives_vbus: bool) -> Option<u32> {
    CLAIMS.lock(|c| portwright_board::ucpd::plug_cr(&c.borrow(), gives_vbus))
}

/// The function that holds `p`.
pub fn holder_of(p: McuPin) -> Option<Holder> {
    CLAIMS.lock(|c| c.borrow().holder(p))
}

/// The function that has the plug SBU lines.
pub fn sbu_holder() -> Option<Holder> {
    CLAIMS.lock(|c| sbu::holder(&c.borrow()))
}

/// Makes the pins that sense SBU1 and SBU2 analog for `adc.read`; `Err` names the function that has the lines. Only
/// `adc-api` calls it, as [sense_h0].
#[cfg(feature = "adc-api")]
pub fn sense_sbu() -> Result<(), Holder> {
    CLAIMS.lock(|c| {
        if let Some(by) = sbu::holder(&c.borrow()) {
            return Err(by);
        }
        sense(&sbu::SENSE_PINS);
        Ok(())
    })
}

#[cfg(feature = "adc-api")]
const H0: McuPin = rules::holder_pins(Holder::HeaderGpioH0)[0];

/// Makes H0 analog for `adc.read`; `Err` names the function that has the pin.
#[cfg(feature = "adc-api")]
pub fn sense_h0() -> Result<(), Holder> {
    CLAIMS.lock(|c| {
        if let Some(by) = c.borrow().holder(H0) {
            return Err(by);
        }
        sense(&[H0]);
        Ok(())
    })
}

/// Analog mode without a pull: free pins are in it already, unless the `debug` level changed them. Inside the claim
/// table's lock.
#[cfg(feature = "adc-api")]
fn sense(pins: &[McuPin]) {
    for p in pins {
        let pin = p.pin as usize & 15;
        regs(p.port)
            .pupdr()
            .modify(|w| w.set_pupdr(pin, vals::Pupdr::Floating));
        regs(p.port)
            .moder()
            .modify(|w| w.set_moder(pin, vals::Moder::Analog));
    }
}

/// Puts `pins` in analog mode (a UCPD role's CC pins: the CC PHY takes them over).
pub fn set_analog(pins: &[McuPin]) {
    CLAIMS.lock(|_| {
        for p in pins {
            regs(p.port)
                .moder()
                .modify(|w| w.0 |= 3 << (2 * (p.pin as u32 & 15)));
        }
    })
}
