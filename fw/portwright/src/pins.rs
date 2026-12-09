//! MCU pins for the `debug` level (API-18): the GPIO registers as the reset left them ([capture_boot]), the pin
//! claim table ([CLAIMS], `portwright_board::pins::Claims`) and the pin changes a host asks for ([set]), checked by
//! `portwright_board::pins::check` (refused pins, pins a running function holds, pin states that fight the board).
//!
//! The writes go to the GPIO registers directly, in one critical section with the check (the claim table's lock): the pins `debug` may
//! change are the ones no driver holds, and embassy's own GPIO writes take a critical section too, so a
//! read-modify-write here never races one of them.

use core::cell::{Cell, RefCell};

use embassy_stm32::pac;
use embassy_stm32::pac::gpio::Gpio;
use embassy_stm32::pac::gpio::vals;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use portwright_api::{GpioPort, McuPin, PinState, PortRegs};
use portwright_board::pins::{
    self as rules, Change, Claims, Denied, Holder, PORTS, PinWrite, Port, Ports,
};
use portwright_board::sbu;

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
            reason: "not a pin of the LQFP48",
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
/// mode, and lets go of them once every one of them is analog again. Same rules as [set], but the pins `holder`
/// holds are its own.
pub fn set_held(p: McuPin, change: Change, holder: Holder) -> Result<PinState, Denied> {
    self::change(|claims| {
        let held_before = holder_holds(claims, holder);
        claims.claim(holder).map_err(Denied::InUse)?;
        let result = rules::check_by(p, change, claims, &rule_ports(&dump()), Some(holder));
        if let Ok(write) = result {
            apply(p, write);
        }
        if portwright_board::gpio::idle(holder, &rule_ports(&dump()))
            || (!held_before && result.is_err())
        {
            claims.release(holder);
        }
        result.map(|_| pin_state(&read_port(p.port), p.pin))
    })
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
    holder
        .pins()
        .first()
        .is_some_and(|p| claims.holder(*p) == Some(holder))
}

/// Writes a checked change to `p`'s registers, inside the claim table's lock.
fn apply(p: McuPin, write: PinWrite) {
    let r = regs(p.port);
    let pin = p.pin as usize;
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
pub fn claim(holder: Holder) -> Result<(), Holder> {
    change(|c| c.claim(holder))
}

/// `holder` lets go of its pins.
pub fn release(holder: Holder) {
    change(|c| c.release(holder))
}

/// Changes the claim table with `f`; a change of who holds SBU is a change of `sbu.function` for its observers.
fn change<R>(f: impl FnOnce(&mut Claims) -> R) -> R {
    let (r, changed) = CLAIMS.lock(|c| {
        let mut c = c.borrow_mut();
        let before = sbu::function(&c);
        let r = f(&mut c);
        (r, sbu::function(&c) != before)
    });
    if changed {
        crate::ww::OBSERVE.mark_changed_sbu_function();
    }
    r
}

/// `i2c[1]` takes IO7 / IO8 from `uart[1]` (stopped by the caller), `Err` names who holds them now. Counts a take
/// that finds them with neither.
pub fn header_take_i2c() -> Result<(), Holder> {
    let r = CLAIMS.lock(|c| portwright_board::header::take_i2c(&mut c.borrow_mut()));
    match r {
        Ok(t) => {
            if t == portwright_board::header::Taken::AlreadyHeld {
                cnt::cnt!(header_take_already_held: u32);
            }
            crate::ww::OBSERVE.mark_changed_header_io_function();
            Ok(())
        }
        Err(by) => {
            cnt::cnt!(header_take_refused: u32, warn);
            Err(by)
        }
    }
}

/// `i2c[1]` lets go: IO7 / IO8 are `uart[1]`'s again. `false` when `i2c[1]` did not hold them (counted).
pub fn header_give_back() -> bool {
    let ok = CLAIMS.lock(|c| portwright_board::header::give_back(&mut c.borrow_mut()));
    if ok {
        crate::ww::OBSERVE.mark_changed_header_io_function();
    } else {
        cnt::cnt!(header_give_back_unheld: u32, warn);
    }
    ok
}

/// Who has IO7 / IO8 (`header.io_function`).
pub fn header_function() -> portwright_api::HeaderFunction {
    CLAIMS.lock(|c| portwright_board::header::function(&c.borrow()))
}

/// Who has the plug SBU lines (`sbu.function`).
pub fn sbu_function() -> portwright_api::SbuFunction {
    CLAIMS.lock(|c| sbu::function(&c.borrow()))
}

/// `sbu.release` once every SBU function stopped (`uart[0]`, the SWD host): the level shifter off, PA0 / PA1 analog,
/// the pull-ups off and SBU back on the MCU (`route_usb` off); then nobody holds SBU.
pub fn release_sbu() {
    critical_section::with(|_| {
        let oe = sbu::SBU_OE.pin as usize;
        pac::GPIOB.bsrr().write(|w| w.set_br(oe, true));
        for p in [sbu::SBU1, sbu::SBU2] {
            let pin = p.pin as usize;
            pac::GPIOA
                .pupdr()
                .modify(|w| w.set_pupdr(pin, vals::Pupdr::Floating));
            pac::GPIOA
                .moder()
                .modify(|w| w.set_moder(pin, vals::Moder::Analog));
        }
        pac::GPIOC
            .bsrr()
            .write(|w| w.set_br(sbu::SBU_PU_EN.pin as usize, true));
        pac::GPIOA.bsrr().write(|w| w.set_br(SBU_TO_USB, true));
    });
    change(sbu::release);
}

/// SBU_TO_USB (U901 S, Plus): high puts the plug SBU lines on hub port 4 (hw_b153a.md §9).
const SBU_TO_USB: usize = 10;

/// `sbu.pullups`: the 3K3 pull-ups to V_SBU (SBU_PU_EN, PC15) on or off; `Err` names the holder of PC15 (an SWD
/// session keeps them off).
pub fn set_sbu_pullups(on: bool) -> Result<(), Holder> {
    CLAIMS.lock(|c| {
        sbu::pullups_free(&c.borrow())?;
        let pin = sbu::SBU_PU_EN.pin as usize;
        pac::GPIOC.bsrr().write(|w| {
            if on {
                w.set_bs(pin, true)
            } else {
                w.set_br(pin, true)
            }
        });
        Ok(())
    })
}

/// Whether the SBU pull-ups are on (PC15's output level).
pub fn sbu_pullups() -> bool {
    pac::GPIOC.odr().read().odr(sbu::SBU_PU_EN.pin as usize) == vals::Odr::High
}

/// `sbu.route_usb` on a Plus board: the plug SBU lines on hub port 4 while nobody else has them, the MCU's SBU pins
/// Hi-Z (they are, with SBU free); off gives them back to the MCU.
pub fn route_sbu_usb(enabled: bool) -> Result<(), Holder> {
    if enabled {
        change(|c| sbu::take(c, Holder::SbuUsb))?;
        pac::GPIOA.bsrr().write(|w| w.set_bs(SBU_TO_USB, true));
    } else if holds(Holder::SbuUsb) {
        pac::GPIOA.bsrr().write(|w| w.set_br(SBU_TO_USB, true));
        release(Holder::SbuUsb);
    }
    Ok(())
}

/// Whether `holder` holds its pins now.
pub fn holds(holder: Holder) -> bool {
    CLAIMS.lock(|c| holder_holds(&c.borrow(), holder))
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
