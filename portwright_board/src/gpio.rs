//! The GPIO banks (API-15): `gpio[0]`, the plug's contacts, and `gpio[1]`, the header lines H0..H3, as MCU pins per
//! board [`Revision`]; the pin change a host's mode asks for, and the mode a pin's registers show.
//!
//! The plug pins are the plug's own contacts: `plug.orientation` does not move them. SBU1 / SBU2 are PA1 / PA0 on the
//! V_SBU side of the level shifter, which the firmware holds at 3.3 V. Rev A also has A2 / B2, PB13 / PB5 straight on
//! the plug (hw_b153a.md §5, §8); rev B has them on test pads only and PB5 is H3.
//!
//! The header lines are named as rev B's datasheet names them (J701 H0..H3: PB1, PB3, PB4, PB5). Rev A maps the names
//! to its header pins: H0 is IO9 (PA2, pin 3), H1 IO7 (PB3, pin 1), H2 IO8 (PB4, pin 2), H3 IO10 (PB12, pin 4).
//!
//! A pin out of analog mode is held by its [`BankPin::holder`], so an SWD session and the plug bank never drive the
//! same SBU line. H1 / H2 are `uart[1]`'s from boot: the bank takes them as `i2c[1]` does ([`crate::header`]).

use crate::Revision;
use crate::pins::{Holder, MODE_ALTERNATE, MODE_ANALOG, MODE_INPUT, MODE_OUTPUT, Port, port_index};
use portwright_api::{GpioPort, McuPin, PinMode};
use ww_gpio::{Mode, Pull, Speed};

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

    /// The bank's pins on a board of revision `rev`, by pin index.
    pub const fn pins(self, rev: Revision) -> &'static [BankPin] {
        match (self, rev) {
            (Bank::Plug, Revision::A) => &PLUG_A,
            (Bank::Plug, Revision::B) => &PLUG_B,
            (Bank::Header, Revision::A) => &HEADER_A,
            (Bank::Header, Revision::B) => &HEADER_B,
        }
    }

    /// Pin `index` of the bank, `None` past its end.
    pub fn pin(self, rev: Revision, index: u32) -> Option<&'static BankPin> {
        self.pins(rev).get(usize::try_from(index).ok()?)
    }

    /// The bank's IO level in mV, the `io_level` of `gpio[]`: VIO (`vio_mv`), the level of SBU1 / SBU2 and H1..H3.
    /// The bank's other pins (H0; A2 / B2 on rev A) stay at the MCU's 3.3 V, see [`BankPin::on_vio`].
    pub const fn io_level_mv(self, vio_mv: u16) -> u16 {
        vio_mv
    }
}

/// One pin of a bank.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct BankPin {
    /// The plug contact (`SBU1`, `SBU2`, `A2`, `B2`) or the header line (`H0`..`H3`).
    pub name: &'static str,
    pub mcu: McuPin,
    /// The function that holds the pin while it is out of analog mode.
    pub holder: Holder,
    /// The pin is at VIO (SBU1 / SBU2, H1..H3), else at the MCU's 3.3 V (H0, A2 / B2).
    pub on_vio: bool,
}

const fn bank_pin(name: &'static str, port: GpioPort, pin: u8, holder: Holder) -> BankPin {
    BankPin {
        name,
        mcu: McuPin { port, pin },
        holder,
        on_vio: true,
    }
}

/// A pin at the MCU's 3.3 V, whatever VIO is.
const fn mcu_pin(name: &'static str, port: GpioPort, pin: u8, holder: Holder) -> BankPin {
    BankPin {
        on_vio: false,
        ..bank_pin(name, port, pin, holder)
    }
}

