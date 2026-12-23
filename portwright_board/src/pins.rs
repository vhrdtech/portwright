//! MCU pins for the `debug` level (`Bringup`, API-18): which pins a host may change, who holds a pin now, and the
//! register writes a change takes.
//!
//! Three rules decide a `pin_set` / `pin_af` before the firmware touches a register ([`check`]):
//!
//! 1. **Refused, always** ([`refused`]): NRST, the pins tied to a supply, the MCU's own USB and SWD, the hub's reset
//!    and I2C, `PWR_EN` (`plug` has its guard), and the CC, VIO and SBU control pins (notes_b153b.md N4, N7, N9, N12,
//!    N13). Pins not on the LQFP48 are an invalid argument.
//! 2. **In use** ([`Claims`]): a pin a running function holds, the MCU pin -> holder table. The firmware fills it at
//!    boot ([`Claims::boot`]: LEDs, meter, button, header UART) and as functions start and stop (an SWD session, a
//!    UCPD role). The SBU owner (API-14) builds on the same table. A function changes the pins it holds
//!    ([`check_by`]), the ones refused to `debug` too.
//! 3. **Electrical** ([`Violations`]): no change may leave two MCU pins on one SBU net both driving (PB7 / PB8 / PB10
//!    on SBU1, PB6 / PB9 / PB11 on SBU2). Only new violations refuse a change: one already there doesn't block
//!    fixing it.
//!
//! No embassy and no GPIO in here: the firmware reads the registers into [`Ports`], asks [`check`], and writes the
//! [`PinWrite`] it gets; the mock in `portwright-core` does the same on its register model.

use portwright_api::{Cause, GpioPort, McuPin, PinMode};

/// GPIOA..F.
pub const PORTS: [GpioPort; 6] = [
    GpioPort::A,
    GpioPort::B,
    GpioPort::C,
    GpioPort::D,
    GpioPort::E,
    GpioPort::F,
];

/// Index of `port` in [Ports].
pub const fn port_index(port: GpioPort) -> usize {
    match port {
        GpioPort::A => 0,
        GpioPort::B => 1,
        GpioPort::C => 2,
        GpioPort::D => 3,
        GpioPort::E => 4,
        GpioPort::F => 5,
    }
}

const fn pin(port: GpioPort, pin: u8) -> McuPin {
    McuPin { port, pin }
}

/// The registers of one GPIO port that the rules look at (IDR is left out: it is what the pins read, not what
/// the MCU asks of them).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Port {
    pub moder: u32,
    pub otyper: u32,
    pub ospeedr: u32,
    pub pupdr: u32,
    pub odr: u32,
    pub afrl: u32,
    pub afrh: u32,
}

/// MODER values.
pub const MODE_INPUT: u8 = 0;
pub const MODE_OUTPUT: u8 = 1;
pub const MODE_ALTERNATE: u8 = 2;
pub const MODE_ANALOG: u8 = 3;

impl Port {
    pub const fn mode(&self, pin: u8) -> u8 {
        ((self.moder >> (2 * pin)) & 3) as u8
    }

    pub const fn open_drain(&self, pin: u8) -> bool {
        (self.otyper >> pin) & 1 != 0
    }

    pub const fn speed(&self, pin: u8) -> u8 {
        ((self.ospeedr >> (2 * pin)) & 3) as u8
    }

    pub const fn pull(&self, pin: u8) -> u8 {
        ((self.pupdr >> (2 * pin)) & 3) as u8
    }

    pub const fn output(&self, pin: u8) -> bool {
        (self.odr >> pin) & 1 != 0
    }

    pub const fn af(&self, pin: u8) -> u8 {
        let afr = if pin < 8 { self.afrl } else { self.afrh };
        ((afr >> (4 * (pin % 8))) & 0xF) as u8
    }

    /// Output or alternate function: a peripheral's AF may drive, so it counts as driving.
    const fn drives(&self, pin: u8) -> bool {
        matches!(self.mode(pin), MODE_OUTPUT | MODE_ALTERNATE)
    }
}

/// GPIOA..F, indexed by [port_index].
pub type Ports = [Port; 6];

/// The GPIO registers out of reset (RM0444 §7.4): every pin analog, but PA13 (SWDIO: AF0, pull-up, very high
/// speed) and PA14 (SWCLK / BOOT0: AF0, pull-down). What `boot_pins` should show on a healthy board (verify_b153a
/// SYS-1), as the firmware captures it before anything is set up.
pub const fn reset_state() -> Ports {
    let other = Port {
        moder: 0xFFFF_FFFF,
        otyper: 0,
        ospeedr: 0,
        pupdr: 0,
        odr: 0,
        afrl: 0,
        afrh: 0,
    };
    let a = Port {
        moder: 0xEBFF_FFFF,
        ospeedr: 0x0C00_0000,
        pupdr: 0x2400_0000,
        ..other
    };
    [a, other, other, other, other, other]
}

/// A pin bonded out on the LQFP48 of the B153 (U202): PA0..15, PB0..15, PC6, PC7, PC13..15, PD0..3, PF0..2.
pub const fn bonded(p: McuPin) -> bool {
    match p.port {
        GpioPort::A | GpioPort::B => p.pin <= 15,
        GpioPort::C => matches!(p.pin, 6 | 7 | 13..=15),
        GpioPort::D => p.pin <= 3,
        GpioPort::E => false,
        GpioPort::F => p.pin <= 2,
    }
}

