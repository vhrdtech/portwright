//! Every check there is, in the order a run takes them: read-only, the MCU's own functions, what switches power, and
//! last whatever resets, updates or cuts off a board.
//!
//! A test of `verify_b153b.md` counts as done only when it was measured where that document says. A reading by the
//! board itself is a check with an id of its own, and `covers` names what it belongs to. What this runner cannot do is
//! in the list too, with the reason.

use std::fmt;
use std::time::Duration;

use super::checks::{self, Step};
use super::{Cx, Setup};

/// How far a check reaches, which is also the order of a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Stage {
    ReadOnly,
    Mcu,
    Power,
    /// Resets, updates or cuts off a board.
    Reset,
}

impl Stage {
    pub const ALL: [Stage; 4] = [Stage::ReadOnly, Stage::Mcu, Stage::Power, Stage::Reset];

    pub const fn name(self) -> &'static str {
        match self {
            Stage::ReadOnly => "read only",
            Stage::Mcu => "the microcontroller's own functions",
            Stage::Power => "switches power",
            Stage::Reset => "resets, updates or cuts off a board",
        }
    }
}

/// What carries a check out.
#[derive(Clone, Copy)]
pub enum How {
    Run(for<'c> fn(&'c mut Cx) -> Step<'c>),
    /// Defined, and not possible before this feature of the firmware is in.
    WaitsFor(&'static str),
    /// Not possible from here: what it needs.
    Needs(&'static str),
}

/// One check.
pub struct Check {
    pub id: &'static str,
    /// Test of `verify_b153b.md` or entry of FEATURES.md.
    pub covers: &'static str,
    pub what: &'static str,
    pub setups: &'static [Setup],
    pub stage: Stage,
    /// What it switches; empty for nothing.
    pub switches: &'static str,
    pub takes: Duration,
    /// Setups in which a failure can leave a board that only a hand brings back.
    pub hand_in: &'static [Setup],
    /// Feeds something: left out once a safety check failed, and the die temperature is read before and after it.
    pub power: bool,
    /// Parts on its current path, which the die sensor does not see; empty for none.
    pub heat: &'static str,
    /// Not to be cut short: a stop waits for its end.
    pub whole: bool,
    pub how: How,
}

use Setup::{Alone, Chain, Device};

const EVERY: &[Setup] = &[Alone, Chain, Device];
const OWN_BOARDS: &[Setup] = &[Alone, Chain];

const BASE: Check = Check {
    id: "",
    covers: "",
    what: "",
    setups: EVERY,
    stage: Stage::ReadOnly,
    switches: "",
    takes: Duration::from_secs(1),
    hand_in: &[],
    power: false,
    heat: "",
    whole: false,
    how: How::Needs(""),
};

const MCU: Check = Check {
    stage: Stage::Mcu,
    ..BASE
};

const POWER: Check = Check {
    stage: Stage::Power,
    power: true,
    ..BASE
};

const RESET: Check = Check {
    stage: Stage::Reset,
    ..BASE
};

const fn needs(covers: &'static str, what: &'static str, reason: &'static str) -> Check {
    Check {
        id: covers,
        covers,
        what,
        takes: Duration::ZERO,
        how: How::Needs(reason),
        ..BASE
    }
}

const fn waits(
    id: &'static str,
    covers: &'static str,
    what: &'static str,
    setups: &'static [Setup],
    feature: &'static str,
) -> Check {
    Check {
        id,
        covers,
        what,
        setups,
        how: How::WaitsFor(feature),
        ..POWER
    }
}

const FW_89: &str = "FW-89";

/// Current path of plug VBUS: the switch and both USB connectors.
const PLUG_PATH: &str = "power switch U601, connectors J401 and J501";

/// The checks, sorted by [Stage].
pub static CHECKS: &[Check] = &[
    Check {
        id: "temperature",
        covers: "API-12",
        what: "die temperature at the start; every power step is stopped at 70 °C or 25 °C above it",
        how: How::Run(checks::temperature),
        ..BASE
    },
    Check {
        id: "vdda",
        covers: "API-12",
        what: "VDDA as the MCU reads it; out of range stops every power step",
        how: How::Run(checks::vdda),
        ..BASE
    },
    Check {
        id: "identity",
        covers: "FW-105",
        what: "board revision and firmware answer as `pw info` shows them",
        how: How::Run(checks::identity),
        ..BASE
    },
    Check {
        id: "boot-record",
        covers: "FW-104",
        what: "boot page, cause of the last reset, number of boots",
        how: How::Run(checks::boot_record),
        ..BASE
    },
    Check {
        id: "calibration",
        covers: "FW-9",
        what: "whether the meter has a calibration, and its constants",
        how: How::Run(checks::calibration),
        ..BASE
    },
    Check {
        id: "sense-inputs",
        covers: "FW-98",
        what: "VBUS_IN, plug VBUS and current as the board reads them",
        how: How::Run(checks::sense_inputs),
        ..BASE
    },
    Check {
        id: "button-level",
        covers: "FW-4",
        what: "PA7 reads a released button (the other levels need a hand: UI-2)",
        how: How::Run(checks::button_level),
        ..BASE
    },
    Check {
        id: "HUB-1",
        covers: "HUB-1",
        what: "the hub is configured, and the computer lists it at 480 Mbit/s",
        how: How::Run(checks::hub_configured),
        ..BASE
    },
    Check {
        id: "network",
        covers: "API-21",
        what: "start page, refusal of a foreign web page, no default route through the dongle",
        takes: Duration::from_secs(5),
        how: How::Run(checks::network),
        ..BASE
    },
    Check {
        id: "serial-port",
        covers: "API-20",
        what: "the computer lists the serial port, which says that VIO is off and takes no SBU line",
        setups: OWN_BOARDS,
        takes: Duration::from_secs(2),
        how: How::Run(checks::serial_port),
        ..BASE
    },
    Check {
        id: "plug-cc",
        covers: "API-90",
        what: "the pull on the plug's CC fits what is on the plug, and is unknown while VBUS is off",
        how: How::Run(checks::plug_cc),
        ..BASE
    },
    Check {
        id: "setting-write",
        covers: "FW-104",
        what: "a setting is written to flash while the meter is read: it reads back, and the board does not reset",
        switches: "setting meter_window, put back",
        how: How::Run(checks::setting_write),
        ..MCU
    },
    Check {
        id: "button-action",
        covers: "API-13",
        what: "the button takes each action and `off` (what a press does needs a hand)",
        switches: "what a press of the button does, put back",
        how: How::Run(checks::button_action),
        ..MCU
    },
    Check {
        id: "data-switch",
        covers: "FW-96",
        what: "the plug's USB data switch takes both positions through the I/O expander",
        setups: &[Alone],
        switches: "plug USB data",
        how: How::Run(checks::data_switch),
        ..MCU
    },
    Check {
        id: "vio-levels",
        covers: "FW-81",
        what: "VIO reaches 1.2, 1.8 and 3.3 V and 0 V by the board's own supervision",
        setups: OWN_BOARDS,
        switches: "VIO",
        takes: Duration::from_secs(2),
        how: How::Run(checks::vio_levels),
        ..POWER
    },
    Check {
        id: "relay",
        covers: "FW-96",
        what: "the relay closes and opens, as the firmware reports it",
        setups: OWN_BOARDS,
        switches: "relay",
        heat: "relay U701",
        how: How::Run(checks::relay),
        ..POWER
    },
    Check {
        id: "header-vbus",
        covers: "FW-96",
        what: "header VBUS goes on and off, as the firmware reports it",
        setups: OWN_BOARDS,
        switches: "header VBUS at 5 V",
        heat: "header switch Q702, connector J701",
        takes: Duration::from_secs(2),
        how: How::Run(checks::header_vbus),
        ..POWER
    },
    Check {
        id: "plug-vbus",
        covers: "FW-98",
        what: "plug VBUS goes on and off, as the firmware reports it, with both voltages and the pull on the plug's CC",
        switches: "plug VBUS at 5 V",
        heat: PLUG_PATH,
        takes: Duration::from_secs(2),
        how: How::Run(checks::plug_vbus),
        ..POWER
    },
    Check {
        id: "plug-vbus-cycle",
        covers: "FW-32",
        what: "a VBUS cycle timed by the board ends with VBUS on",
        setups: &[Alone],
        switches: "plug VBUS at 5 V",
        heat: PLUG_PATH,
        takes: Duration::from_secs(2),
        how: How::Run(checks::plug_vbus_cycle),
        ..POWER
    },
    Check {
        id: "plug-off-after",
        covers: "API-89",
        what: "plug VBUS goes off by itself when the time set for it is over, and comes on again after that",
        setups: &[Alone],
        switches: "plug VBUS at 5 V",
        heat: PLUG_PATH,
        takes: Duration::from_secs(4),
        how: How::Run(checks::plug_off_after),
        ..POWER
    },
    Check {
        id: "device-current",
        covers: "FW-98",
        what: "current into the device on the plug over 5 s, and VBUS stays on",
        setups: &[Device],
        switches: "plug VBUS at 5 V",
        heat: PLUG_PATH,
        takes: Duration::from_secs(8),
        how: How::Run(checks::device_current),
        ..POWER
    },
    Check {
        id: "sbu-push-pull",
        covers: "FW-97",
        what: "both SBU lines driven high and low at VIO 1.2, 1.8 and 3.3 V, read back by the microcontroller",
        setups: &[Alone],
        switches: "VIO, SBU lines driven",
        takes: Duration::from_secs(2),
        how: How::Run(checks::sbu_push_pull),
        ..POWER
    },
    Check {
        id: "sbu-open-drain",
        covers: "FW-97",
        what: "pull-ups lift both SBU lines, one pulled low leaves the other high: seen through both level shifters",
        setups: &[Alone],
        switches: "VIO, SBU pull-ups, SBU lines driven low",
        takes: Duration::from_secs(2),
        how: How::Run(checks::sbu_open_drain),
        ..POWER
    },
    Check {
        id: "sbu-adc",
        covers: "FW-97",
        what: "voltage of both SBU lines at VIO 1.8 and 3.3 V, pull-ups on and off",
        setups: &[Alone],
        switches: "VIO, SBU pull-ups",
        takes: Duration::from_secs(2),
        how: How::Run(checks::sbu_adc),
        ..POWER
    },
    Check {
        id: "sbu-i2c-scan",
        covers: "FW-97",
        what: "an I2C scan at 400 kHz ends, native and flipped, at VIO 1.8 and 3.3 V",
        setups: &[Alone],
        switches: "VIO, SBU pull-ups, I2C on the SBU lines",
        takes: Duration::from_secs(4),
        how: How::Run(checks::sbu_i2c_scan),
        ..POWER
    },
    waits(
        "second-board-idcode",
        "RCPT-3",
        "SWD from the first board's plug to the second board's receptacle: the microcontroller's IDCODE, both \
         orientations",
        &[Chain],
        FW_89,
    ),
    Check {
        id: "device-data-cut",
        covers: "FW-96",
        what: "the USB device on the plug leaves when data is cut, and comes back",
        setups: &[Device],
        switches: "plug VBUS at 5 V, plug USB data",
        heat: PLUG_PATH,
        takes: Duration::from_secs(15),
        power: true,
        how: How::Run(checks::device_data_cut),
        ..RESET
    },
    Check {
        id: "second-board-start",
        covers: "FW-102",
        what: "the second board starts when the first one's plug VBUS goes on, and answers through its hub",
        setups: &[Chain],
        switches: "plug VBUS at 5 V: the second board's supply",
        heat: PLUG_PATH,
        takes: Duration::from_secs(10),
        power: true,
        how: How::Run(checks::second_board_start),
        ..RESET
    },
    Check {
        id: "second-board-data-cut",
        covers: "FW-96",
        what: "the second board leaves the computer when data is cut, comes back, and did not restart",
        setups: &[Chain],
        switches: "plug VBUS at 5 V, plug USB data",
        heat: PLUG_PATH,
        takes: Duration::from_secs(15),
        power: true,
        how: How::Run(checks::second_board_data_cut),
        ..RESET
    },
    Check {
        id: "restart",
        covers: "FW-105",
        what: "a restart: the board is back, one boot more, every output off as SYS-1 lists them, plug VBUS and VIO \
               as their settings say (in a chain the second board)",
        switches: "restarts a board",
        takes: Duration::from_secs(15),
        hand_in: &[Alone, Device],
        how: How::Run(checks::restart),
        ..RESET
    },
    Check {
        id: "crash-power-off",
        covers: "CORE-41",
        what: "a stack overflow, then a panic and a HardFault inside a log line, each with plug VBUS on: the time from \
               the call to the second board's end, 50 ms until the crash in it, and the crash record",
        setups: &[Chain],
        switches: "plug VBUS at 5 V, crashes the first board three times",
        heat: PLUG_PATH,
        takes: Duration::from_secs(40),
        hand_in: &[Chain],
        power: true,
        how: How::Run(checks::crash_power_off),
        ..RESET
    },
    Check {
        id: "hub-recover",
        covers: "API-17",
        what: "a reset of the hub: the link comes back, one recovery more (in a chain the second board)",
        switches: "resets a board's USB hub",
        takes: Duration::from_secs(15),
        hand_in: &[Alone, Device],
        how: How::Run(checks::hub_recover),
        ..RESET
    },
    Check {
        id: "firmware-update",
        covers: "FW-105",
        what: "an update to the image given with --image: settings and boot page stay (in a chain the second board)",
        switches: "writes a board's firmware",
        takes: Duration::from_secs(60),
        hand_in: &[Alone, Device],
        whole: true,
        how: How::Run(checks::firmware_update),
        ..RESET
    },
    needs(
        "PWR-1",
        "input current at the first power-up",
        "a bench supply",
    ),
    needs("PWR-2", "3.80 V and 3.30 V rails at 5 and 20 V", "a meter"),
    needs("PWR-3", "input diodes", "a bench supply and a meter"),
    needs(
        "MCU-1",
        "blank microcontroller in its ROM bootloader",
        "a board without firmware",
    ),
    needs(
        "MCU-2",
        "option bytes of the boot button",
        "a board without firmware",
    ),
    needs(
        "MCU-3",
        "NRST resets the microcontroller and the expander",
        "a fixture on TP203",
    ),
    needs("MCU-4", "calibration page", "the calibration of a fixture"),
    needs("UI-1", "LED colours", "eyes on the board"),
    needs(
        "UI-2",
        "all four levels of button and switch",
        "a hand on the button",
    ),
    needs(
        "HUB-2",
        "all four hub ports at high speed",
        "fixture devices on the ports",
    ),
    needs(
        "HUB-3",
        "data switch between plug and test points",
        "a fixture device on TP522 / TP523",
    ),
    needs("HUB-4", "VBUS_DET on TP301", "a meter"),
    needs("HUB-5", "hub reset time on TP302", "a scope"),
    needs("RCPT-1", "receptacle CC in both orientations", "a fixture"),
    needs(
        "RCPT-2",
        "PD contracts and the receptacle's voltage reading",
        "a PD source and a meter",
    ),
    needs(
        "RCPT-4..6",
        "over-voltage protection of the receptacle",
        "a fixture",
    ),
    needs(
        "PLUG-1..9",
        "plug CC, PD, over-voltage, release state and solder joints",
        "a fixture",
    ),
    needs(
        "VB-1",
        "drop to plug VBUS at 1 A, and the level when off",
        "a load and a meter",
    ),
    needs("VB-2", "PWR_EN_INHIBIT", "a fixture on J702"),
    needs("VB-3", "current calibration", "a load"),
    needs("VB-4", "plug voltage reading at 5 and 20 V", "a meter"),
    needs("VB-5", "hardware cut of plug VBUS (FW-76)", "a load"),
    needs("VB-6", "reverse power", "a supply and a load"),
    needs(
        "VB-7..8",
        "limits of the VBUS switch and the 22 V guard",
        "a bench",
    ),
    needs("VB-9", "reverse blocking", "a supply on the plug"),
    needs("SBU-1", "charge pump on TP904", "a meter"),
    needs("SBU-2", "VIO on TP903, loaded and discharged", "a meter"),
    needs(
        "SBU-3",
        "push-pull levels at the plug, received levels",
        "a fixture",
    ),
    needs("SBU-4", "I2C read at 400 kHz", "an I2C target on the plug"),
    needs("SBU-5", "2.2K of the pull-ups, none when off", "a fixture"),
    needs("SBU-6", "ADC on SBU at 0.5 and 1.5 V", "a fixture"),
    needs(
        "HDR-1..7",
        "header lines, limiter, relay contact and header VBUS under load",
        "a fixture",
    ),
    needs(
        "FW-116",
        "SWD on the header: IDCODE, reset and memtest at VIO 1.8 and 3.3 V",
        "an SWD target on J701",
    ),
    needs("SYS-1", "reset state with NRST held", "a fixture on TP203"),
    needs("SYS-2..3", "24 h soak and ESD", "a bench"),
    needs(
        "FW-77",
        "header VBUS goes off when VBUS changes by a PD contract",
        "a PD source",
    ),
    needs(
        "FW-100",
        "an interrupted update",
        "someone who can replug the board",
    ),
    needs("FW-103", "receptacle Rd at a warm reset", "a scope"),
    needs(
        "FW-104 crash",
        "crash loop, watchdog and debugger halt",
        "test images of the firmware",
    ),
    needs(
        "CLI-82",
        "first flash and boot button",
        "a board without firmware, and a hand",
    ),
    needs(
        "API-21 clients",
        "the API over WebSocket, browsers, Windows and macOS",
        "a desktop",
    ),
];

/// The check called `id`.
pub fn find(id: &str) -> Option<&'static Check> {
    CHECKS.iter().find(|c| c.id == id)
}

impl fmt::Debug for Check {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Check").field(&self.id).finish()
    }
}