const SBU1: BankPin = bank_pin("SBU1", GpioPort::A, 1, Holder::PlugSbu);
const SBU2: BankPin = bank_pin("SBU2", GpioPort::A, 0, Holder::PlugSbu);
const PLUG_A: [BankPin; 4] = [
    SBU1,
    SBU2,
    mcu_pin("A2", GpioPort::B, 13, Holder::PlugIo),
    mcu_pin("B2", GpioPort::B, 5, Holder::PlugIo),
];
const PLUG_B: [BankPin; 2] = [SBU1, SBU2];
const H1: BankPin = bank_pin("H1", GpioPort::B, 3, Holder::HeaderGpioH1H2);
const H2: BankPin = bank_pin("H2", GpioPort::B, 4, Holder::HeaderGpioH1H2);
const HEADER_A: [BankPin; 4] = [
    mcu_pin("H0", GpioPort::A, 2, Holder::HeaderGpioH0),
    H1,
    H2,
    bank_pin("H3", GpioPort::B, 12, Holder::HeaderGpioH3),
];
const HEADER_B: [BankPin; 4] = [
    mcu_pin("H0", GpioPort::B, 1, Holder::HeaderGpioH0),
    H1,
    H2,
    bank_pin("H3", GpioPort::B, 5, Holder::HeaderGpioH3),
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

/// Whether the holder of `holder`'s pins may let go of them: every one of them is analog in `ports`.
pub fn idle(holder: Holder, ports: &crate::pins::Ports, rev: Revision) -> bool {
    crate::pins::holder_pins(holder, rev)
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

    /// Every pin analog, V_SBU selected to 3.3 V (PD3 output high), as the firmware runs.
    fn running() -> Ports {
        let mut ports = [analog(); 6];
        let d = &mut ports[port_index(GpioPort::D)];
        d.moder = (d.moder & !(3 << 6)) | (1 << 6);
        d.odr |= 1 << 3;
        ports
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

    /// Whether `bank` has exactly the pins `want` on `rev`.
    fn pins(bank: Bank, rev: Revision, want: &[(&str, GpioPort, u8)]) -> bool {
        bank.pins(rev)
            .iter()
            .map(|p| (p.name, p.mcu.port, p.mcu.pin))
            .eq(want.iter().copied())
    }

    #[test]
    fn banks_are_the_documented_mcu_pins() {
        use GpioPort::*;
        assert!(pins(
            Bank::Plug,
            Revision::A,
            &[("SBU1", A, 1), ("SBU2", A, 0), ("A2", B, 13), ("B2", B, 5)]
        ));
        assert!(pins(
            Bank::Plug,
            Revision::B,
            &[("SBU1", A, 1), ("SBU2", A, 0)]
        ));
        // rev B: notes_b153b.md, MCU pin table; rev A: IO9, IO7, IO8, IO10
        assert!(pins(
            Bank::Header,
            Revision::B,
            &[("H0", B, 1), ("H1", B, 3), ("H2", B, 4), ("H3", B, 5)]
        ));
        assert!(pins(
            Bank::Header,
            Revision::A,
            &[("H0", A, 2), ("H1", B, 3), ("H2", B, 4), ("H3", B, 12)]
        ));
        for rev in [Revision::A, Revision::B] {
            for bank in [Bank::Plug, Bank::Header] {
                for p in bank.pins(rev) {
                    assert!(
                        crate::pins::holder_pins(p.holder, rev).contains(&p.mcu),
                        "{} not in its holder on {rev:?}",
                        p.name
                    );
                    assert_eq!(crate::pins::refused(p.mcu, rev), None, "{}", p.name);
                }
            }
            assert_eq!(Bank::Header.pin(rev, 4), None);
            assert_eq!(Bank::Plug.pin(rev, u32::MAX), None);
        }
        assert_eq!(Bank::at(1), Some(Bank::Header));
        assert_eq!(Bank::at(2), None);
    }

    #[test]
    fn header_pins_free_at_boot_are_the_banks() {
        let change = Change::Mode {
            mode: PinMode::PushPull,
            level: Some(true),
        };
        for rev in [Revision::A, Revision::B] {
            let mut claims = Claims::boot(rev);
            let mut ports = running();
            for i in [0, 3] {
                let p = Bank::Header.pin(rev, i).unwrap();
                claims.claim(p.holder).unwrap();
                set(&mut ports, p.mcu, change, &claims, p.holder).unwrap();
            }
            // H1 is uart[1]'s until the bank takes it
            let h1 = Bank::Header.pin(rev, 1).unwrap();
            assert_eq!(claims.claim(h1.holder), Err(Holder::HeaderUart), "{rev:?}");
            crate::header::take(&mut claims, h1.holder).unwrap();
            set(&mut ports, h1.mcu, change, &claims, h1.holder).unwrap();
            assert!(!idle(h1.holder, &ports, rev));
        }
    }

    #[test]
    fn rev_a_keeps_pb1_quiet_while_h1_drives() {
        // PB1 is tied to IO7 on rev A: the bank's H1 holds it, and debug can't drive it either
        let mut claims = Claims::boot(Revision::A);
        crate::header::take(&mut claims, Holder::HeaderGpioH1H2).unwrap();
        let pb1 = McuPin {
            port: GpioPort::B,
            pin: 1,
        };
        assert_eq!(claims.holder(pb1), Some(Holder::HeaderGpioH1H2));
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
        let mut claims = Claims::boot(Revision::A);
        claims.claim(Holder::PlugSbu).unwrap();
        let mut ports = running();
        let sbu1 = SBU1.mcu;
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
            set(&mut ports, sbu1, change, &claims, Holder::PlugSbu).unwrap();
            let port = &ports[port_index(sbu1.port)];
            assert_eq!((mode(port, sbu1.pin), pull(port, sbu1.pin)), (m, p));
        }
        assert!(idle(Holder::PlugSbu, &ports, Revision::A));
    }

    #[test]
    fn sbu_pins_are_refused_while_an_swd_session_holds_them() {
        let mut claims = Claims::boot(Revision::A);
        claims.claim(Holder::Swd).unwrap();
        let mut ports = running();
        let change = Change::Mode {
            mode: PinMode::PushPull,
            level: Some(false),
        };
        assert_eq!(claims.claim(Holder::PlugSbu), Err(Holder::Swd));
        assert_eq!(
            set(&mut ports, SBU1.mcu, change, &claims, Holder::PlugSbu),
            Err(Denied::InUse(Holder::Swd))
        );
        // and the other way round: a session can't start while the bank holds SBU
        let mut claims = Claims::boot(Revision::A);
        claims.claim(Holder::PlugSbu).unwrap();
        assert_eq!(claims.claim(Holder::Swd), Err(Holder::PlugSbu));
        // A2 / B2 don't touch SBU
        assert_eq!(claims.claim(Holder::PlugIo), Ok(()));
    }

    #[test]
    fn the_bank_holder_passes_where_debug_is_refused() {
        let mut claims = Claims::boot(Revision::A);
        claims.claim(Holder::PlugIo).unwrap();
        let ports = running();
        let change = Change::Mode {
            mode: PinMode::PushPull,
            level: Some(true),
        };
        let a2 = PLUG_A[2].mcu;
        assert_eq!(
            check(a2, change, &claims, &ports),
            Err(Denied::InUse(Holder::PlugIo))
        );
        assert!(check_by(a2, change, &claims, &ports, Some(Holder::PlugIo)).is_ok());
    }

    #[test]
    fn sbu_push_pull_needs_v_sbu_at_3v3() {
        let mut claims = Claims::boot(Revision::A);
        claims.claim(Holder::PlugSbu).unwrap();
        let mut ports = running();
        let d = &mut ports[port_index(GpioPort::D)];
        d.odr &= !(1 << 3);
        let change = Change::Mode {
            mode: PinMode::PushPull,
            level: Some(true),
        };
        assert!(matches!(
            set(&mut ports, SBU2.mcu, change, &claims, Holder::PlugSbu),
            Err(Denied::Refused(Cause::DirectWithoutVsbu))
        ));
    }

    #[test]
    fn idle_only_when_both_pins_are_analog() {
        let mut claims = Claims::boot(Revision::A);
        claims.claim(Holder::PlugSbu).unwrap();
        let mut ports = running();
        let input = Change::Mode {
            mode: PinMode::Input,
            level: None,
        };
        set(&mut ports, SBU2.mcu, input, &claims, Holder::PlugSbu).unwrap();
        assert!(!idle(Holder::PlugSbu, &ports, Revision::A));
        assert!(idle(Holder::PlugIo, &ports, Revision::A));
    }
}
