//! The MCU pins and timers of B153B that belong to the board's own circuits, in one block; the rest is in
//! `assign_resources!` in `main.rs`. [`split_board!`] takes these out of the same `Peripherals`. Sources:
//! `hw/b153_portwright/doc/notes_b153b.md` N12 and the B153B schematic.
//!
//! The LEDs are on PD0 / PD1 (FW-88), PF0 is `HUB_I2C_EN`, PF1 `PLUG_CC2_RD_EN`, the plug's A5 is UCPD2's CC2 (PD2,
//! DBCC2 PD3 tied to it), PWR_EN is PB13, and the hub's bus is PC14 / PC15, shared with the TCA6408 expander (U202)
//! that has the relay, header VBUS, SBU_TO_USB, DATA_CUT and ~FLT (`src/expander.rs`, FW-96). VIO comes from the DAC on
//! PA4 and a pump on PA6 (`src/vio.rs`, FW-81). The SBU path (LSF and LXC shifters on PB6..PB11, PB14, PA2,
//! PB12) is `src/sbu_path.rs`'s (FW-97); its pins are analog while no function has them. The ADC reads VIO (PA0), plug
//! VBUS (PA5), SBU1 (PB10) and SBU2 (PB11) in analog mode, their reset state (FW-99).

use embassy_stm32::adc::{AdcChannel, BorrowedAdcChannel};
use embassy_stm32::gpio::{Input, Level, OutputOpenDrain, Pull, Speed};
use embassy_stm32::peripherals::ADC1;
use embassy_stm32::{Peri, peripherals};

/// The USB product string.
pub const PRODUCT: &str = "Portwright";
/// The board's number, in the USB description text with [`REVISION`].
pub const NUMBER: &str = "B153";
/// The board revision in `device.board`, which hosts check.
pub const REVISION: &str = "B";

/// The ADC inputs of the board's circuits (`src/adc.rs`). The channels only name converter inputs: who may use H0 and the SBU pins is the claim table's to say.
pub struct AdcBoardInputs {
    /// The header's H0.
    pub h0: BorrowedAdcChannel<'static, ADC1>,
    /// The plug's VBUS, behind the same divider as VBUS_IN.
    pub vbus_plug: BorrowedAdcChannel<'static, ADC1>,
    /// VIO, the supply of the level shifter between the plug and `sbu1` / `sbu2`.
    pub vio: BorrowedAdcChannel<'static, ADC1>,
    pub sbu1: BorrowedAdcChannel<'static, ADC1>,
    pub sbu2: BorrowedAdcChannel<'static, ADC1>,
}

/// The board's pins and timers that [`split_board!`] takes, one struct per user.
pub struct BoardResources {
    pub leds: LedResources,
    pub hub: HubBoardResources,
    pub pwr: PwrBoardResources,
    pub adc: AdcBoardResources,
    pub vio: VioResources,
    pub sbu: SbuResources,
    pub fixed: FixedPins,
}

/// The switches of the SBU path on MCU pins (`src/sbu_path.rs`, notes_b153b.md N12), driven through the registers so
/// that the crash handlers can too: held here so that nothing else takes them.
pub struct SbuResources {
    /// SBU1_DIR, PB14: 10K up.
    pub _sbu1_dir: Peri<'static, peripherals::PB14>,
    /// SBU2_DIR, PA2: 10K up.
    pub _sbu2_dir: Peri<'static, peripherals::PA2>,
    /// MCU_PU_EN, PB12: high-Z is off.
    pub _mcu_pu_en: Peri<'static, peripherals::PB12>,
}

/// The hub's reset and the bus it shares with the I/O expander (`src/expander.rs`, notes_b153b.md N8, N9).
pub struct HubBoardResources {
    /// ~HUB_RESET, PC13: through R310 1K to RESET_N, R303 100K up. Open drain only: PC13 may only sink.
    pub nrst: Peri<'static, peripherals::PC13>,
    /// HUB_I2C_EN, PF0: the supply of the bus pull-ups R301 / R308. Low while the hub's reset rises, so the hub starts in
    /// its strap mode. High would let it latch SMBus mode with no firmware to configure it (FW-52), and the MCU's USB
    /// behind it would not come up.
    pub i2c_en: Peri<'static, peripherals::PF0>,
    /// The bus, open drain only: PC14 and PC15 may only sink.
    pub scl: Peri<'static, peripherals::PC14>,
    pub sda: Peri<'static, peripherals::PC15>,
}

/// The pins held at one level from boot on.
pub struct FixedPins {
    /// PLUG_CC2_RD_EN, PF1: low puts the 4K7 Rd R211 on the plug's B5 (notes_b153b.md N4).
    pub plug_cc2_rd_en: Peri<'static, peripherals::PF1>,
    /// PLUG_CC2, PB2: the plug's B5 through 100R, for the ADC (notes_b153b.md N4).
    pub plug_cc2: Peri<'static, peripherals::PB2>,
    /// PD_EXT_IO, PA1: the PD extension's line, its pull-down early (notes_b153b.md N15).
    pub pd_ext_io: Peri<'static, peripherals::PA1>,
}

