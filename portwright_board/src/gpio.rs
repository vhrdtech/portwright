//! The plug GPIO bank, `gpio[0]` (API-15): the plug's SBU1, SBU2, A2 and B2 contacts as MCU pins, the pin change a
//! host's mode asks for, and the mode a pin's registers show.
//!
//! The pins are the plug's own contacts: `plug.orientation` does not move them. SBU1 / SBU2 are PA1 / PA0 on the
//! V_SBU side of the level shifter, which the firmware holds at 3.3 V; A2 / B2 are PB13 / PB5, straight on the plug
//! (hw_b153a.md §5, §8). A pin out of analog mode is held by [`Holder::PlugSbu`] or [`Holder::PlugIo`], so an SWD
//! session and the bank never drive the same SBU line.

use crate::pins::{Holder, MODE_ALTERNATE, MODE_ANALOG, MODE_INPUT, MODE_OUTPUT, Port, port_index};
use portwright_api::{GpioPort, McuPin, PinMode};
use ww_gpio::{Mode, Pull, Speed};

/// One pin of the plug bank.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct PlugPin {
    /// The plug contact: `SBU1`, `SBU2`, `A2`, `B2`.
    pub name: &'static str,
    pub mcu: McuPin,
    /// The function that holds the pin while it is out of analog mode.
    pub holder: Holder,
}

const fn plug_pin(name: &'static str, port: GpioPort, pin: u8, holder: Holder) -> PlugPin {
    PlugPin {
        name,
        mcu: McuPin { port, pin },
        holder,
    }
}

/// The plug bank, by pin index.
pub const PLUG: [PlugPin; 4] = [
    plug_pin("SBU1", GpioPort::A, 1, Holder::PlugSbu),
    plug_pin("SBU2", GpioPort::A, 0, Holder::PlugSbu),
    plug_pin("A2", GpioPort::B, 13, Holder::PlugIo),
    plug_pin("B2", GpioPort::B, 5, Holder::PlugIo),
];

/// The plug bank's IO level in mV: V_SBU at 3.3 V for SBU1 / SBU2, the MCU's 3.3 V for A2 / B2.
pub const PLUG_IO_LEVEL_MV: u16 = 3300;

/// Pin `index` of the plug bank.
pub fn plug(index: u32) -> Option<&'static PlugPin> {
    PLUG.get(usize::try_from(index).ok()?)
}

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
pub fn idle(holder: Holder, ports: &crate::pins::Ports) -> bool {
    holder
        .pins()
        .iter()
        .all(|p| ports[port_index(p.port)].mode(p.pin) == MODE_ANALOG)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pins::{Change, Claims, Denied, Ports, check, check_by};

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

    #[test]
    fn plug_pins_are_the_documented_mcu_pins() {
        let names: [(&str, GpioPort, u8); 4] = PLUG.map(|p| (p.name, p.mcu.port, p.mcu.pin));
        assert_eq!(
            names,
            [
                ("SBU1", GpioPort::A, 1),
                ("SBU2", GpioPort::A, 0),
                ("A2", GpioPort::B, 13),
                ("B2", GpioPort::B, 5)
            ]
        );
        for p in PLUG {
            assert!(
                p.holder.pins().contains(&p.mcu),
                "{} not in its holder",
                p.name
            );
        }
        assert_eq!(plug(4), None);
        assert_eq!(plug(u32::MAX), None);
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
        claims.claim(Holder::PlugSbu).unwrap();
        let mut ports = running();
        let sbu1 = PLUG[0].mcu;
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
        assert!(idle(Holder::PlugSbu, &ports));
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
            set(&mut ports, PLUG[0].mcu, change, &claims, Holder::PlugSbu),
            Err(Denied::InUse(Holder::Swd))
        );
        // and the other way round: a session can't start while the bank holds SBU
        let mut claims = Claims::boot();
        claims.claim(Holder::PlugSbu).unwrap();
        assert_eq!(claims.claim(Holder::Swd), Err(Holder::PlugSbu));
        // A2 / B2 don't touch SBU
        assert_eq!(claims.claim(Holder::PlugIo), Ok(()));
    }

    #[test]
    fn the_bank_holder_passes_where_debug_is_refused() {
        let mut claims = Claims::boot();
        claims.claim(Holder::PlugIo).unwrap();
        let ports = running();
        let change = Change::Mode {
            mode: PinMode::PushPull,
            level: Some(true),
        };
        let a2 = PLUG[2].mcu;
        assert_eq!(
            check(a2, change, &claims, &ports),
            Err(Denied::InUse(Holder::PlugIo))
        );
        assert!(check_by(a2, change, &claims, &ports, Some(Holder::PlugIo)).is_ok());
    }

    #[test]
    fn sbu_push_pull_needs_v_sbu_at_3v3() {
        let mut claims = Claims::boot();
        claims.claim(Holder::PlugSbu).unwrap();
        let mut ports = running();
        let d = &mut ports[port_index(GpioPort::D)];
        d.odr &= !(1 << 3);
        let change = Change::Mode {
            mode: PinMode::PushPull,
            level: Some(true),
        };
        assert!(matches!(
            set(&mut ports, PLUG[1].mcu, change, &claims, Holder::PlugSbu),
            Err(Denied::Refused(r)) if r.contains("V_SBU")
        ));
    }

    #[test]
    fn idle_only_when_both_pins_are_analog() {
        let mut claims = Claims::boot();
        claims.claim(Holder::PlugSbu).unwrap();
        let mut ports = running();
        let input = Change::Mode {
            mode: PinMode::Input,
            level: None,
        };
        set(&mut ports, PLUG[1].mcu, input, &claims, Holder::PlugSbu).unwrap();
        assert!(!idle(Holder::PlugSbu, &ports));
        assert!(idle(Holder::PlugIo, &ports));
    }
}