/// Why a pin is never changed by `debug`, `None` for a pin it may change (subject to [Claims] and [Violations]). From
/// notes_b153b.md N4, N7, N9, N12, N13 and the B153B schematic.
pub const fn refused(p: McuPin) -> Option<Cause> {
    use GpioPort::*;
    Some(match (p.port, p.pin) {
        (F, 2) => Cause::Nrst,
        (C, 6) => Cause::TiedToGnd,
        (C, 7) => Cause::TiedTo3v3,
        (A, 11) | (A, 12) => Cause::OwnUsb,
        (A, 13) | (A, 14) => Cause::OwnSwdBoot0,
        (C, 13) => Cause::HubReset,
        (F, 0) => Cause::HubI2cEn,
        (F, 1) => Cause::PlugCc2RdEn,
        (B, 13) => Cause::PwrEn,
        (C, 14) | (C, 15) => Cause::HubExpanderBus,
        (A, 4) => Cause::VioSp,
        (A, 6) => Cause::CpPwm,
        (A, 9) | (A, 10) => Cause::Ucpd1DeadBattery,
        (A, 15) => Cause::PlugRpDaEn,
        (B, 2) => Cause::PlugCc2,
        (B, 12) => Cause::McuPuEn,
        (A, 2) | (B, 14) => Cause::SbuDir,
        (B, 6..=11) => Cause::SbuShifter,
        _ => return None,
    })
}

/// A function that holds MCU pins while it runs. Its own type because [`portwright_api::Holder`] is closed on the wire:
/// a function newer than that enum has a [`Cause`] of its own ([`Holder::cause`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[repr(u8)]
pub enum Holder {
    /// [`portwright_api::Holder::Leds`].
    Leds,
    /// [`portwright_api::Holder::Meter`].
    Meter,
    /// [`portwright_api::Holder::Button`].
    Button,
    /// [`portwright_api::Holder::HeaderUart`].
    HeaderUart,
    /// [`portwright_api::Holder::VSbu`].
    VSbu,
    /// [`portwright_api::Holder::Swd`].
    Swd,
    /// [`portwright_api::Holder::SwdCc`].
    SwdCc,
    /// [`portwright_api::Holder::Ucpd1`].
    Ucpd1,
    /// [`portwright_api::Holder::Ucpd2`].
    Ucpd2,
    /// [`portwright_api::Holder::PdSource`].
    PdSource,
    /// [`portwright_api::Holder::PlugSbu`].
    PlugSbu,
    /// [`portwright_api::Holder::PlugIo`].
    PlugIo,
    /// [`portwright_api::Holder::SbuUart`].
    SbuUart,
    /// [`portwright_api::Holder::SbuUsb`].
    SbuUsb,
    /// [`portwright_api::Holder::SbuI2c`].
    SbuI2c,
    /// [`portwright_api::Holder::HeaderI2c`].
    HeaderI2c,
    /// [`portwright_api::Holder::HeaderGpioH0`].
    HeaderGpioH0,
    /// [`portwright_api::Holder::HeaderGpioH1H2`].
    HeaderGpioH1H2,
    /// [`portwright_api::Holder::HeaderGpioH3`].
    HeaderGpioH3,
    /// `can[0]` on SBU: FDCAN1 behind the push-pull translators, PB8 (SBU1) receives, PB9 (SBU2) sends.
    PlugCan,
    /// `can[1]`: FDCAN2 on H0 (PB1, sends) and H3 (PB5, receives).
    HeaderCan,
    /// An SWD session on the header (FW-116): H1 (PB3) is SWCLK, H2 (PB4) is SWDIO.
    HeaderSwd,
    /// The target's reset of an SWD session on the header: H3 (PB5).
    HeaderSwdReset,
}

impl Holder {
    /// How a common error names the holder.
    pub const fn cause(self) -> Cause {
        use portwright_api::Holder as Named;
        Cause::Holder(match self {
            Holder::Leds => Named::Leds,
            Holder::Meter => Named::Meter,
            Holder::Button => Named::Button,
            Holder::HeaderUart => Named::HeaderUart,
            Holder::VSbu => Named::VSbu,
            Holder::Swd => Named::Swd,
            Holder::SwdCc => Named::SwdCc,
            Holder::Ucpd1 => Named::Ucpd1,
            Holder::Ucpd2 => Named::Ucpd2,
            Holder::PdSource => Named::PdSource,
            Holder::PlugSbu => Named::PlugSbu,
            Holder::PlugIo => Named::PlugIo,
            Holder::SbuUart => Named::SbuUart,
            Holder::SbuUsb => Named::SbuUsb,
            Holder::SbuI2c => Named::SbuI2c,
            Holder::HeaderI2c => Named::HeaderI2c,
            Holder::HeaderGpioH0 => Named::HeaderGpioH0,
            Holder::HeaderGpioH1H2 => Named::HeaderGpioH1H2,
            Holder::HeaderGpioH3 => Named::HeaderGpioH3,
            Holder::PlugCan => return Cause::PlugCan,
            Holder::HeaderCan => return Cause::HeaderCan,
            Holder::HeaderSwd => return Cause::HeaderSwd,
            Holder::HeaderSwdReset => return Cause::HeaderSwdReset,
        })
    }

    /// The holder in the API's own enum, for an error that carries one (`PdSourceError::InUse`). `None` for a function
    /// newer than that enum.
    pub const fn named(self) -> Option<portwright_api::Holder> {
        match self.cause() {
            Cause::Holder(named) => Some(named),
            _ => None,
        }
    }
}

