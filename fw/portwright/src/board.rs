//! The MCU pins and timers that differ between B153A and B153B, named here in one block per revision and chosen by
//! the feature `rev_a` (FW-47). The pins both revisions share stay in `assign_resources!` in `main.rs`;
//! [`split_board!`] takes these out of the same `Peripherals`. Sources: rev A `hw/b153_portwright/doc/hw_b153a.md`
//! §11, rev B `doc/notes_b153b.md` N12 and the B153B schematic.
//!
//! Rev B (FW-88, FW-92) moved the LEDs to PD0 / PD1; PF0 is `HUB_I2C_EN`, PF1 `PLUG_CC2_RD_EN`, the plug's A5 is
//! UCPD2's CC2 (PD2, DBCC2 PD3 tied to it), PWR_EN is PB13, and the hub's bus is PC14 / PC15, shared with the
//! TCA6408 expander (U202) that has the relay, header VBUS, SBU_TO_USB, DATA_CUT and ~FLT. Rev B's SBU path (LSF
//! and LXC shifters on PB6..PB11, PB14, PA2, FW-97), the VIO DAC and pump (PA4, PA6, FW-81) and the expander
//! (FW-96) are not driven yet: their pins stay in their reset state, analog, where the board's pulls hold every output off, and the
//! functions that need them answer `Unsupported` (`portwright_board::pins::supported`). Rev A's pins for those
//! functions are rev B's CP_PWM, DBCC1, RCPT_CC2, PLUG_CC2, SBU1_GPIO_OD and SBU1_DIR: nothing here drives them.
//! The ADC reads rev B's VIO (PA0), plug VBUS (PA5), SBU1 (PB10) and SBU2 (PB11) in analog mode, their reset state
//! (FW-99).
//!
//! TODO(FW-47): take the revision from the board record at boot instead of the build.

#[cfg(feature = "rev_a")]
pub use rev_a::*;
#[cfg(not(feature = "rev_a"))]
pub use rev_b::*;

use embassy_stm32::adc::BorrowedAdcChannel;
use embassy_stm32::gpio::{Input, Output};
use embassy_stm32::peripherals::ADC1;

/// The ADC inputs that differ between the revisions (`src/adc.rs`), `None` where the board has none. The channels
/// only name converter inputs: who may use H0 and the SBU pins is the claim table's to say.
pub struct AdcBoardInputs {
    /// The header's H0.
    pub h0: BorrowedAdcChannel<'static, ADC1>,
    /// The plug's VBUS, behind the same divider as VBUS_IN.
    pub vbus_plug: Option<BorrowedAdcChannel<'static, ADC1>>,
    /// VIO, the supply of the level shifter between the plug and `sbu1` / `sbu2`.
    pub vio: Option<BorrowedAdcChannel<'static, ADC1>>,
    pub sbu1: BorrowedAdcChannel<'static, ADC1>,
    pub sbu2: BorrowedAdcChannel<'static, ADC1>,
}

/// The pins of the VBUS switches, the data switch and the relay (`src/power.rs`), each at its off level; `None`
/// where the firmware has no pin for it on this board.
pub struct PwrPins {
    /// PWR_EN, U601 EN.
    pub plug_en: Output<'static>,
    /// ~PWR_FLT, U601 FLTB, low on a fault.
    pub plug_flt: Option<Input<'static>>,
    /// The header VBUS_SW enable.
    pub header_en: Option<Output<'static>>,
    /// DATA_CUT, high = DUT data disconnected.
    pub data_cut: Option<Output<'static>>,
    /// RELAY_EN, high = RL1-RL2 closed.
    pub relay: Option<Output<'static>>,
}

#[cfg(feature = "rev_a")]
mod rev_a {
    use embassy_stm32::adc::AdcChannel;
    use embassy_stm32::gpio::{Flex, Input, Level, Output, Pull, Speed};
    use embassy_stm32::{Peri, peripherals};

    use super::{AdcBoardInputs, PwrPins};

    /// Whether the plug's A5 is on UCPD2's CC2: no, CC1 (PD0), B5 on CC2 (PD2).
    pub const PLUG_A5_ON_UCPD2_CC2: bool = false;

