//! Rd on the plug while the board runs from it (FW-102): the decision at every reset, before anything strobes UCPD2,
//! and the hand-over to `portwright_board::plug_sink`, which [`crate::power::on_adc`] runs from then on.
//!
//! A source on the plug drops VBUS 0 to 20 ms after Rd goes (USB Type-C R2.0 table 4-31), and the board with it:
//! - Power-on: the chip shows its dead-battery Rd (DBCC2 on PD3) until UCPD2 is strobed. UCPD2 is a sink before that
//!   strobe, so there is no gap.
//! - Any other reset: a strobed dead-battery Rd stays off until the next power-on, and the reset turns UCPD2 off. Rd is
//!   back as soon as `__pre_init` has measured, about 0.25 ms after the core starts. Zeroing the RAM alone takes about
//!   12 ms at 16 MHz, so `main` would be too late. A reset held on NRST longer than the source waits still ends
//!   the supply.
//! - The ROM bootloader leaves PD0 to PD3 and UCPD2 alone, both ways.
//!
//! The decision is one ADC conversion of the receptacle's VBUS sense, PA3 (`RECEPTACLE_CODE_MIN` says why it holds
//! while the supply still rises and with both sides powered). A conversion that never ends counts as receptacle VBUS:
//! no Rd. The decision is left in UCPD2 itself, [`boot_role`] reads it.

use core::arch::global_asm;

use defmt::{error, info};
use embassy_stm32::pac;
use portwright_api::{CcRole, UcpdPort};
use portwright_board::plug_sink::{RECEPTACLE_CODE_MIN, Role};
use portwright_board::ucpd::PLUG_SINK_CR;

use crate::ucpd;