/// Every holder, in the order of their claim bytes.
const HOLDERS: [Holder; 23] = [
    Holder::Leds,
    Holder::Meter,
    Holder::Button,
    Holder::HeaderUart,
    Holder::VSbu,
    Holder::Swd,
    Holder::SwdCc,
    Holder::Ucpd1,
    Holder::Ucpd2,
    Holder::PdSource,
    Holder::PlugSbu,
    Holder::PlugIo,
    Holder::SbuUart,
    Holder::SbuUsb,
    Holder::SbuI2c,
    Holder::HeaderI2c,
    Holder::HeaderGpioH0,
    Holder::HeaderGpioH1H2,
    Holder::HeaderGpioH3,
    Holder::PlugCan,
    Holder::HeaderCan,
    Holder::HeaderSwd,
    Holder::HeaderSwdReset,
];

/// A holder's byte in the claim table: 1-based, 0 is a free pin.
pub const fn claim_byte(holder: Holder) -> u8 {
    holder as u8 + 1
}

/// The holder with `byte` in the claim table.
pub const fn from_claim_byte(byte: u8) -> Option<Holder> {
    match byte.checked_sub(1) {
        Some(i) if (i as usize) < HOLDERS.len() => Some(HOLDERS[i as usize]),
        _ => None,
    }
}

/// The pins `holder` holds while it runs.
pub const fn holder_pins(holder: Holder) -> &'static [McuPin] {
    use GpioPort::*;
    // red and green: TIM16 / TIM17 (notes_b153b.md N12)
    const LEDS: &[McuPin] = &[pin(D, 0), pin(D, 1)];
    const METER: &[McuPin] = &[pin(A, 3), pin(B, 0)];
    const BUTTON: &[McuPin] = &[pin(A, 7)];
    const HEADER_BUS: &[McuPin] = &[pin(B, 3), pin(B, 4)];
    const UCPD1: &[McuPin] = &[pin(A, 8), pin(B, 15)];
    // CC2 and DBCC2 on A5 (`PLUG_CC1`), B5 on resistors (notes_b153b.md N4)
    const UCPD2: &[McuPin] = &[pin(D, 2), pin(D, 3)];
    // UCPD2's and `PLUG_RP_DA_EN`, the 12K Rp on B5
    const SWD_CC: &[McuPin] = &[pin(D, 2), pin(D, 3), pin(A, 15)];
    const H0: &[McuPin] = &[pin(B, 1)];
    const H3: &[McuPin] = &[pin(B, 5)];
    const HEADER_CAN: &[McuPin] = &[pin(B, 1), pin(B, 5)];
    // both level shifters' MCU side and the push-pull one's directions (notes_b153b.md N12): every function that
    // drives SBU sets the whole path
    const SBU_PATH: &[McuPin] = &[
        pin(A, 2),
        pin(B, 6),
        pin(B, 7),
        pin(B, 8),
        pin(B, 9),
        pin(B, 10),
        pin(B, 11),
        pin(B, 14),
    ];
    match holder {
        Holder::Leds => LEDS,
        Holder::Meter => METER,
        Holder::Button => BUTTON,
        Holder::HeaderUart | Holder::HeaderI2c | Holder::HeaderGpioH1H2 | Holder::HeaderSwd => {
            HEADER_BUS
        }
        Holder::Ucpd1 => UCPD1,
        Holder::Ucpd2 | Holder::PdSource => UCPD2,
        Holder::HeaderGpioH0 => H0,
        Holder::HeaderGpioH3 | Holder::HeaderSwdReset => H3,
        Holder::Swd
        | Holder::PlugSbu
        | Holder::SbuUart
        | Holder::SbuUsb
        | Holder::SbuI2c
        | Holder::PlugCan => SBU_PATH,
        Holder::HeaderCan => HEADER_CAN,
        Holder::SwdCc => SWD_CC,
        // no pins on this board: V_SBU select, A2 / B2
        Holder::VSbu | Holder::PlugIo => &[],
    }
}

/// The MCU pin -> holding function table: one byte per pin of GPIOA..F, 0 for a free pin.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Claims {
    held: [[u8; 16]; 6],
}

impl Default for Claims {
    fn default() -> Self {
        Claims::new()
    }
}

impl Claims {
    /// Every pin free.
    pub const fn new() -> Self {
        Claims { held: [[0; 16]; 6] }
    }

    /// What runs from boot on and holds its pins for good: the LEDs, the meter and button ADC pins, the header UART.
    pub const fn boot() -> Self {
        let mut c = Claims::new();
        let boot = [
            Holder::Leds,
            Holder::Meter,
            Holder::Button,
            Holder::HeaderUart,
        ];
        let mut i = 0;
        while i < boot.len() {
            let pins = holder_pins(boot[i]);
            let mut j = 0;
            while j < pins.len() {
                c.held[port_index(pins[j].port)][pins[j].pin as usize & 15] = claim_byte(boot[i]);
                j += 1;
            }
            i += 1;
        }
        c
    }

    /// Who holds `p`, `None` when it is free.
    pub fn holder(&self, p: McuPin) -> Option<Holder> {
        from_claim_byte(*self.held.get(port_index(p.port))?.get(p.pin as usize)?)
    }

    /// Whether `holder` holds a pin.
    pub fn holds_any(&self, holder: Holder) -> bool {
        let byte = claim_byte(holder);
        self.held.iter().flatten().any(|h| *h == byte)
    }