    /// HUB_I2C_EN's pin.
    pub type HubI2cEn = peripherals::PA4;
    /// HUB_I2C_EN's level from the hub bring-up on: high, the hub is configured over I2C2.
    pub const HUB_I2C_EN_LEVEL: Level = Level::High;

    /// B153A's pins and timers that B153B has elsewhere or not at all.
    pub struct BoardResources {
        pub leds: LedResources,
        pub hub: HubBoardResources,
        pub swd: SwdBoardResources,
        pub plug_uart: PlugUartResources,
        pub pwr: PwrBoardResources,
        pub adc: AdcBoardResources,
        pub fixed: FixedPins,
    }

    /// The hub's reset, its I2C bus and the board-variant strap (`src/hub.rs`).
    pub struct HubBoardResources {
        /// Hub RESET_N, PC13 (B153A rework, hw_b153a.md §6): driven from RTC_OUT1, high releases the hub.
        pub nrst: Peri<'static, peripherals::PC13>,
        /// HUB_I2C_EN, PA4: the supply of the hub's SDA pull-up R301, high for I2C to work (hw_b153a.md §0).
        pub i2c_en: Peri<'static, HubI2cEn>,
        pub i2c2: Peri<'static, peripherals::I2C2>,
        /// I2C2_SCL.
        pub scl: Peri<'static, peripherals::PB10>,
        /// I2C2_SDA.
        pub sda: Peri<'static, peripherals::PB14>,
        /// SBU_TO_USB (U901 S): the board-variant strap (R902, Plus only, hw_b153a.md §9/§11), read before the hub
        /// config and driven low (SBU to the MCU) afterward.
        pub strap: Peri<'static, peripherals::PA10>,
    }

    /// Rev A has no pin held at one level from boot on.
    pub struct FixedPins;

    /// Puts [`FixedPins`] at their level for the life of the firmware.
    pub fn hold(_: FixedPins) {}

    /// The red (power) and green (status) LED, 1K each, active high.
    pub struct LedResources {
        /// LED_RED, PF0: TIM14_CH1.
        pub red: Peri<'static, peripherals::PF0>,
        pub red_tim: Peri<'static, peripherals::TIM14>,
        /// LED_GREEN, PF1: TIM15_CH1N, the complementary output.
        pub green: Peri<'static, peripherals::PF1>,
        pub green_tim: Peri<'static, peripherals::TIM15>,
    }

    /// The SWD host's pins (`src/swd.rs`, hw_b153a.md §8).
    pub struct SwdBoardResources {
        /// SBU1 net, plug side of the level shifter: SWCLK in `Orientation::Normal`, SWDIO swapped. R211/R212
        /// (the 0 R bypass to PB8/PB6) are not fitted on B153A (checked on the bench 12 Oct 2026), so this is the
        /// only MCU pin wired straight to the plug SBU1. PB8 is the SPI mode's, below.
        pub pa1: Peri<'static, peripherals::PA1>,
        /// SBU2 net: SWDIO in Normal, SWCLK swapped. PB6/PB11 (the `_VT` side) are the SPI mode's, below.
        pub pa0: Peri<'static, peripherals::PA0>,
        /// SBU_OE: TXS0102 level shifter output enable. Low (shifter off) except while SPI-mode SWD is engaged
        /// (FW-21): the bit-bang SWD host drives the SBU side directly.
        pub pb2: Peri<'static, peripherals::PB2>,
        /// SBU_PU_EN: switched 3K3 pull-ups to V_SBU on SBU1/SBU2. Driven low: the bit-bang driver uses its own
        /// weak pull during SWD turnaround and none at all when released to Hi-Z.
        pub pc15: Peri<'static, peripherals::PC15>,
        /// SBU1_VT, B side of the level shifter: SPI2_SCK (AF1) = SWCLK in SPI mode (FW-21).
        pub pb8: Peri<'static, peripherals::PB8>,
        /// SBU2_VT: SPI2_MOSI (AF0) = SWDIO out in SPI mode.
        pub pb11: Peri<'static, peripherals::PB11>,
        /// SBU2_VT: SPI2_MISO (AF4) = SWDIO in in SPI mode.
        pub pb6: Peri<'static, peripherals::PB6>,
        pub spi2: Peri<'static, peripherals::SPI2>,
        /// VSBU_SEL, PD3: high selects 3.3 V for V_SBU, the level shifter's A side, so PA0 / PA1 driving 3.3 V don't
        /// back-feed it (hw_b153a.md §8).
        pub vsbu_sel: Peri<'static, peripherals::PD3>,
        /// PD0, UCPD2_CC1: the plug's A5 directly, B153A has no DPO2036 (hw_b153a.md §0). The CC drive of an SWD
        /// session (FW-17).
        pub cc1: Peri<'static, peripherals::PD0>,
        /// PD2, UCPD2_CC2: the plug's B5, the same way.
        pub cc2: Peri<'static, peripherals::PD2>,
    }

