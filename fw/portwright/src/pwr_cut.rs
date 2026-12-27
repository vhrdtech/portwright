//! PWR_EN (PB13, U601 EN) with a hardware over-current cut (FW-76): COMP3 compares the current sense output (PB0)
//! with DAC channel 2 and drives the break input of TIM1, whose channel 1N is PB13. Too much current from the
//! computer to the device opens the switch without software in the path; the break interrupt only reports it.
//!
//! PB13 is TIM1_CH1N with its reference forced active, so it follows MOE: high while MOE is set. A break clears MOE,
//! and nothing but [`PwrEn::set`] from off to on sets it again (AOE stays 0). With MOE clear TIM1 drives the pin low
//! (OSSI = 1, CC1NP = OIS1N = 0; RM0444 rev 6 table 120). In reset, in the ROM and before [`PwrEn::new`] the pin is
//! analog or pulled down and R601 keeps U601 off (notes_b153b.md N1). A panic or a HardFault calls [`force_off`].
//!
//! A debugger that halts the core stops the guard, so [`PwrEn::new`] sets DBG_TIM1_STOP: at a halt TIM1 disables its
//! outputs as if MOE were clear, which with OSSI = 1 drives the pin low (RM0444 rev 6 21.3.29 p. 575, bit 11 of
//! DBG_APB_FZ2 p. 1366; FW-113). The manual does not say that MOE is cleared, so the output may come back when the core
//! runs. TIM1's counter does nothing else, so it counts microseconds as TIM2 does, which runs on in a halt:
//! [`PwrEn::halted`] tells the guard afterwards, and the guard latches the switch off. Not verified on a board.
//!
//! The break filter passes a comparator output that stays active for 14 to 16 us. A device with 10 uF plugged into
//! live VBUS draws more than the threshold for up to 13 us at 20 V (simulated with
//! hw/b153_portwright/sim/hotplug_b153a_u601.cir), and that plug-in must not cut VBUS.
//!
//! One COMP3 watches one direction. From the device to the computer U601 limits the current itself (N15). COMP2 on
//! PA3 is not used for over-voltage: its threshold would need DAC channel 1, which makes VIO (FW-81), or a VREFINT
//! step, at most 8.7 V at the receptacle. U601 has its own over-voltage protection at 24 V, the guard acts at 22 V.
//!
//! ES0548 rev 4: 2.7.1 (DAC output invalid when MODE is programmed first) has its workaround in [`PwrEn::new`]; no
//! entry concerns COMP3 or this use of the break input (2.8.4 is about bidirectional break pins).

use embassy_stm32::interrupt;
use embassy_stm32::interrupt::{InterruptExt, Priority};
use embassy_stm32::pac;
use embassy_stm32::pac::comp::vals::{Hysteresis, Inm, Polarity, PowerMode};
use embassy_stm32::pac::dac::vals::Mode as DacMode;
use embassy_stm32::pac::timer::regs::{Af1Adv, SrAdv};
use embassy_stm32::pac::timer::vals::{Bkp, Ckd, FilterValue, OcmGp, Ossi};
use embassy_stm32::peripherals::{COMP3, DAC1, PB13, TIM1};
use embassy_stm32::timer::Ch1;
use embassy_stm32::timer::complementary_pwm::ComplementaryPwmPin;
use embassy_stm32::timer::low_level::Timer as HwTimer;
use embassy_stm32::{Peri, gpio::OutputType, rcc};
use portwright_board::power::{CUT_CURRENT_DEFAULT_MA, HaltWatch, cut_threshold_code};

/// DAC channel 2, counted from 0 as the PAC does: the comparator's threshold, no pin (PA5 stays an ADC input).
const DAC_CH: usize = 1;
/// TIM1 AF1's BKCMP3E: COMP3 feeds the break input (RM0444 rev 6, TIM1_AF1). The PAC's `set_bkcmpe` knows COMP1 and
/// COMP2 only and panics for COMP3.
const AF1_BKCMP3E: u32 = 1 << 3;
/// COMP3 INPSEL: PB0.
const INP_PB0: u8 = 0;
/// SR's break flag.
const SR_BIF: u32 = 1 << 7;

/// The peripherals of the cut, besides PB0, which the ADC owns.
pub struct CutPeripherals {
    pub tim1: Peri<'static, TIM1>,
    pub comp3: Peri<'static, COMP3>,
    pub dac1: Peri<'static, DAC1>,
}

/// The enable of U601.
pub struct PwrEn {
    timer: HwTimer<'static, TIM1>,
    _pin: ComplementaryPwmPin<'static, TIM1, Ch1>,
    /// What [`PwrEn::set`] asked for last. The break clears MOE but not this, so writing "on" again before the break
    /// interrupt ran does not close the switch.
    on: bool,
    halt: HaltWatch,
}