    /// `holder` takes all of its [pins](Holder::pins), or none of them when another function holds one: that one's
    /// holder is the error. Taking pins it already holds is fine.
    pub fn claim(&mut self, holder: Holder) -> Result<(), Holder> {
        for p in holder_pins(holder) {
            match self.holder(*p) {
                Some(other) if other != holder => return Err(other),
                _ => {}
            }
        }
        for p in holder_pins(holder) {
            self.held[port_index(p.port)][p.pin as usize & 15] = claim_byte(holder);
        }
        Ok(())
    }

    /// `holder` lets go of every pin it holds.
    pub fn release(&mut self, holder: Holder) {
        for port in self.held.iter_mut() {
            for h in port.iter_mut() {
                if *h == claim_byte(holder) {
                    *h = 0;
                }
            }
        }
    }
}

/// Bits of [Violations]: a pin state that fights itself on this board.
pub mod violation {
    /// Two of PB6, PB9, PB11 drive: all three reach the plug's SBU2.
    pub const TIED_SBU2: u8 = 1 << 0;
    /// Two of PB7, PB8, PB10 drive: all three reach the plug's SBU1.
    pub const TIED_SBU1: u8 = 1 << 1;
}

/// A set of [violation] bits.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Violations(pub u8);

impl Violations {
    /// Every rule `ports` breaks.
    pub fn of(ports: &Ports) -> Violations {
        let b = &ports[port_index(GpioPort::B)];
        let drivers = |pins: &[u8]| pins.iter().filter(|p| b.drives(**p)).count();
        let mut v = 0;
        if drivers(&[6, 9, 11]) > 1 {
            v |= violation::TIED_SBU2;
        }
        if drivers(&[7, 8, 10]) > 1 {
            v |= violation::TIED_SBU1;
        }
        Violations(v)
    }

    /// The reason of the lowest rule in the set, for `Refused { reason }`; `None` for no violation.
    pub fn reason(self) -> Option<Cause> {
        if self.0 & violation::TIED_SBU2 != 0 {
            Some(Cause::TiedSbu2Vt)
        } else if self.0 & violation::TIED_SBU1 != 0 {
            Some(Cause::TiedSbu1Vt)
        } else {
            None
        }
    }
}

/// What a host asks of a pin.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Change {
    /// `pin_set`: a mode and, for an output, the level (`None` keeps ODR as it is).
    Mode { mode: PinMode, level: Option<bool> },
    /// `pin_af`: alternate function 0..=7.
    Af(u8),
}

/// The register fields of one pin after a [Change], written by the firmware in this order: ODR, OTYPER, PUPDR,
/// AFR, MODER last, so an output never shows a stale level or type.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PinWrite {
    /// `Some` sets ODR.
    pub output: Option<bool>,
    pub open_drain: bool,
    pub pull: u8,
    /// `Some` sets AFR.
    pub af: Option<u8>,
    pub mode: u8,
}

impl PinWrite {
    /// `port` with the write applied to `pin`.
    pub fn apply(&self, pin: u8, port: &mut Port) {
        let one = 1u32 << pin;
        let two = 3u32 << (2 * pin);
        if let Some(high) = self.output {
            port.odr = if high {
                port.odr | one
            } else {
                port.odr & !one
            };
        }
        port.otyper = if self.open_drain {
            port.otyper | one
        } else {
            port.otyper & !one
        };
        port.pupdr = (port.pupdr & !two) | ((self.pull as u32 & 3) << (2 * pin));
        if let Some(af) = self.af {
            let shift = 4 * (pin as u32 % 8);
            let afr = if pin < 8 {
                &mut port.afrl
            } else {
                &mut port.afrh
            };
            *afr = (*afr & !(0xF << shift)) | ((af as u32 & 0xF) << shift);
        }
        port.moder = (port.moder & !two) | ((self.mode as u32 & 3) << (2 * pin));
    }
}

/// Why `debug` doesn't make a change.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Denied {
    /// `InvalidArgument { arg, reason }`.
    Invalid { arg: u8, reason: Cause },
    /// `Refused { reason }`.
    Refused(Cause),
    /// `InUse { by }`.
    InUse(Holder),
}

/// The write `change` takes on a pin whose registers are `now` (a mode keeps the AF bits, an AF keeps type and
/// pull). A mode from a newer host is an invalid argument.
pub fn plan(change: Change, now: &Port, pin: u8) -> Result<PinWrite, Denied> {
    match change {
        Change::Mode { mode, level } => {
            let (mode, open_drain, pull) = match mode {
                PinMode::Analog => (MODE_ANALOG, false, 0),
                PinMode::Input => (MODE_INPUT, false, 0),
                PinMode::InputPullUp => (MODE_INPUT, false, 1),
                PinMode::InputPullDown => (MODE_INPUT, false, 2),
                PinMode::PushPull => (MODE_OUTPUT, false, 0),
                PinMode::OpenDrain => (MODE_OUTPUT, true, 0),
                PinMode::OpenDrainPullUp => (MODE_OUTPUT, true, 1),
                #[allow(unreachable_patterns)] // a mode of a newer host
                _ => {
                    return Err(Denied::Invalid {
                        arg: 1,
                        reason: Cause::UnknownPinMode,
                    });
                }
            };
            Ok(PinWrite {
                output: level,
                open_drain,
                pull,
                af: None,
                mode,
            })
        }
        Change::Af(af) if af <= 7 => Ok(PinWrite {
            output: None,
            open_drain: now.open_drain(pin),
            pull: now.pull(pin),
            af: Some(af),
            mode: MODE_ALTERNATE,
        }),
        Change::Af(_) => Err(Denied::Invalid {
            arg: 1,
            reason: Cause::AfRange,
        }),
    }
}

