//! The GPIO banks (API-15): `gpio[0]`, the plug's contacts, and `gpio[1]`, the header lines H0..H3, as MCU pins; the
//! pin change a host's mode asks for, and the mode a pin's registers show.
//!
//! The plug pins are the plug's own contacts: `plug.orientation` does not move them. They take their modes from
//! [`crate::sbu::gpio::PlugBank`], since each has two ways to the MCU (notes_b153b.md N12); the bank names the pin that
//! reads the line's level, PB8 / PB9 behind the push-pull translators.
//!
//! The header lines are named as the datasheet names them (J701 H0..H3: PB1, PB3, PB4, PB5).
//!
//! A pin out of analog mode is held by its [`BankPin::holder`], so an SWD session and the plug bank never drive the
//! same SBU line. H1 / H2 are `uart[1]`'s from boot: the bank takes them as `i2c[1]` does ([`crate::header`]).

use crate::pins::{Holder, MODE_ALTERNATE, MODE_ANALOG, MODE_INPUT, MODE_OUTPUT, Port, port_index};
use portwright_api::{GpioPort, McuPin, PinMode};
use shrink_wrap::{MaxLen, RefVec};
use ww_gpio::{Mode, PinCapabilities, Pull, Speed};

const MODES: [Mode; 5] = [
    Mode::PushPullOutput,
    Mode::OpenDrainOutput,
    Mode::Input,
    Mode::HighZ,
    Mode::Analog,
];
const PULLS: [Pull; 3] = [Pull::None, Pull::Up, Pull::Down];
const SPEEDS: [Speed; 4] = [Speed::Slow, Speed::Medium, Speed::Fast, Speed::VeryFast];

/// The two banks, by their index in `gpio[]`.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Bank {
    Plug,
    Header,
}

impl Bank {
    /// The bank at `gpio[index]`.
    pub const fn at(index: u32) -> Option<Bank> {
        match index {
            0 => Some(Bank::Plug),
            1 => Some(Bank::Header),
            _ => None,
        }
    }

    /// The bank's name, `gpio[].name`.
    pub const fn name(self) -> &'static str {
        match self {
            Bank::Plug => "plug",
            Bank::Header => "header",
        }
    }

    /// The bank's pins, by pin index.
    pub const fn pins(self) -> &'static [BankPin] {
        match self {
            Bank::Plug => &PLUG,
            Bank::Header => &HEADER,
        }
    }

    /// Pin `index` of the bank, `None` past its end.
    pub fn pin(self, index: u32) -> Option<&'static BankPin> {
        self.pins().get(usize::try_from(index).ok()?)
    }

    /// The bank's IO level in mV, the `io_level` of `gpio[]`: VIO (`vio_mv`), the level of SBU1 / SBU2 and H1..H3.
    /// H0 stays at the MCU's 3.3 V, see [`BankPin::on_vio`].
    pub const fn io_level_mv(self, vio_mv: u16) -> u16 {
        vio_mv
    }
}

/// One pin of a bank.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BankPin {
    /// The plug contact (`SBU1`, `SBU2`) or the header line (`H0`..`H3`).
    pub name: &'static str,
    pub mcu: McuPin,
    /// The function that holds the pin while it is out of analog mode.
    pub holder: Holder,
    /// The pin is at VIO (SBU1 / SBU2, H1..H3), else at the MCU's 3.3 V (H0).
    pub on_vio: bool,
}

/// What `gpio[].pin[].capabilities` answers for `pin`.
pub fn capabilities(pin: &BankPin) -> PinCapabilities<'static> {
    PinCapabilities {
        modes: MaxLen::new_unchecked(RefVec::Slice { slice: &MODES }),
        pulls: MaxLen::new_unchecked(RefVec::Slice { slice: &PULLS }),
        speeds: MaxLen::new_unchecked(RefVec::Slice { slice: &SPEEDS }),
        events: true,
        name: MaxLen::new_unchecked(pin.name),
    }
}

const fn bank_pin(name: &'static str, mcu: McuPin, holder: Holder) -> BankPin {
    BankPin {
        name,
        mcu,
        holder,
        on_vio: true,
    }
}

const fn pb(pin: u8) -> McuPin {
    McuPin {
        port: GpioPort::B,
        pin,
    }
}

const PLUG: [BankPin; 2] = [
    bank_pin("SBU1", crate::sbu::SBU1_PP, Holder::PlugSbu),
    bank_pin("SBU2", crate::sbu::SBU2_PP, Holder::PlugSbu),
];
const HEADER: [BankPin; 4] = [
    BankPin {
        on_vio: false,
        ..bank_pin("H0", pb(1), Holder::HeaderGpioH0)
    },
    bank_pin("H1", crate::header::H1, Holder::HeaderGpioH1H2),
    bank_pin("H2", crate::header::H2, Holder::HeaderGpioH1H2),
    bank_pin("H3", pb(5), Holder::HeaderGpioH3),
];

