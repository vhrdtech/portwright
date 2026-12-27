//! UCPD1 (receptacle) and UCPD2 (plug) for the `debug` level (`ucpd`, `ucpd_role`, API-18): the CC PHY only, no PD
//! messages. Which role a port may take is `portwright_board::ucpd`'s; this sets the registers.
//!
//! A role turns the port's clock and UCPD on (CFGR1 as embassy's driver sets it: HSI16 / 2, half-bit / 13, ...) and
//! holds its CC pins in the claim table (`src/pins.rs`), analog for the CC PHY; `Off` turns the CC PHY and UCPD off
//! again and gives the pins back. The SYSCFG strobe that hands the CC pins from the dead-battery pull-down to UCPD_CR
//! is set with the first role and left set. UCPD1's is set at every start already, by
//! the boot page (FW-103): UCPD1 is a sink before this firmware runs, and the Rd role `src/main.rs` gives it writes
//! the same values. UCPD2 is a sink from the
//! reset on when the board runs from the plug (`src/plug_sink.rs`).
//!
//! UCPD2 shows an Rp by itself while the board gives the plug VBUS ([`follow_vbus`], FW-74). An SWD session makes it the
//! source of a debug accessory ([`debug_accessory`], FW-89). Whatever its role, [`watch_plug_cc`] reads what the DUT shows
//! (`plug.cc`, API-90).

use crate::pins;
use core::cell::Cell;
use embassy_stm32::pac;
use embassy_stm32::pac::gpio::vals;
use embassy_stm32::pac::ucpd::Ucpd;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use portable_atomic::{AtomicBool, Ordering};
use portwright_api::{CcRole, CcState, UcpdPort, UcpdState};
use portwright_board::pins::{Denied, Holder};
use portwright_board::plug_cc::{CcWatch, Look};
use portwright_board::ucpd::{CR_ROLE_MASK, DEBUG_ACCESSORY_CR, drives_rp, holder, role_fields};

/// UCPD_CFGR1 without UCPDEN. The boot page (UCPD1) and `__pre_init` (UCPD2, `src/plug_sink.rs`) write the same.
pub const CFGR1: u32 = portwright_board::boot::ucpd::CFGR1;

/// The Rd on the plug is there for a charger (`src/pd/caps.rs`), and the board lives from the receptacle.
pub static PD_SINK_RD: AtomicBool = AtomicBool::new(false);

/// `plug.cc`, from one look at UCPD2 per ADC update.
static PLUG_CC: Mutex<CriticalSectionRawMutex, Cell<CcWatch>> =
    Mutex::new(Cell::new(CcWatch::new()));

const fn regs(port: UcpdPort) -> Ucpd {
    match port {
        UcpdPort::Ucpd1 => pac::UCPD1,
        UcpdPort::Ucpd2 => pac::UCPD2,
    }
}

fn clock_on(port: UcpdPort) -> bool {
    let r = pac::RCC.apbenr1().read();
    match port {
        UcpdPort::Ucpd1 => r.ucpd1en(),
        UcpdPort::Ucpd2 => r.ucpd2en(),
    }
}

/// CR, SR and the CC line states; all zero while the port's clock is off (never given a role).
pub fn state(port: UcpdPort) -> UcpdState {
    if !clock_on(port) {
        return UcpdState {
            cr: 0,
            sr: 0,
            cc1: 0,
            cc2: 0,
        };
    }
    let r = regs(port);
    let cr = r.cr().read().0;
    let sr = r.sr().read().0;
    UcpdState {
        cr,
        sr,
        cc1: ((sr >> 16) & 3) as u8,
        cc2: ((sr >> 18) & 3) as u8,
    }
}

/// Looks at what the DUT has on the plug's CC, and tells the observers of `plug.cc` when that changed. Called with every
/// ADC update. It only reads: no role, pin or flag changes.
pub fn watch_plug_cc() {
    // one critical section: the PD task, above this, may turn UCPD2 on or off between two reads
    let changed = PLUG_CC.lock(|c| {
        let UcpdState { cr, sr, .. } = state(UcpdPort::Ucpd2);
        let mut watch = c.get();
        let changed = watch.update(Look::new(cr, sr));
        c.set(watch);
        changed
    });
    if changed {
        crate::ww::OBSERVE.mark_changed_plug_cc();
    }
}

/// What the plug's CC shows, as [`watch_plug_cc`] last saw it.
pub fn plug_cc() -> CcState {
    PLUG_CC.lock(|c| c.get().state())
}

/// Gives `port` the CC `role`, when this board allows it and nothing else holds its CC pins.
pub fn set_role(port: UcpdPort, role: CcRole) -> Result<UcpdState, Denied> {
    let fields = role_fields(port, role)?;
    if port == UcpdPort::Ucpd2
        && let Some(by) = pins::ucpd2_driver()
    {
        return Err(Denied::InUse(by));
    }
    if fields.enabled() {
        pins::claim(holder(port))?;
        pins::set_analog(portwright_board::pins::holder_pins(holder(port)));
        phy_on(port, fields.cr());
    } else {
        phy_off(port);
        pins::release(holder(port));
    }
    Ok(state(port))
}