impl Check {
    pub fn is_in(&self, setup: Setup) -> bool {
        self.setups.contains(&setup)
    }

    /// Whether it feeds something in `setup`: in a chain a check that restarts a board does it to the second one,
    /// which lives on the first one's plug VBUS.
    pub fn feeds(&self, setup: Setup) -> bool {
        self.power || (setup == Chain && self.stage == Stage::Reset)
    }

    /// What to ask the person at the board after this step; `None` when it loads no power path.
    pub fn heat_request(&self) -> Option<String> {
        (!self.heat.is_empty())
            .then(|| format!("someone at the board: check for heat: {}", self.heat))
    }

    /// Why no run can carry it out; `None` for a check that can run.
    pub fn cannot(&self) -> Option<String> {
        match self.how {
            How::WaitsFor(feature) => Some(format!("waits for {feature}")),
            How::Needs(what) => Some(format!("needs {what}")),
            How::Run(_) => None,
        }
    }

    /// Why a run in `setup` leaves it out; `None` for a check that runs.
    pub fn left_out(&self, setup: Setup, hands_on: bool) -> Option<String> {
        self.cannot().or_else(|| {
            (self.hand_in.contains(&setup) && !hands_on).then(|| {
                "a failure needs someone to replug the board: --hands-on runs it".to_owned()
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn ids_are_unique_and_the_order_is_by_stage() {
        let ids: HashSet<_> = CHECKS.iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), CHECKS.len());
        let runs: Vec<Stage> = CHECKS
            .iter()
            .filter(|c| matches!(c.how, How::Run(_)))
            .map(|c| c.stage)
            .collect();
        assert!(runs.is_sorted());
    }

    #[test]
    fn nothing_feeds_a_phone_but_plug_vbus() {
        for c in CHECKS.iter().filter(|c| c.is_in(Device)) {
            for word in ["VIO", "pull-up", "SBU", "header", "relay"] {
                assert!(!c.switches.contains(word), "{} switches {word}", c.id);
            }
            assert!(!matches!(c.how, How::WaitsFor(_)), "{}", c.id);
        }
    }

    #[test]
    fn power_is_marked_where_vbus_is_switched() {
        for c in CHECKS.iter().filter(|c| c.switches.contains("VBUS")) {
            assert!(c.power, "{}", c.id);
            assert!(c.heat_request().is_some(), "{}", c.id);
        }
    }
}