/// The `debug` pin mode of a host's mode and pull; `None` where the pin has no such combination: a custom mode or
/// pull, a pull on a push-pull or analog pin, open drain with a pull-down.
pub fn pin_mode(mode: Mode, pull: Pull) -> Option<PinMode> {
    Some(match (mode, pull) {
        (Mode::PushPullOutput, Pull::None) => PinMode::PushPull,
        (Mode::OpenDrainOutput, Pull::None) => PinMode::OpenDrain,
        (Mode::OpenDrainOutput, Pull::Up) => PinMode::OpenDrainPullUp,
        (Mode::Input, Pull::None) => PinMode::Input,
        (Mode::Input, Pull::Up) => PinMode::InputPullUp,
        (Mode::Input, Pull::Down) => PinMode::InputPullDown,
        (Mode::HighZ | Mode::Analog, Pull::None) => PinMode::Analog,
        _ => return None,
    })
}

/// The mode a pin's registers show: an alternate function reads as `Custom(af)`.
pub fn mode(port: &Port, pin: u8) -> Mode {
    match port.mode(pin) {
        MODE_INPUT => Mode::Input,
        MODE_OUTPUT if port.open_drain(pin) => Mode::OpenDrainOutput,
        MODE_OUTPUT => Mode::PushPullOutput,
        MODE_ALTERNATE => Mode::Custom(ww_si::Index::new(port.af(pin))),
        _ => Mode::Analog,
    }
}

/// The pull a pin's registers show (PUPDR 3 is reserved and reads as `None`).
pub fn pull(port: &Port, pin: u8) -> Pull {
    match port.pull(pin) {
        1 => Pull::Up,
        2 => Pull::Down,
        _ => Pull::None,
    }
}

/// The drive strength a pin's registers show.
pub fn speed(port: &Port, pin: u8) -> Speed {
    match port.speed(pin) {
        0 => Speed::Slow,
        1 => Speed::Medium,
        2 => Speed::Fast,
        _ => Speed::VeryFast,
    }
}

/// The OSPEEDR value of a drive strength; `None` for a custom one.
pub fn speed_bits(speed: Speed) -> Option<u8> {
    Some(match speed {
        Speed::Slow => 0,
        Speed::Medium => 1,
        Speed::Fast => 2,
        Speed::VeryFast => 3,
        _ => return None,
    })
}