/// Whether `change` of pin `p` may be made with the pins as `now` and the functions holding what `claims` says,
/// and the write it takes. See the module doc for the rules.
pub fn check(p: McuPin, change: Change, claims: &Claims, now: &Ports) -> Result<PinWrite, Denied> {
    check_by(p, change, claims, now, None)
}

/// [`check`] for a change `by` a function: a pin that function holds is neither refused nor in use for it.
pub fn check_by(
    p: McuPin,
    change: Change,
    claims: &Claims,
    now: &Ports,
    by: Option<Holder>,
) -> Result<PinWrite, Denied> {
    if p.pin > 15 {
        return Err(Denied::Invalid {
            arg: 0,
            reason: Cause::PinRange,
        });
    }
    if !bonded(p) {
        return Err(Denied::Invalid {
            arg: 0,
            reason: Cause::NotAPin,
        });
    }
    let holder = claims.holder(p);
    if holder.is_none() || holder != by {
        if let Some(reason) = refused(p) {
            return Err(Denied::Refused(reason));
        }
        if let Some(holder) = holder {
            return Err(Denied::InUse(holder));
        }
    }
    let port = port_index(p.port);
    let write = plan(change, &now[port], p.pin)?;
    let mut after = *now;
    write.apply(p.pin, &mut after[port]);
    let before = Violations::of(now).0;
    let new = Violations::of(&after).0 & !before;
    if let Some(reason) = Violations(new).reason() {
        return Err(Denied::Refused(reason));
    }
    Ok(write)
}

/// The register on the hub (U301) that `hub_write` refuses: STATUS/COMMAND (0xFF), whose reset and attach bits
/// take our own USB link down. `hub.recover` does that on purpose.
pub const HUB_REG_STATUS_COMMAND: u8 = 0xFF;

/// The 1 KiB blocks of the G0B1's peripheral space that hold a peripheral (base addresses from the STM32G0B1
/// memory map, as in stm32-metapac): `reg_read` reads only inside these, so it never hits a reserved address.
const PERIPHERAL_BLOCKS: &[u32] = &[
    // APB
    0x4000_0000, // TIM2
    0x4000_0400, // TIM3
    0x4000_0800, // TIM4
    0x4000_1000, // TIM6
    0x4000_1400, // TIM7
    0x4000_2000, // TIM14
    0x4000_2800, // RTC
    0x4000_2C00, // WWDG
    0x4000_3000, // IWDG
    0x4000_3800, // SPI2
    0x4000_3C00, // SPI3
    0x4000_4400, // USART2
    0x4000_4800, // USART3
    0x4000_4C00, // USART4
    0x4000_5000, // USART5
    0x4000_5400, // I2C1
    0x4000_5800, // I2C2
    0x4000_5C00, // USB
    0x4000_6400, // FDCAN1
    0x4000_6800, // FDCAN2
    0x4000_6C00, // CRS
    0x4000_7000, // PWR
    0x4000_7400, // DAC1
    0x4000_7800, // CEC
    0x4000_7C00, // LPTIM1
    0x4000_8000, // LPUART1
    0x4000_8400, // LPUART2
    0x4000_8800, // I2C3
    0x4000_9400, // LPTIM2
    0x4000_9800, // USB RAM (2 KiB)
    0x4000_9C00,
    0x4000_A000, // UCPD1
    0x4000_A400, // UCPD2
    0x4000_B000, // TAMP
    0x4000_B400, // FDCAN RAM
    0x4001_0000, // SYSCFG, VREFBUF, COMP
    0x4001_2400, // ADC1
    0x4001_2C00, // TIM1
    0x4001_3000, // SPI1
    0x4001_3800, // USART1
    0x4001_3C00, // USART6
    0x4001_4000, // TIM15
    0x4001_4400, // TIM16
    0x4001_4800, // TIM17
    0x4001_5800, // DBGMCU
    // AHB
    0x4002_0000, // DMA1
    0x4002_0400, // DMA2
    0x4002_0800, // DMAMUX
    0x4002_1000, // RCC
    0x4002_1800, // EXTI
    0x4002_2000, // FLASH
    0x4002_3000, // CRC
    // IOPORT
    0x5000_0000, // GPIOA
    0x5000_0400, // GPIOB
    0x5000_0800, // GPIOC
    0x5000_0C00, // GPIOD
    0x5000_1000, // GPIOE
    0x5000_1400, // GPIOF
];

/// Most words one `reg_read` answers.
pub const REG_READ_MAX_WORDS: u8 = 32;