impl PwrEn {
    /// Takes the pin with U601 off and starts the comparator at the default threshold.
    pub fn new(pin: Peri<'static, PB13>, p: CutPeripherals) -> Self {
        critical_section::with(|cs| {
            // no reset: the DAC's other channel is VIO's (FW-81), and COMP shares its reset with SYSCFG
            rcc::enable_with_cs::<DAC1>(cs);
            rcc::enable_with_cs::<COMP3>(cs);
        });
        // both stay in use for good
        let _ = (p.comp3, p.dac1);
        stop_at_halt();
        cut_at_lockup();

        // ES0548 2.7.1: a data register is written before MODE
        set_threshold(CUT_CURRENT_DEFAULT_MA);
        critical_section::with(|_| {
            pac::DAC1
                .mcr()
                .modify(|w| w.set_mode(DAC_CH, DacMode::NormalIntBufdis));
            pac::DAC1.cr().modify(|w| w.set_en(DAC_CH, true));
        });

        // more current to the device pulls PB0 down: active below the threshold
        pac::COMP3.csr().write(|w| {
            w.set_inpsel(INP_PB0);
            w.set_inmsel(Inm::Dac2);
            w.set_polarity(Polarity::Inverted);
            w.set_hyst(Hysteresis::Low);
            w.set_pwrmode(PowerMode::HighSpeed);
            w.set_en(true);
        });

        let timer = HwTimer::new(p.tim1);
        let r = timer.regs_advanced();
        // t_DTS = 4 / 64 MHz; with FdtsDiv32N8 the filter takes 8 samples 2 us apart
        r.cr1().modify(|w| w.set_ckd(Ckd::Div4));
        // COMP3 only, not inverted: the reset value enables the BKIN pin
        r.af1().write_value(Af1Adv(AF1_BKCMP3E));
        r.bdtr().write(|w| {
            w.set_bkp(0, Bkp::ActiveHigh);
            w.set_bkf(0, FilterValue::FdtsDiv32N8);
            w.set_bke(0, true);
            w.set_ossi(Ossi::IdleLevel);
            w.set_moe(false);
        });
        r.ccmr_output(0)
            .modify(|w| w.set_ocm(0, OcmGp::ForceActive));
        r.ccer().modify(|w| w.set_ccne(0, true));
        // microseconds, 16 bits: the output is forced and does not follow the counter
        r.psc().write_value(defmt::unwrap!(u16::try_from(
            timer.get_clock_frequency().0 / crate::power::TIMER_HZ - 1
        )));
        // the prescaler loads at an update event; its flag is not used
        r.egr().write(|w| w.set_ug(true));
        r.sr().write_value(SrAdv(0));
        timer.start();
        // the pin last: TIM1 drives it low already
        let pin = ComplementaryPwmPin::new(pin, OutputType::PushPull);

        interrupt::TIM1_BRK_UP_TRG_COM.set_priority(Priority::P0);
        // SAFETY: the handler (src/power.rs) takes its state through a critical section and ignores a break before
        // that state is there; the break interrupt is enabled in TIM1 only while U601 is on
        unsafe { interrupt::TIM1_BRK_UP_TRG_COM.enable() };
        PwrEn {
            timer,
            _pin: pin,
            on: false,
            halt: HaltWatch::new(),
        }
    }

    /// Whether a debugger halted the core since the last call. `running_us`: the low half of TIM2's count, read just
    /// before the call.
    pub fn halted(&mut self, running_us: u16) -> bool {
        let stopping_us = self.timer.regs_advanced().cnt().read().cnt();
        self.halt.update(running_us, stopping_us)
    }

    /// U601 on or off. Only a change does something, see [`PwrEn::on`]. Switched on into an over-current, the break
    /// holds the pin low and its interrupt comes at once.
    pub fn set(&mut self, on: bool) {
        if on == self.on {
            return;
        }
        self.on = on;
        let r = self.timer.regs_advanced();
        if on {
            clear_break();
            r.dier().modify(|w| w.set_bie(true));
            r.bdtr().modify(|w| w.set_moe(true));
        } else {
            r.bdtr().modify(|w| w.set_moe(false));
            r.dier().modify(|w| w.set_bie(false));
        }
    }

    /// The break interrupt: whether the comparator cut the switch. Leaves the enable off and the interrupt disabled,
    /// as the break flag cannot be cleared while the comparator is still active.
    pub fn take_break(&mut self) -> bool {
        let r = self.timer.regs_advanced();
        let cut = r.sr().read().bif(0) && r.dier().read().bie();
        r.dier().modify(|w| w.set_bie(false));
        clear_break();
        if cut {
            self.on = false;
        }
        cut
    }
}

/// Makes a halted core disable TIM1's outputs. Only a power-on reset clears the bit (RM0444 rev 6 p. 1365).
fn stop_at_halt() {
    critical_section::with(|_| {
        pac::RCC.apbenr1().modify(|w| w.set_dbgen(true));
        // the clock runs before the first access
        let _ = pac::RCC.apbenr1().read();
        pac::DBGMCU.apb2fzr().modify(|w| w.set_tim1(true));
    });
}

/// Connects the core's LOCKUP output to TIM1's break input, so a core that locks up opens U601 without software: a fault
/// inside the HardFault handler or the NMI (FW-129). Until the next system reset (LOCKUP_LOCK, RM0444 rev 6 8.1.2 p. 251).
/// SYSCFG's clock runs since `rcc::enable_with_cs::<COMP3>`: both are one block.
fn cut_at_lockup() {
    critical_section::with(|_| {
        pac::SYSCFG.cfgr2().modify(|w| w.set_lockup_lock(true));
    });
}

/// Clears the break flag and no other: SR's flags are cleared by writing 0.
fn clear_break() {
    pac::TIM1.sr().write_value(SrAdv(!SR_BIF));
}

/// The current from the computer to the device above which the comparator cuts, mA; takes effect at once.
pub fn set_threshold(ma: i32) {
    let code = cut_threshold_code(ma);
    pac::DAC1.dhr12r(DAC_CH).write(|w| w.set_dhr(code));
}

/// U601 off without any state, for the panic and HardFault handlers. Before [`PwrEn::new`] TIM1 has no clock and is
/// left alone: the pin is still analog then, and R601 holds U601 off.
pub fn force_off() {
    if pac::RCC.apbenr2().read().tim1en() {
        pac::TIM1.bdtr().modify(|w| w.set_moe(false));
    }
}