/// Puts [`FixedPins`] at their level for the life of the firmware. PLUG_CC2_RD_EN released, open drain, so B5
/// stays open as the ROM leaves it; never driven high. PLUG_CC2 a digital input without pull: with R220 fitted
/// and VCONN up B5 carries up to 5.5 V, which only a digital FT pin tolerates, not an analog one (N15).
/// PD_EXT_IO an input with its pull-down.
pub fn hold(f: FixedPins) {
    let rd_en = OutputOpenDrain::new(f.plug_cc2_rd_en, Level::High, Speed::Low);
    core::mem::forget(rd_en);
    let plug_cc2 = Input::new(f.plug_cc2, Pull::None);
    core::mem::forget(plug_cc2);
    let pd_ext_io = Input::new(f.pd_ext_io, Pull::Down);
    core::mem::forget(pd_ext_io);
}

/// The red (power) and green (status) LED, 1K each, active high.
pub struct LedResources {
    /// LED_RED, PD0: TIM16_CH1. JP201 bridged makes it `PLUG_RA_EN` too: Ra on the plug's B5 while lit
    /// (notes_b153b.md N16).
    pub red: Peri<'static, peripherals::PD0>,
    pub red_tim: Peri<'static, peripherals::TIM16>,
    /// LED_GREEN, PD1: TIM17_CH1.
    pub green: Peri<'static, peripherals::PD1>,
    pub green_tim: Peri<'static, peripherals::TIM17>,
}

/// The plug VBUS switch's pin. RELAY_EN, VBUS_HDR_EN, DATA_CUT and ~FLT are on the TCA6408 (`src/expander.rs`).
pub struct PwrBoardResources {
    /// PWR_EN, PB13: U601 enable, R601 pull-down.
    pub plug_en: Peri<'static, peripherals::PB13>,
}

/// VIO's set point and the charge pump of its op-amp (`src/vio.rs`, notes_b153b.md N13, N15).
pub struct VioResources {
    /// VIO_SP, PA4: DAC1 channel 1, R905 100K down.
    pub sp: Peri<'static, peripherals::PA4>,
    /// CP_PWM, PA6: TIM3_CH1, R901 10K down.
    pub pump: Peri<'static, peripherals::PA6>,
    pub pump_tim: Peri<'static, peripherals::TIM3>,
}

/// The ADC inputs besides those of `AdcResources` in `main.rs` (`src/adc.rs`, notes_b153b.md N12).
pub struct AdcBoardResources {
    /// H0, ADC channel 9.
    pub h0: Peri<'static, peripherals::PB1>,
    /// VBUS_PLUG_S, channel 5: plug VBUS through 10K / 1K62, as VBUS_IN on PA3.
    pub vbus_plug: Peri<'static, peripherals::PA5>,
    /// VIO_S, channel 0: VIO through 1K.
    pub vio: Peri<'static, peripherals::PA0>,
    /// SBU1_GPIO_OD, channel 11: SBU1 through the LSF0102 (U203).
    pub sbu1: Peri<'static, peripherals::PB10>,
    /// SBU2_GPIO_OD, channel 15.
    pub sbu2: Peri<'static, peripherals::PB11>,
}

/// The ADC inputs, set analog, which is their reset state: called once at boot.
pub fn adc_inputs(r: AdcBoardResources) -> AdcBoardInputs {
    AdcBoardInputs {
        h0: r.h0.degrade_adc(),
        vbus_plug: r.vbus_plug.degrade_adc(),
        vio: r.vio.degrade_adc(),
        sbu1: r.sbu1.degrade_adc(),
        sbu2: r.sbu2.degrade_adc(),
    }
}

/// Takes the [`BoardResources`] out of `Peripherals`.
macro_rules! split_board {
    ($p:ident) => {
        $crate::board::BoardResources {
            leds: $crate::board::LedResources {
                red: $p.PD0,
                red_tim: $p.TIM16,
                green: $p.PD1,
                green_tim: $p.TIM17,
            },
            hub: $crate::board::HubBoardResources {
                nrst: $p.PC13,
                i2c_en: $p.PF0,
                scl: $p.PC14,
                sda: $p.PC15,
            },
            pwr: $crate::board::PwrBoardResources { plug_en: $p.PB13 },
            adc: $crate::board::AdcBoardResources {
                h0: $p.PB1,
                vbus_plug: $p.PA5,
                vio: $p.PA0,
                sbu1: $p.PB10,
                sbu2: $p.PB11,
            },
            vio: $crate::board::VioResources {
                sp: $p.PA4,
                pump: $p.PA6,
                pump_tim: $p.TIM3,
            },
            sbu: $crate::board::SbuResources {
                _sbu1_dir: $p.PB14,
                _sbu2_dir: $p.PA2,
                _mcu_pu_en: $p.PB12,
            },
            fixed: $crate::board::FixedPins {
                plug_cc2_rd_en: $p.PF1,
                plug_cc2: $p.PB2,
                pd_ext_io: $p.PA1,
            },
        }
    };
}
pub(crate) use split_board;