/// Whether `reg_read(addr, words)` may read: word aligned, 1..=32 words, every word inside a block of
/// [PERIPHERAL_BLOCKS] (peripheral space only, never memory). A read of a data register can take what it reads
/// (a UART's RDR, an SPI FIFO): that is up to the host.
pub fn check_reg_read(addr: u32, words: u8) -> Result<(), Denied> {
    if words == 0 || words > REG_READ_MAX_WORDS {
        return Err(Denied::Invalid {
            arg: 1,
            reason: Cause::WordsRange,
        });
    }
    if !addr.is_multiple_of(4) {
        return Err(Denied::Invalid {
            arg: 0,
            reason: Cause::NotWordAligned,
        });
    }
    for i in 0..words as u32 {
        let Some(word) = addr.checked_add(4 * i) else {
            return Err(Denied::Refused(Cause::NotPeripheralSpace));
        };
        if !PERIPHERAL_BLOCKS.contains(&(word & !0x3FF)) {
            return Err(Denied::Refused(Cause::NoPeripheralAtAddress));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use GpioPort::*;

    fn set(mode: PinMode, level: Option<bool>) -> Change {
        Change::Mode { mode, level }
    }

    /// Applies a change as the firmware would, after [check] allowed it.
    fn apply(ports: &mut Ports, p: McuPin, change: Change) -> Result<(), Denied> {
        let write = check(p, change, &Claims::new(), ports)?;
        write.apply(p.pin, &mut ports[port_index(p.port)]);
        Ok(())
    }

    #[test]
    fn refused_pins_are_refused_whatever_the_mode() {
        let ports = reset_state();
        for p in [
            pin(F, 2),
            pin(C, 6),
            pin(C, 7),
            pin(A, 11),
            pin(A, 12),
            pin(A, 13),
            pin(A, 14),
            pin(C, 13),
            pin(F, 0),
            pin(F, 1),
            pin(B, 13),
            pin(C, 14),
            pin(C, 15),
            pin(A, 4),
            pin(A, 6),
            pin(A, 9),
            pin(A, 10),
            pin(A, 15),
            pin(B, 2),
            pin(B, 12),
            pin(A, 2),
            pin(B, 14),
            pin(B, 6),
            pin(B, 7),
            pin(B, 8),
            pin(B, 9),
            pin(B, 10),
            pin(B, 11),
        ] {
            for change in [
                set(PinMode::Analog, None),
                set(PinMode::PushPull, Some(true)),
                Change::Af(0),
            ] {
                assert!(
                    matches!(
                        check(p, change, &Claims::new(), &ports),
                        Err(Denied::Refused(_))
                    ),
                    "{p:?} {change:?}"
                );
            }
        }
    }

    #[test]
    fn free_pins_are_set() {
        let mut ports = reset_state();
        apply(&mut ports, pin(A, 5), set(PinMode::PushPull, Some(true))).unwrap();
        let a = &ports[0];
        assert_eq!(
            (a.mode(5), a.output(5), a.open_drain(5), a.pull(5)),
            (MODE_OUTPUT, true, false, 0)
        );
        apply(&mut ports, pin(A, 5), set(PinMode::InputPullDown, None)).unwrap();
        assert_eq!(
            (ports[0].mode(5), ports[0].pull(5), ports[0].output(5)),
            (MODE_INPUT, 2, true)
        );
        apply(&mut ports, pin(B, 15), Change::Af(4)).unwrap();
        assert_eq!((ports[1].mode(15), ports[1].af(15)), (MODE_ALTERNATE, 4));
        apply(&mut ports, pin(B, 5), Change::Af(3)).unwrap();
        assert_eq!(ports[1].af(5), 3);
        assert_eq!(ports[1].afrl, 3 << 20);
        assert_eq!(ports[1].afrh, 4 << 28);
        // PA13 / PA14 untouched by all of it
        assert_eq!(
            ports[0].moder & 0x3C00_0000,
            reset_state()[0].moder & 0x3C00_0000
        );
    }

    #[test]
    fn invalid_arguments() {
        let ports = reset_state();
        let c = Claims::new();
        let invalid = |r: Result<PinWrite, Denied>| matches!(r, Err(Denied::Invalid { .. }));
        assert!(invalid(check(
            pin(A, 16),
            set(PinMode::Input, None),
            &c,
            &ports
        )));
        assert!(invalid(check(
            pin(E, 3),
            set(PinMode::Input, None),
            &c,
            &ports
        )));
        assert!(invalid(check(
            pin(C, 0),
            set(PinMode::Input, None),
            &c,
            &ports
        )));
        assert!(invalid(check(
            pin(D, 4),
            set(PinMode::Input, None),
            &c,
            &ports
        )));
        assert!(invalid(check(pin(A, 5), Change::Af(8), &c, &ports)));
        assert!(check(pin(A, 5), Change::Af(7), &c, &ports).is_ok());
    }

    #[test]
    fn bonded_pins_are_the_44_of_the_package() {
        let n = PORTS
            .iter()
            .flat_map(|&port| (0..16).map(move |p| pin(port, p)))
            .filter(|p| bonded(*p))
            .count();
        assert_eq!(n, 44);
    }

    #[test]
    fn claims_at_boot() {
        let c = Claims::boot();
        // LED_RED / LED_GREEN (notes_b153b.md N12)
        assert_eq!(c.holder(pin(D, 0)), Some(Holder::Leds));
        assert_eq!(c.holder(pin(D, 1)), Some(Holder::Leds));
        assert_eq!(c.holder(pin(A, 3)), Some(Holder::Meter));
        assert_eq!(c.holder(pin(B, 0)), Some(Holder::Meter));
        assert_eq!(c.holder(pin(A, 7)), Some(Holder::Button));
        assert_eq!(c.holder(pin(B, 3)), Some(Holder::HeaderUart));
        assert_eq!(c.holder(pin(B, 4)), Some(Holder::HeaderUart));
        assert_eq!(c.holder(pin(B, 1)), None, "H0 is free");
        // PD3 is the plug CC's DBCC2
        assert_eq!(c.holder(pin(D, 3)), None);
        assert_eq!(c.holder(pin(A, 5)), None);
        assert_eq!(
            c.holder(pin(B, 10)),
            None,
            "SBU is free until a session takes it"
        );
        for (p, by) in [(pin(D, 1), Holder::Leds), (pin(B, 3), Holder::HeaderUart)] {
            assert_eq!(
                check(p, set(PinMode::Input, None), &c, &reset_state()),
                Err(Denied::InUse(by))
            );
        }
        for h in HOLDERS {
            assert_eq!(from_claim_byte(claim_byte(h)), Some(h));
            for p in holder_pins(h) {
                assert!(bonded(*p), "{h:?} {p:?}");
                let cc = h == Holder::SwdCc;
                let on_sbu = crate::sbu::HOLDERS.contains(&h) && !cc;
                assert_eq!(
                    matches!(refused(*p), Some(Cause::SbuDir | Cause::SbuShifter)),
                    on_sbu,
                    "{h:?} {p:?}"
                );
                let rp = cc && refused(*p) == Some(Cause::PlugRpDaEn);
                assert!(
                    on_sbu || rp || refused(*p).is_none(),
                    "{h:?} {p:?} is refused to `debug`"
                );
            }
        }
    }

    #[test]
    fn can_on_the_header_takes_h0_and_h3_only() {
        let mut c = Claims::boot();
        c.claim(Holder::HeaderCan).unwrap();
        assert_eq!(c.claim(Holder::HeaderGpioH0), Err(Holder::HeaderCan));
        assert_eq!(c.claim(Holder::HeaderGpioH3), Err(Holder::HeaderCan));
        assert_eq!(c.holder(pin(B, 3)), Some(Holder::HeaderUart));
        c.release(Holder::HeaderCan);
        assert_eq!(c, Claims::boot());
        c.claim(Holder::HeaderGpioH3).unwrap();
        assert_eq!(c.claim(Holder::HeaderCan), Err(Holder::HeaderGpioH3));
        assert_eq!(c.holder(pin(B, 1)), None, "nothing half taken");
    }

    #[test]
    fn every_holder_has_a_name_of_its_own() {
        for (i, a) in HOLDERS.iter().enumerate() {
            for b in &HOLDERS[i + 1..] {
                assert_ne!(a.cause(), b.cause(), "{a:?} {b:?}");
            }
        }
        assert_eq!(Holder::PlugCan.cause(), Cause::PlugCan);
    }

    #[test]
    fn claims_come_and_go() {
        let mut c = Claims::boot();
        c.claim(Holder::Swd).unwrap();
        assert_eq!(c.holder(pin(B, 10)), Some(Holder::Swd));
        c.claim(Holder::Swd).unwrap();
        assert_eq!(c.claim(Holder::PlugSbu), Err(Holder::Swd));
        c.release(Holder::Swd);
        assert_eq!(c.holder(pin(B, 10)), None);
        assert_eq!(
            c.holder(pin(B, 3)),
            Some(Holder::HeaderUart),
            "other holders keep theirs"
        );
        c.claim(Holder::Ucpd2).unwrap();
        c.claim(Holder::Swd).unwrap();
        assert_eq!(c.holder(pin(D, 2)), Some(Holder::Ucpd2));
        c.claim(Holder::Ucpd1).unwrap();
        assert_eq!(c.holder(pin(B, 15)), Some(Holder::Ucpd1));
    }

    #[test]
    fn one_function_at_a_time_has_the_plug_cc() {
        // the PD source, the CC drive of an SWD session, and a role: `debug.ucpd_role`'s or the plug sink's Rd
        let users = [Holder::PdSource, Holder::SwdCc, Holder::Ucpd2];
        for has in users {
            for asks in users.into_iter().filter(|u| *u != has) {
                let mut c = Claims::boot();
                c.claim(has).unwrap();
                let before = c;
                assert_eq!(c.claim(asks), Err(has), "{asks:?} while {has:?} has it");
                assert_eq!(c, before, "nothing changed");
                c.release(has);
                assert_eq!(c.claim(asks), Ok(()), "{asks:?} after {has:?}");
            }
        }
    }

    #[test]
    fn an_swd_session_runs_beside_every_user_of_the_plug_cc() {
        // without its CC drive then: a target whose SBU needs no debug accessory still answers
        for cc in [Holder::PdSource, Holder::Ucpd2, Holder::SwdCc] {
            let mut c = Claims::boot();
            c.claim(cc).unwrap();
            assert_eq!(c.claim(Holder::Swd), Ok(()), "{cc:?} first");
            let mut c = Claims::boot();
            c.claim(Holder::Swd).unwrap();
            assert_eq!(c.claim(cc), Ok(()), "{cc:?} second");
        }
    }

    #[test]
    fn the_plug_cc_pins_leave_the_leds_alone() {
        let mut c = Claims::boot();
        for h in [Holder::Ucpd2, Holder::PdSource, Holder::SwdCc] {
            c.claim(h).unwrap();
            assert_eq!(c.holder(pin(D, 2)), Some(h));
            assert_eq!(c.holder(pin(D, 3)), Some(h));
            assert_eq!(c.holder(pin(D, 0)), Some(Holder::Leds));
            c.release(h);
        }
    }

    #[test]
    fn a_function_changes_the_refused_pins_it_holds() {
        let mut c = Claims::boot();
        let sbu1 = pin(B, 10);
        let low = set(PinMode::OpenDrain, Some(false));
        let by = Some(Holder::PlugSbu);
        let refused = Err(Denied::Refused(Cause::SbuShifter));
        assert_eq!(check_by(sbu1, low, &c, &reset_state(), by), refused);
        c.claim(Holder::PlugSbu).unwrap();
        assert!(check_by(sbu1, low, &c, &reset_state(), by).is_ok());
        assert_eq!(check(sbu1, low, &c, &reset_state()), refused);
    }

    #[test]
    fn a_claim_is_all_or_nothing() {
        let mut c = Claims::new();
        c.claim(Holder::Ucpd2).unwrap();
        // a made-up overlap: Swd's pins are free, but take one of them first
        c.held[1][11] = claim_byte(Holder::Leds);
        assert_eq!(c.claim(Holder::Swd), Err(Holder::Leds));
        assert_eq!(c.holder(pin(B, 6)), None);
    }

    #[test]
    fn tied_pins_never_both_drive() {
        let mut ports = reset_state();
        let mut claims = Claims::boot();
        claims.claim(Holder::SbuUart).unwrap();
        let try_set = |ports: &mut Ports, p: McuPin, change: Change| {
            let w = check_by(p, change, &claims, ports, Some(Holder::SbuUart))?;
            w.apply(p.pin, &mut ports[port_index(p.port)]);
            Ok::<_, Denied>(())
        };
        for (driver, tied, cause) in [
            (9, [6, 11], Cause::TiedSbu2Vt),
            (8, [7, 10], Cause::TiedSbu1Vt),
        ] {
            try_set(&mut ports, pin(B, driver), Change::Af(4)).unwrap();
            for p in tied {
                for change in [
                    set(PinMode::OpenDrain, Some(false)),
                    set(PinMode::PushPull, Some(true)),
                    Change::Af(0),
                ] {
                    assert_eq!(
                        try_set(&mut ports, pin(B, p), change),
                        Err(Denied::Refused(cause)),
                        "PB{p} {change:?}"
                    );
                }
                try_set(&mut ports, pin(B, p), set(PinMode::InputPullUp, None)).unwrap();
            }
        }
    }

    #[test]
    fn an_old_violation_does_not_block_other_pins() {
        let mut ports = reset_state();
        // as if something outside debug had left PB7 and PB8 both driving
        apply_raw(&mut ports, pin(B, 7), set(PinMode::PushPull, Some(true)));
        apply_raw(&mut ports, pin(B, 8), set(PinMode::PushPull, Some(false)));
        apply(&mut ports, pin(A, 5), set(PinMode::PushPull, Some(true))).unwrap();
        // and fixing it is allowed
        let mut claims = Claims::new();
        claims.claim(Holder::SbuUart).unwrap();
        let input = set(PinMode::Input, None);
        check_by(pin(B, 8), input, &claims, &ports, Some(Holder::SbuUart))
            .unwrap()
            .apply(8, &mut ports[port_index(B)]);
        assert_eq!(Violations::of(&ports), Violations(0));
    }

    /// A write past every rule, as a running function does it.
    fn apply_raw(ports: &mut Ports, p: McuPin, change: Change) {
        let port = &mut ports[port_index(p.port)];
        plan(change, port, p.pin).unwrap().apply(p.pin, port);
    }

    #[test]
    fn every_violation_has_a_reason() {
        for bit in 0..2 {
            assert!(Violations(1 << bit).reason().is_some());
        }
        assert_eq!(Violations(0).reason(), None);
    }

    #[test]
    fn reset_state_is_rm0444s() {
        let r = reset_state();
        let a = &r[0];
        for p in 0..16 {
            match p {
                13 => assert_eq!(
                    (a.mode(p), a.pull(p), a.speed(p), a.af(p)),
                    (MODE_ALTERNATE, 1, 3, 0)
                ),
                14 => assert_eq!((a.mode(p), a.pull(p), a.speed(p)), (MODE_ALTERNATE, 2, 0)),
                _ => assert_eq!((a.mode(p), a.pull(p)), (MODE_ANALOG, 0)),
            }
        }
        assert!(
            r[1..]
                .iter()
                .all(|p| p.moder == 0xFFFF_FFFF && p.pupdr == 0)
        );
    }

    #[test]
    fn reg_read_only_in_peripherals() {
        assert!(check_reg_read(0x4000_A000, 8).is_ok()); // UCPD1
        assert!(check_reg_read(0x5000_0000, 10).is_ok()); // GPIOA
        assert!(check_reg_read(0x4000_9800, 32).is_ok()); // USB RAM, 2 KiB
        assert!(check_reg_read(0x4000_3FFC, 1).is_ok()); // last word of SPI3
        assert!(matches!(
            check_reg_read(0x4000_3FFC, 2),
            Err(Denied::Refused(_))
        )); // into the gap after SPI3
        assert!(matches!(
            check_reg_read(0x2000_0000, 1),
            Err(Denied::Refused(_))
        )); // SRAM
        assert!(matches!(
            check_reg_read(0x0800_0000, 1),
            Err(Denied::Refused(_))
        )); // flash
        assert!(matches!(
            check_reg_read(0x1FFF_7590, 1),
            Err(Denied::Refused(_))
        )); // UID: not a peripheral
        assert!(matches!(
            check_reg_read(0x5000_1800, 1),
            Err(Denied::Refused(_))
        )); // past GPIOF
        assert!(matches!(
            check_reg_read(0xFFFF_FFFC, 2),
            Err(Denied::Refused(_))
        ));
        assert!(matches!(
            check_reg_read(0x4000_A002, 1),
            Err(Denied::Invalid { .. })
        ));
        assert!(matches!(
            check_reg_read(0x4000_A000, 0),
            Err(Denied::Invalid { .. })
        ));
        assert!(matches!(
            check_reg_read(0x4000_A000, 33),
            Err(Denied::Invalid { .. })
        ));
    }
}