    /// The plug CC drive of an SWD session (FW-17): both CC pins push-pull high while it holds `SwdCc`, Hi-Z
    /// otherwise.
    pub struct SwdCc {
        cc1: Flex<'static>,
        cc2: Flex<'static>,
    }

    impl SwdCc {
        /// Whether [`drive`](Self::drive) drives the plug CC, so a target behind it can be seen on SBU (FW-70).
        pub const DRIVES: bool = true;

        /// Sets V_SBU to 3.3 V for the life of the firmware and takes the CC pins, Hi-Z.
        pub fn new(
            vsbu_sel: Peri<'static, peripherals::PD3>,
            cc1: Peri<'static, peripherals::PD0>,
            cc2: Peri<'static, peripherals::PD2>,
        ) -> Self {
            // V_SBU to 3.3 V before PA0 / PA1 ever drive: the shifter's A side sits on the same nets
            let vsbu_sel = Output::new(vsbu_sel, Level::High, Speed::Low);
            core::mem::forget(vsbu_sel);
            let mut cc1 = Flex::new(cc1);
            let mut cc2 = Flex::new(cc2);
            cc1.set_as_input(Pull::None);
            cc2.set_as_input(Pull::None);
            Self { cc1, cc2 }
        }

        /// Both plug CC lines push-pull high.
        pub fn drive(&mut self) {
            self.cc1.set_as_output(Speed::Low);
            self.cc1.set_high();
            self.cc2.set_as_output(Speed::Low);
            self.cc2.set_high();
        }

        /// Both plug CC lines Hi-Z.
        pub fn release(&mut self) {
            self.cc1.set_as_input(Pull::None);
            self.cc2.set_as_input(Pull::None);
        }
    }

    /// `uart[0]` on SBU (`src/sbu_uart.rs`, API-14): TX on PB8, RX on PB9, CR2.SWAP when swapped; the monitor's
    /// line B. PB8 is the SWD host's above, shared through the claim table (`Holder::SbuUart`).
    pub struct PlugUartResources {
        pub usart3: Peri<'static, peripherals::USART3>,
        /// The monitor's line A: USART1_RX on PB7.
        pub usart1: Peri<'static, peripherals::USART1>,
        /// SBU1_VT, B side of the level shifter: USART1_RX (AF0).
        pub pb7: Peri<'static, peripherals::PB7>,
        /// SBU2_VT: USART3_RX (AF4), its TX with CR2.SWAP.
        pub pb9: Peri<'static, peripherals::PB9>,
        /// Must match the DMA interrupt bound in Irqs
        pub tx_dma: Peri<'static, peripherals::DMA1_CH6>,
        pub rx_dma: Peri<'static, peripherals::DMA1_CH7>,
        pub monitor_dma: Peri<'static, peripherals::DMA2_CH1>,
    }

    /// The VBUS switches', data switch's and relay's pins (`src/power.rs`, hw_b153a.md §3, §7, §10).
    pub struct PwrBoardResources {
        /// PWR_EN: U601 AOZ1375 enable, receptacle VBUS -> plug VBUS. R601 pull-down, off at reset.
        pub plug_en: Peri<'static, peripherals::PA6>,
        /// ~PWR_FLT: U601 FLTB, open drain with no external pull-up (hw_b153a.md §3): the MCU's pull-up.
        pub plug_flt: Peri<'static, peripherals::PC14>,
        /// DATA_CUT: U701 S, R702 pull-down, high disconnects the DUT's USB data (hw_b153a.md §7).
        pub data_cut: Peri<'static, peripherals::PA9>,
        /// RELAY_EN: U101 photo-MOS LED through R106, high closes RL1-RL2.
        pub relay: Peri<'static, peripherals::PA5>,
        /// 5V_EN, PD1: header J101 pin 10 VBUS_SW through Q101 / Q102, R109 pull-down (hw_b153a.md §10, FW-14).
        pub header_vbus_en: Peri<'static, peripherals::PD1>,
    }