// cortex-m-rt runs __pre_init before it sets the RAM up, so this is assembly and uses the core registers only. The
// registers are at their reset values (or the ROM's, after its leave), SYSCLK is HSI16 (64 MHz at most): the ADC
// runs on PCLK / 4, within its 35 MHz at either.
global_asm!(
    ".section .text.__pre_init, \"ax\"",
    ".global __pre_init",
    ".type __pre_init, %function",
    ".thumb_func",
    "__pre_init:",
    "push {{r4, r5, r6, lr}}",
    "ldr r4, ={rcc}",
    "ldr r5, ={adc}",
    // the ADC clocked, from its reset state
    "ldr r6, ={rcc_adc}",
    "bl 50f",
    "ldr r0, [r4, #{apbenr2}]",
    "orrs r0, r6",
    "str r0, [r4, #{apbenr2}]",
    "ldr r0, [r4, #{apbenr2}]",
    // CFGR2 before ADEN (ES0548 2.6.4): CKMODE PCLK / 4; the longest sample time, 160.5 cycles; channel 3, PA3
    "ldr r0, ={ckmode_pclk_div4}",
    "str r0, [r5, #{adc_cfgr2}]",
    "movs r0, #7",
    "str r0, [r5, #{adc_smpr}]",
    "movs r0, #{channel_mask}",
    "str r0, [r5, #{adc_chselr}]",
    // the ADC's regulator, 20 us to start: 800 x 3 cycles are 37 us at 64 MHz
    "ldr r2, ={advregen}",
    "str r2, [r5, #{adc_cr}]",
    "ldr r0, =800",
    "10:",
    "subs r0, #1",
    "bne 10b",
    // calibrate (ADCAL, the sign bit), then ADEN no sooner than 4 ADC clocks after it
    "ldr r0, ={adcal}",
    "orrs r0, r2",
    "str r0, [r5, #{adc_cr}]",
    "movs r1, #0x80",
    "lsls r1, r1, #4", // ISR EOCAL
    "bl 60f",
    "movs r0, #32",
    "11:",
    "subs r0, #1",
    "bne 11b",
    "adds r0, r2, #1", // ADEN
    "str r0, [r5, #{adc_cr}]",
    "movs r1, #1", // ISR ADRDY
    "bl 60f",
    "adds r0, r2, #5", // ADEN, ADSTART
    "str r0, [r5, #{adc_cr}]",
    "movs r1, #4", // ISR EOC
    "bl 60f",
    "ldr r3, [r5, #{adc_dr}]",
    // the ADC back in its reset state, its clock off: the ROM and the HAL find it as after a reset
    "bl 50f",
    "ldr r1, [r4, #{apbenr2}]",
    "bics r1, r6",
    "str r1, [r4, #{apbenr2}]",
    "cmp r0, #0", // no EOC
    "beq 20f",
    "ldr r0, ={receptacle_code_min}",
    "cmp r3, r0",
    "bhs 20f",
    // no receptacle VBUS: UCPD2 a sink on CC2, then the strobe that hands it the pin
    "ldr r0, [r4, #{apbenr1}]",
    "ldr r1, ={rcc_ucpd2}",
    "orrs r0, r1",
    "str r0, [r4, #{apbenr1}]",
    "ldr r0, [r4, #{apbenr1}]",
    "ldr r1, ={ucpd2}",
    "ldr r0, ={ucpd_cfgr1}",
    "str r0, [r1]", // CFGR1's dividers take writes only while UCPDEN is 0
    "ldr r2, ={ucpden}",
    "orrs r0, r2",
    "str r0, [r1]",
    "ldr r0, ={ucpd_cr_sink}",
    "str r0, [r1, #{ucpd_cr}]",
    "ldr r0, [r4, #{apbenr2}]",
    "movs r1, #1", // SYSCFGEN
    "orrs r0, r1",
    "str r0, [r4, #{apbenr2}]",
    "ldr r0, [r4, #{apbenr2}]",
    "ldr r1, ={syscfg}",
    "ldr r0, [r1]",
    "ldr r2, ={ucpd2_strobe}",
    "orrs r0, r2",
    "str r0, [r1]",
    "20:",
    "pop {{r4, r5, r6, pc}}",
    // resets the ADC through the RCC; leaves r0 alone
    "50:",
    "ldr r1, [r4, #{apbrstr2}]",
    "orrs r1, r6",
    "str r1, [r4, #{apbrstr2}]",
    "bics r1, r6",
    "str r1, [r4, #{apbrstr2}]",
    "bx lr",
    // waits for ISR bit r1; r0 is 0 when it did not come within about 4 ms (16 MHz)
    "60:",
    "ldr r3, =8000",
    "61:",
    "ldr r0, [r5]",
    "ands r0, r1",
    "bne 62f",
    "subs r3, #1",
    "bne 61b",
    "62:",
    "bx lr",
    ".pool",
    ".size __pre_init, . - __pre_init",
    ".text",
    rcc = const 0x4002_1000u32,
    apbrstr2 = const 0x30,
    apbenr1 = const 0x3C,
    apbenr2 = const 0x40,
    rcc_adc = const 1u32 << 20,
    rcc_ucpd2 = const 1u32 << 26,
    adc = const 0x4001_2400u32,
    adc_cr = const 0x08,
    adc_cfgr2 = const 0x10,
    adc_smpr = const 0x14,
    adc_chselr = const 0x28,
    adc_dr = const 0x40,
    ckmode_pclk_div4 = const 0b10u32 << 30,
    channel_mask = const 1 << 3,
    advregen = const 1u32 << 28,
    adcal = const 1u32 << 31,
    receptacle_code_min = const RECEPTACLE_CODE_MIN,
    ucpd2 = const 0x4000_A400u32,
    ucpd_cfgr1 = const ucpd::CFGR1,
    ucpden = const 1u32 << 31,
    ucpd_cr = const 0x0C,
    ucpd_cr_sink = const PLUG_SINK_CR,
    syscfg = const 0x4001_0000u32,
    ucpd2_strobe = const 1u32 << 10,
);

/// What the reset decided: UCPD2 runs only when `__pre_init` made it a sink. For the boot, before anything else gives
/// UCPD2 a role.
pub fn boot_role() -> Role {
    if pac::RCC.apbenr1().read().ucpd2en() && pac::UCPD2.cfgr1().read().ucpden() {
        Role::Sink
    } else {
        Role::Released
    }
}

/// Gives the plug's CC `role`. `false` when another function holds the pins: the role is as it was.
///
/// Rd that is there already stays without a gap: the same CR value is written again.
pub fn set_cc(role: Role) -> bool {
    let cc = match role {
        Role::Sink => CcRole::Rd,
        Role::Released => CcRole::Off,
    };
    match ucpd::set_role(UcpdPort::Ucpd2, cc) {
        Ok(_) => {
            info!(
                "plug: {}",
                match role {
                    Role::Sink => "sink, the device supplies the board",
                    Role::Released => "no Rd, the board runs from the receptacle",
                }
            );
            true
        }
        Err(e) => {
            cnt::cnt!(plug_cc_refused: u32, warn);
            error!("plug CC: {}", e);
            false
        }
    }
}
