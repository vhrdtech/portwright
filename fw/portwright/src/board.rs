//! The MCU pins and timers that differ between B153A and B153B, named here in one block per revision and chosen by
//! the feature `rev_a` (FW-47). The pins both revisions share stay in `assign_resources!` in `main.rs`;
//! [`split_board!`] takes these out of the same `Peripherals`. Sources: rev A `hw/b153_portwright/doc/hw_b153a.md`
//! §11, rev B `doc/notes_b153b.md` N12 and the B153B schematic.
//!
//! Rev B moved the LEDs to PD0 / PD1 (FW-88). There PF0 is `HUB_I2C_EN` and PF1 `PLUG_CC2_RD_EN`, the plug's A5 is
//! UCPD2's CC2 (PD2, DBCC2 PD3 tied to it), and the header's VBUS_SW enable is on the I2C expander. The rest of
//! rev B's pin map is not followed yet: FW-92.
//!
//! TODO(FW-47): take the revision from the board record at boot instead of the build.

#[cfg(feature = "rev_a")]
pub use rev_a::*;
#[cfg(not(feature = "rev_a"))]
pub use rev_b::*;

#[cfg(feature = "rev_a")]
mod rev_a {
    use embassy_stm32::gpio::{Flex, Level, Output, Pull, Speed};
    use embassy_stm32::{Peri, peripherals};

    /// Whether the plug's A5 is on UCPD2's CC2: no, CC1 (PD0), B5 on CC2 (PD2).
    pub const PLUG_A5_ON_UCPD2_CC2: bool = false;

    /// HUB_I2C_EN's pin.
    pub type HubI2cEn = peripherals::PA4;
    /// HUB_I2C_EN's level from the hub bring-up on: high, the hub is configured over I2C2.
    pub const HUB_I2C_EN_LEVEL: Level = Level::High;

    /// B153A's pins and timers that B153B has elsewhere or not at all.
    pub struct BoardResources {
        pub leds: LedResources,
        /// HUB_I2C_EN, PA4: the supply of the hub's SDA pull-up R301, high for I2C to work (hw_b153a.md §0).
        pub hub_i2c_en: Peri<'static, HubI2cEn>,
        pub swd: SwdBoardResources,
        pub pwr: PwrBoardResources,
        pub fixed: FixedPins,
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

    /// The SWD host's pins besides the SBU lines.
    pub struct SwdBoardResources {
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
        pub fn new(r: SwdBoardResources) -> Self {
            // V_SBU to 3.3 V before PA0 / PA1 ever drive: the shifter's A side sits on the same nets
            let vsbu_sel = Output::new(r.vsbu_sel, Level::High, Speed::Low);
            core::mem::forget(vsbu_sel);
            let mut cc1 = Flex::new(r.cc1);
            let mut cc2 = Flex::new(r.cc2);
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

    /// The VBUS switches' pins besides the ones both revisions share.
    pub struct PwrBoardResources {
        /// 5V_EN, PD1: header J101 pin 10 VBUS_SW through Q101 / Q102, R109 pull-down (hw_b153a.md §10, FW-14).
        pub header_vbus_en: Peri<'static, peripherals::PD1>,
    }

    /// The header VBUS_SW enable, off.
    pub fn header_vbus_en(r: PwrBoardResources) -> Option<Output<'static>> {
        Some(Output::new(r.header_vbus_en, Level::Low, Speed::Low))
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
                hub_i2c_en: $p.PA4,
                swd: $crate::board::SwdBoardResources {
                    vsbu_sel: $p.PD3,
                    cc1: $p.PD0,
                    cc2: $p.PD2,
                },
                pwr: $crate::board::PwrBoardResources {
                    header_vbus_en: $p.PD1,
                },
                fixed: $crate::board::FixedPins,
            }
        };
    }
    pub(crate) use split_board;
}

#[cfg(not(feature = "rev_a"))]
mod rev_b {
    use embassy_stm32::gpio::{Level, Output, OutputOpenDrain, Speed};
    use embassy_stm32::{Peri, peripherals};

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
        /// HUB_I2C_EN, PF0: the supply of the hub bus pull-ups R301 / R308 (notes_b153b.md N9). Low keeps the bus
        /// low, so the hub starts in its default mode: the SMBus path on PC14 / PC15 is FW-52.
        pub hub_i2c_en: Peri<'static, HubI2cEn>,
        pub swd: SwdBoardResources,
        pub pwr: PwrBoardResources,
        pub fixed: FixedPins,
    }

    /// The pins held at one level from boot on.
    pub struct FixedPins {
        /// PLUG_CC2_RD_EN, PF1: low puts the 4K7 Rd R211 on the plug's B5 (notes_b153b.md N4).
        pub plug_cc2_rd_en: Peri<'static, peripherals::PF1>,
    }

    /// Puts [`FixedPins`] at their level for the life of the firmware: PLUG_CC2_RD_EN released, open drain, so B5 stays
    /// open as the ROM leaves it. Digital, not analog: with R220 fitted and VCONN up B5 carries up to 5.5 V, which
    /// only a digital FT pin tolerates. Never driven high.
    pub fn hold(f: FixedPins) {
        let rd_en = OutputOpenDrain::new(f.plug_cc2_rd_en, Level::High, Speed::Low);
        core::mem::forget(rd_en);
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

    /// Rev B has no SWD-host pin of its own here: its plug CC drive is not built (FW-89).
    pub struct SwdBoardResources;

    /// The plug CC drive of an SWD session: none on rev B yet. PD0, rev A's plug CC1, is LED_RED here; the plug CC
    /// lines are UCPD2's PD2 / PD3, PLUG_CC2_RD_EN and Q202 (FW-89).
    pub struct SwdCc;

    impl SwdCc {
        /// Whether [`drive`](Self::drive) drives the plug CC, so a target behind it can be seen on SBU (FW-70).
        pub const DRIVES: bool = false;

        /// Nothing to take.
        pub fn new(_: SwdBoardResources) -> Self {
            Self
        }

        /// Leaves the plug CC as it is.
        pub fn drive(&mut self) {}

        /// Leaves the plug CC as it is.
        pub fn release(&mut self) {}
    }

    /// Rev B has no VBUS pin of its own here: VBUS_HDR_EN is on the I2C expander (P1), not driven yet (FW-92).
    pub struct PwrBoardResources;

    /// None: the header VBUS_SW enable is the expander's.
    pub fn header_vbus_en(_: PwrBoardResources) -> Option<Output<'static>> {
        None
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
                hub_i2c_en: $p.PF0,
                swd: $crate::board::SwdBoardResources,
                pwr: $crate::board::PwrBoardResources,
                fixed: $crate::board::FixedPins {
                    plug_cc2_rd_en: $p.PF1,
                },
            }
        };
    }
    pub(crate) use split_board;
}