    /// Every switch off, data connected, relay open: the levels the pull-downs give a halted MCU.
    pub fn pwr_pins(r: PwrBoardResources) -> PwrPins {
        PwrPins {
            plug_en: Output::new(r.plug_en, Level::Low, Speed::Low),
            plug_flt: Some(Input::new(r.plug_flt, Pull::Up)),
            header_en: Some(Output::new(r.header_vbus_en, Level::Low, Speed::Low)),
            data_cut: Some(Output::new(r.data_cut, Level::Low, Speed::Low)),
            relay: Some(Output::new(r.relay, Level::Low, Speed::Low)),
        }
    }

    /// B153A's own ADC input (`src/adc.rs`).
    pub struct AdcBoardResources {
        /// IO9, ADC channel 2.
        pub h0: Peri<'static, peripherals::PA2>,
    }

    /// B153A's ADC inputs, set analog: called once at boot, before any driver sets these pins up. SBU1 and SBU2 are
    /// PA1 (channel 1) and PA0 (channel 0), straight on the plug's nets. The board senses neither the plug's VBUS
    /// nor VIO.
    pub fn adc_inputs(r: AdcBoardResources) -> AdcBoardInputs {
        // SAFETY: the SWD host owns PA1 and PA0 as GPIO ([`SwdBoardResources`]) and does not exist yet. After the
        // analog mode set here, which is their reset state, these copies only select a converter input.
        let (sbu1, sbu2) = unsafe { (peripherals::PA1::steal(), peripherals::PA0::steal()) };
        AdcBoardInputs {
            h0: r.h0.degrade_adc(),
            vbus_plug: None,
            vio: None,
            sbu1: sbu1.degrade_adc(),
            sbu2: sbu2.degrade_adc(),
        }
    }

    /// Takes B153A's [`BoardResources`] out of `Peripherals`.
    macro_rules! split_board {
        ($p:ident) => {
            $crate::board::BoardResources {
                leds: $crate::board::LedResources {
                    red: $p.PF0,
                    red_tim: $p.TIM14,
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
                swd: $crate::board::SwdBoardResources {
                    pa1: $p.PA1,
                    pa0: $p.PA0,
                    pb2: $p.PB2,
                    pc15: $p.PC15,
                    pb8: $p.PB8,
                    pb11: $p.PB11,
                    pb6: $p.PB6,
                    spi2: $p.SPI2,
                    vsbu_sel: $p.PD3,
                    cc1: $p.PD0,
                    cc2: $p.PD2,
                },
                plug_uart: $crate::board::PlugUartResources {
                    usart3: $p.USART3,
                    usart1: $p.USART1,
                    pb7: $p.PB7,
                    pb9: $p.PB9,
                    tx_dma: $p.DMA1_CH6,
                    rx_dma: $p.DMA1_CH7,
                    monitor_dma: $p.DMA2_CH1,
                },
                pwr: $crate::board::PwrBoardResources {
                    plug_en: $p.PA6,
                    plug_flt: $p.PC14,
                    data_cut: $p.PA9,
                    relay: $p.PA5,
                    header_vbus_en: $p.PD1,
                },
                adc: $crate::board::AdcBoardResources { h0: $p.PA2 },
                fixed: $crate::board::FixedPins,
            }
        };
    }
    pub(crate) use split_board;
}

#[cfg(not(feature = "rev_a"))]
mod rev_b {
    use embassy_stm32::adc::AdcChannel;
    use embassy_stm32::gpio::{Input, Level, Output, OutputOpenDrain, Pull, Speed};
    use embassy_stm32::{Peri, peripherals};

    use super::{AdcBoardInputs, PwrPins};

