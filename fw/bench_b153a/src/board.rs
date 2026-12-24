//! The pins of B153A this image touches, and the only ones: README.md has the whole table. Source: hw_b153a.md.

use embassy_stm32::adc::{AdcChannel, BorrowedAdcChannel};
use embassy_stm32::gpio::{Level, Output, Speed};
use embassy_stm32::pac;
use embassy_stm32::peripherals::ADC1;
use embassy_stm32::{Peri, peripherals};

/// The USB product string: hosts and people tell the bench image from a Portwright by it.
pub const PRODUCT: &str = "Portwright bench B153A";
/// The board's number, in the USB description text with [`REVISION`].
pub const NUMBER: &str = "B153";
/// `device.board`: `pw` refuses every revision but "B".
pub const REVISION: &str = "A";

/// The channels the release's ADC module reads. Rev A has other nets there, so these readings mean nothing except
/// those named in README.md.
pub struct AdcBoardInputs {
    /// PB1, tied to header IO7.
    pub h0: BorrowedAdcChannel<'static, ADC1>,
    /// PA5, RELAY_EN, held low: reads 0.
    pub vbus_plug: BorrowedAdcChannel<'static, ADC1>,
    /// PA0, the plug's SBU2.
    pub vio: BorrowedAdcChannel<'static, ADC1>,
    /// PB10, the hub's SCL. Never sampled: [`crate::pins::sense_sbu`] refuses.
    pub sbu1: BorrowedAdcChannel<'static, ADC1>,
    /// PB11, SBU1_VT. Never sampled either.
    pub sbu2: BorrowedAdcChannel<'static, ADC1>,
}

pub struct BoardResources {
    pub leds: LedResources,
    pub hub: HubBoardResources,
    pub adc: AdcBoardResources,
    pub fixed: FixedPins,
}

pub struct LedResources {
    pub red: Peri<'static, peripherals::PF0>,
    /// TIM15_CH1N only.
    pub green: Peri<'static, peripherals::PF1>,
    pub green_tim: Peri<'static, peripherals::TIM15>,
}

pub struct HubBoardResources {
    /// RESET_N, 10K down.
    pub nrst: Peri<'static, peripherals::PC13>,
    /// HUB_I2C_EN: feeds the SDA pull-up.
    pub i2c_en: Peri<'static, peripherals::PA4>,
    pub i2c2: Peri<'static, peripherals::I2C2>,
    pub scl: Peri<'static, peripherals::PB10>,
    pub sda: Peri<'static, peripherals::PB14>,
    /// SBU_TO_USB, the variant strap.
    pub strap: Peri<'static, peripherals::PA10>,
}

pub struct AdcBoardResources {
    pub h0: Peri<'static, peripherals::PB1>,
    pub vio: Peri<'static, peripherals::PA0>,
    pub sbu2: Peri<'static, peripherals::PB11>,
}

/// Switches held in their off state for good.
pub struct FixedPins {
    /// PWR_EN, plug VBUS.
    pub pwr_en: Peri<'static, peripherals::PA6>,
    /// 5V_EN, header VBUS.
    pub header_en: Peri<'static, peripherals::PD1>,
    /// CC_DA_EN: Rp on the computer's CC.
    pub cc_da_en: Peri<'static, peripherals::PA15>,
}

/// Bits of GPIOA that switch power or the relay: RELAY_EN, PWR_EN, CC_DA_EN.
const OFF_PINS_A: [usize; 3] = [5, 6, 15];
/// 5V_EN on GPIOD.
const HEADER_EN_D: usize = 1;

/// Every power switch and the relay low, with registers only: the first thing after the reset, and in the crash
/// handlers. Until here the switches are held by their pull-downs; RELAY_EN floats, and the LED it feeds through 1K
/// stays dark.
pub fn power_off() {
    critical_section::with(|_| {
        pac::RCC.gpioenr().modify(|w| {
            w.set_gpioaen(true);
            w.set_gpioden(true);
        });
        // the clock reaches the port two AHB cycles after the enable
        let _ = pac::RCC.gpioenr().read();
        for n in OFF_PINS_A {
            pac::GPIOA.bsrr().write(|w| w.set_br(n, true));
            pac::GPIOA
                .moder()
                .modify(|w| w.set_moder(n, pac::gpio::vals::Moder::Output));
        }
        pac::GPIOD.bsrr().write(|w| w.set_br(HEADER_EN_D, true));
        pac::GPIOD
            .moder()
            .modify(|w| w.set_moder(HEADER_EN_D, pac::gpio::vals::Moder::Output));
    });
}

/// UCPD1 off (the boot page of image 2 made it a sink, next to rev A's own Rd resistors) and the switches low for good.
pub fn hold(pins: FixedPins) {
    let rcc = pac::RCC;
    rcc.apbenr1().modify(|w| w.set_ucpd1en(true));
    rcc.apbrstr1().modify(|w| w.set_ucpd1rst(true));
    rcc.apbrstr1().modify(|w| w.set_ucpd1rst(false));
    rcc.apbenr1().modify(|w| w.set_ucpd1en(false));
    let FixedPins {
        pwr_en,
        header_en,
        cc_da_en,
    } = pins;
    // never dropped: a drop sets the pin to analog
    core::mem::forget([
        Output::new(pwr_en, Level::Low, Speed::Low),
        Output::new(header_en, Level::Low, Speed::Low),
        Output::new(cc_da_en, Level::Low, Speed::Low),
    ]);
}

/// Sets the ADC pins to analog, but RELAY_EN: its channel is read with the pin still low.
pub fn adc_inputs(r: AdcBoardResources) -> AdcBoardInputs {
    // SAFETY: nothing else has PA5 (RELAY_EN), and the hub takes PB10 only after this
    let (relay_en, scl) = unsafe { (peripherals::PA5::steal(), peripherals::PB10::steal()) };
    let inputs = AdcBoardInputs {
        h0: r.h0.degrade_adc(),
        vbus_plug: relay_en.degrade_adc(),
        vio: r.vio.degrade_adc(),
        sbu1: scl.degrade_adc(),
        sbu2: r.sbu2.degrade_adc(),
    };
    // degrading made RELAY_EN analog
    power_off();
    inputs
}

/// Takes the [`BoardResources`] out of `Peripherals`.
macro_rules! split_board {
    ($p:ident) => {
        $crate::board::BoardResources {
            leds: $crate::board::LedResources {
                red: $p.PF0,
                green: $p.PF1,
                green_tim: $p.TIM15,
            },
            hub: $crate::board::HubBoardResources {
                nrst: $p.PC13,
                i2c_en: $p.PA4,
                i2c2: $p.I2C2,
                scl: $p.PB10,
                sda: $p.PB14,
                strap: $p.PA10,
            },
            adc: $crate::board::AdcBoardResources {
                h0: $p.PB1,
                vio: $p.PA0,
                sbu2: $p.PB11,
            },
            fixed: $crate::board::FixedPins {
                pwr_en: $p.PA6,
                header_en: $p.PD1,
                cc_da_en: $p.PA15,
            },
        }
    };
}
pub(crate) use split_board;