/// Whether a bank of the header may let go of `holder`'s pins: every one of them is analog in `ports`.
pub fn idle(holder: Holder, ports: &crate::pins::Ports) -> bool {
    crate::pins::holder_pins(holder)
        .iter()
        .all(|p| ports[port_index(p.port)].mode(p.pin) == MODE_ANALOG)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::{Change, Claims, Denied, Ports, check, check_by};
    use portwright_api::Cause;

    fn analog() -> Port {
        Port {
            moder: u32::MAX,
            otyper: 0,
            ospeedr: 0,
            pupdr: 0,
            odr: 0,
            afrl: 0,
            afrh: 0,
        }
    }

    /// Every pin analog.
    fn running() -> Ports {
        [analog(); 6]
    }

    fn set(
        ports: &mut Ports,
        p: McuPin,
        change: Change,
        claims: &Claims,
        by: Holder,
    ) -> Result<(), Denied> {
        let write = check_by(p, change, claims, ports, Some(by))?;
        write.apply(p.pin, &mut ports[port_index(p.port)]);
        Ok(())
    }

    #[test]
    fn banks_are_the_documented_mcu_pins() {
        let pins = |bank: Bank, want: &[(&str, u8)]| {
            bank.pins()
                .iter()
                .map(|p| (p.name, p.mcu))
                .eq(want.iter().map(|(name, n)| (*name, pb(*n))))
        };
        // notes_b153b.md, MCU pin table
        assert!(pins(Bank::Plug, &[("SBU1", 8), ("SBU2", 9)]));
        assert!(pins(
            Bank::Header,
            &[("H0", 1), ("H1", 3), ("H2", 4), ("H3", 5)]
        ));
        for bank in [Bank::Plug, Bank::Header] {
            for p in bank.pins() {
                assert!(
                    crate::pins::holder_pins(p.holder).contains(&p.mcu),
                    "{} not in its holder",
                    p.name
                );
            }
        }
        assert_eq!(Bank::Header.pin(4), None);
        assert_eq!(Bank::Plug.pin(u32::MAX), None);
        assert_eq!(Bank::at(1), Some(Bank::Header));
        assert_eq!(Bank::at(2), None);
    }

    #[test]
    fn header_pins_free_at_boot_are_the_banks() {
        let change = Change::Mode {
            mode: PinMode::PushPull,
            level: Some(true),
        };
        let mut claims = Claims::boot();
        let mut ports = running();
        for i in [0, 3] {
            let p = Bank::Header.pin(i).unwrap();
            claims.claim(p.holder).unwrap();
            set(&mut ports, p.mcu, change, &claims, p.holder).unwrap();
        }
        // H1 is uart[1]'s until the bank takes it
        let h1 = Bank::Header.pin(1).unwrap();
        assert_eq!(claims.claim(h1.holder), Err(Holder::HeaderUart));
        crate::header::take(&mut claims, h1.holder).unwrap();
        set(&mut ports, h1.mcu, change, &claims, h1.holder).unwrap();
        assert!(!idle(h1.holder, &ports));
    }

    #[test]
    fn modes_and_pulls_map_to_pin_modes() {
        assert_eq!(
            pin_mode(Mode::PushPullOutput, Pull::None),
            Some(PinMode::PushPull)
        );
        assert_eq!(
            pin_mode(Mode::OpenDrainOutput, Pull::Up),
            Some(PinMode::OpenDrainPullUp)
        );
        assert_eq!(
            pin_mode(Mode::Input, Pull::Down),
            Some(PinMode::InputPullDown)
        );
        assert_eq!(pin_mode(Mode::HighZ, Pull::None), Some(PinMode::Analog));
        assert_eq!(pin_mode(Mode::PushPullOutput, Pull::Up), None);
        assert_eq!(pin_mode(Mode::OpenDrainOutput, Pull::Down), None);
        assert_eq!(pin_mode(Mode::Analog, Pull::Up), None);
        assert_eq!(
            pin_mode(Mode::Custom(ww_si::Index::new(0)), Pull::None),
            None
        );
    }

    #[test]
    fn registers_read_back_as_the_mode_set() {
        let mut claims = Claims::boot();
        claims.claim(Holder::HeaderGpioH0).unwrap();
        let mut ports = running();
        let h0 = HEADER[0].mcu;
        for (m, p) in [
            (Mode::PushPullOutput, Pull::None),
            (Mode::OpenDrainOutput, Pull::Up),
            (Mode::Input, Pull::Down),
            (Mode::Analog, Pull::None),
        ] {
            let change = Change::Mode {
                mode: pin_mode(m, p).unwrap(),
                level: Some(true),
            };
            set(&mut ports, h0, change, &claims, Holder::HeaderGpioH0).unwrap();
            let port = &ports[port_index(h0.port)];
            assert_eq!((mode(port, h0.pin), pull(port, h0.pin)), (m, p));
        }
        assert!(idle(Holder::HeaderGpioH0, &ports));
    }

    #[test]
    fn sbu_pins_are_refused_while_an_swd_session_holds_them() {
        let mut claims = Claims::boot();
        claims.claim(Holder::Swd).unwrap();
        let mut ports = running();
        let change = Change::Mode {
            mode: PinMode::PushPull,
            level: Some(false),
        };
        assert_eq!(claims.claim(Holder::PlugSbu), Err(Holder::Swd));
        assert_eq!(
            set(
                &mut ports,
                crate::sbu::SBU1,
                change,
                &claims,
                Holder::PlugSbu
            ),
            Err(Denied::Refused(Cause::SbuShifter))
        );
        // and the other way round: a session can't start while the bank holds SBU
        let mut claims = Claims::boot();
        claims.claim(Holder::PlugSbu).unwrap();
        assert_eq!(claims.claim(Holder::Swd), Err(Holder::PlugSbu));
        // the header doesn't touch SBU
        assert_eq!(claims.claim(Holder::HeaderGpioH0), Ok(()));
    }

    #[test]
    fn the_bank_holder_passes_where_debug_is_refused() {
        let mut claims = Claims::boot();
        claims.claim(Holder::HeaderGpioH0).unwrap();
        let ports = running();
        let change = Change::Mode {
            mode: PinMode::PushPull,
            level: Some(true),
        };
        let h0 = HEADER[0].mcu;
        assert_eq!(
            check(h0, change, &claims, &ports),
            Err(Denied::InUse(Holder::HeaderGpioH0))
        );
        assert!(check_by(h0, change, &claims, &ports, Some(Holder::HeaderGpioH0)).is_ok());
    }

    #[test]
    fn idle_only_when_both_pins_are_analog() {
        let mut claims = Claims::boot();
        crate::header::take(&mut claims, Holder::HeaderGpioH1H2).unwrap();
        let mut ports = running();
        let input = Change::Mode {
            mode: PinMode::Input,
            level: None,
        };
        set(
            &mut ports,
            crate::header::H2,
            input,
            &claims,
            Holder::HeaderGpioH1H2,
        )
        .unwrap();
        assert!(!idle(Holder::HeaderGpioH1H2, &ports));
        assert!(idle(Holder::HeaderGpioH0, &ports));
    }
}