    /// Whether the plug's A5 is on UCPD2's CC2: yes, PD2 with its DBCC2 PD3 tied to it; CC1 (PD0) is LED_RED, B5 is
    /// on resistors (notes_b153b.md N4).
    pub const PLUG_A5_ON_UCPD2_CC2: bool = true;

    /// HUB_I2C_EN's pin.
    pub type HubI2cEn = peripherals::PF0;
    /// HUB_I2C_EN's level from the hub bring-up on: low, the pull-ups off and the hub in its default mode. High would
    /// let the hub latch SMBus mode with no firmware to configure it, and the MCU's USB behind it would not come up.
    pub const HUB_I2C_EN_LEVEL: Level = Level::Low;

    /// B153B's pins and timers that B153A has elsewhere or not at all.
    pub struct BoardResources {
        pub leds: LedResources,
        pub hub: HubBoardResources,
        pub pwr: PwrBoardResources,
        pub adc: AdcBoardResources,
        pub fixed: FixedPins,
    }

    /// The hub's reset and bus pull-up supply (`src/hub.rs`, notes_b153b.md N8, N9).
    pub struct HubBoardResources {
        /// ~HUB_RESET, PC13: through R310 1K to RESET_N, R303 100K up. Open drain only: PC13 may only sink.
        pub nrst: Peri<'static, peripherals::PC13>,
        /// HUB_I2C_EN, PF0: the supply of the hub bus pull-ups R301 / R308. Low keeps the bus low, so the hub starts
        /// in its strap mode: the SMBus path on PC14 / PC15 is FW-52.
        pub i2c_en: Peri<'static, HubI2cEn>,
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

    /// The plug CC drive of an SWD session: none on rev B, which has no SWD host yet (FW-97). PD0, rev A's plug CC1,
    /// is LED_RED here; the plug CC lines are UCPD2's PD2 / PD3, PLUG_CC2_RD_EN and Q202 (FW-89).
    pub struct SwdCc;

    impl SwdCc {
        /// Whether [`drive`](Self::drive) drives the plug CC, so a target behind it can be seen on SBU (FW-70).
        pub const DRIVES: bool = false;

        /// Leaves the plug CC as it is.
        pub fn drive(&mut self) {}

        /// Leaves the plug CC as it is.
        pub fn release(&mut self) {}
    }

    /// The VBUS switch's pin. RELAY_EN, VBUS_HDR_EN, DATA_CUT and ~FLT are on the TCA6408 (P0, P1, P3, P4), not
    /// driven yet (FW-96); its reset state, inputs with each line pulled to off, keeps them off.
    pub struct PwrBoardResources {
        /// PWR_EN, PB13: U601 enable, R601 pull-down.
        pub plug_en: Peri<'static, peripherals::PB13>,
    }

    /// Plug VBUS off. U601's fault output is not read: the guard on the measured current still trips.
    pub fn pwr_pins(r: PwrBoardResources) -> PwrPins {
        PwrPins {
            plug_en: Output::new(r.plug_en, Level::Low, Speed::Low),
            plug_flt: None,
            header_en: None,
            data_cut: None,
            relay: None,
        }
    }

    /// B153B's own ADC inputs (`src/adc.rs`, notes_b153b.md N12).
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

    /// B153B's ADC inputs, set analog, which is their reset state: called once at boot.
    pub fn adc_inputs(r: AdcBoardResources) -> AdcBoardInputs {
        AdcBoardInputs {
            h0: r.h0.degrade_adc(),
            vbus_plug: Some(r.vbus_plug.degrade_adc()),
            vio: Some(r.vio.degrade_adc()),
            sbu1: r.sbu1.degrade_adc(),
            sbu2: r.sbu2.degrade_adc(),
        }
    }

    /// Takes B153B's [`BoardResources`] out of `Peripherals`.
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
                },
                pwr: $crate::board::PwrBoardResources { plug_en: $p.PB13 },
                adc: $crate::board::AdcBoardResources {
                    h0: $p.PB1,
                    vbus_plug: $p.PA5,
                    vio: $p.PA0,
                    sbu1: $p.PB10,
                    sbu2: $p.PB11,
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
}