/// Shows an Rp on the plug while the board gives it VBUS and nothing else has its CC, and takes it off otherwise. Called
/// with every ADC update, so the Rp is there or gone within 15 ms, well inside the 100 ms a sink debounces.
///
/// The look at the claims and the register writes are one critical section: the PD source runs above this.
pub fn follow_vbus(gives_vbus: bool) {
    critical_section::with(|_| {
        let Some(cr) = pins::plug_cr(gives_vbus) else {
            return;
        };
        let port = UcpdPort::Ucpd2;
        if state(port).cr & CR_ROLE_MASK == cr {
            return;
        }
        if cr == 0 {
            phy_off(port);
        } else {
            pins::set_analog(portwright_board::pins::holder_pins(holder(port)));
            phy_on(port, cr);
        }
    });
}

fn phy_off(port: UcpdPort) {
    if clock_on(port) {
        let r = regs(port);
        r.cr().modify(|w| w.0 &= !(3 << 10)); // CCENABLE off
        r.cfgr1().modify(|w| w.set_ucpden(false));
    }
}

/// The CC PHY of `port` with `cr`, a role's fields in UCPD_CR. Its pins are analog.
fn phy_on(port: UcpdPort, cr: u32) {
    let r = regs(port);
    critical_section::with(|_| {
        pac::RCC.apbenr1().modify(|w| match port {
            UcpdPort::Ucpd1 => w.set_ucpd1en(true),
            UcpdPort::Ucpd2 => w.set_ucpd2en(true),
        })
    });
    if !r.cfgr1().read().ucpden() {
        // CFGR1 takes writes only while UCPDEN is 0
        r.cfgr1().write_value(pac::ucpd::regs::Cfgr1(CFGR1));
        r.cfgr1().modify(|w| w.set_ucpden(true));
    }
    // CCENABLE (11:10) the lines that reach the connector, ANAMODE (9), ANASUBMODE (8:7)
    r.cr().modify(|w| w.0 = (w.0 & !CR_ROLE_MASK) | cr);
    critical_section::with(|_| {
        pac::SYSCFG.cfgr1().modify(|w| match port {
            UcpdPort::Ucpd1 => w.set_ucpd1_strobe(true),
            UcpdPort::Ucpd2 => w.set_ucpd2_strobe(true),
        })
    });
}

/// PLUG_RP_DA_EN, PA15: high puts 12K to 3V3_LDO on the plug's B5 (Q202). R202 keeps it off in reset.
const RP_DA_EN: usize = 15;

fn rp_da(on: bool) {
    critical_section::with(|_| {
        pac::GPIOA.bsrr().write(|w| {
            if on {
                w.set_bs(RP_DA_EN, true);
            } else {
                w.set_br(RP_DA_EN, true);
            }
        });
        let mode = if on {
            vals::Moder::Output
        } else {
            vals::Moder::Analog
        };
        pac::GPIOA.moder().modify(|w| w.set_moder(RP_DA_EN, mode));
    });
}

/// Makes the plug the source of a debug accessory (FW-89): Rp on both CC lines, which switches the SBU lines of a
/// target such as B129A to its SWD. `false` while another function has the CC lines. No VBUS and no VCONN goes with
/// it. The ADC does not look at the CC lines meanwhile.
pub fn debug_accessory() -> bool {
    if pins::claim(Holder::SwdCc).is_err() {
        return false;
    }
    pins::set_analog(portwright_board::pins::holder_pins(Holder::Ucpd2));
    phy_on(UcpdPort::Ucpd2, DEBUG_ACCESSORY_CR);
    rp_da(true);
    true
}

/// Ends [`debug_accessory`]; nothing when it does not run.
pub fn debug_accessory_off() {
    if !pins::holds(Holder::SwdCc) {
        return;
    }
    rp_da(false);
    phy_off(UcpdPort::Ucpd2);
    pins::release(Holder::SwdCc);
}

/// Takes every Rp off the plug from the panic and HardFault handlers, which cut its VBUS, by register writes only. PA15
/// is an output only in [`debug_accessory`]. The Rd for a charger goes too ([`PD_SINK_RD`]); the Rd of a plug that supplies
/// the board stays.
pub fn safe_state() {
    if pac::GPIOA.moder().read().moder(RP_DA_EN) == vals::Moder::Output {
        rp_da(false);
    }
    if drives_rp(state(UcpdPort::Ucpd2).cr) || PD_SINK_RD.load(Ordering::Relaxed) {
        phy_off(UcpdPort::Ucpd2);
    }
}
