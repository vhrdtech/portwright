//! Every step of the production test, in the order a run takes them. The order comes from `verify_b153b.md`: joints
//! and supplies before firmware, faults after everything they could spoil.
//!
//! A step names its limits where it applies them ([super::steps]). A limit nobody has decided is in [Step::open]: the
//! value is measured and kept, never judged. What this version cannot test is in [Step::left_out], or the whole step
//! waits ([How::WaitsFor]).

use std::fmt;

use super::Cx;
use super::steps::{self, Work};

/// What a step finds, and what it leaves to the next one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Start {
    /// Everything of the jig is off.
    Off,
    /// The board runs from 5 V at its receptacle and answers, with its outputs as after its start.
    On,
}

/// What a failure means for the rest of the test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IfFailed {
    /// The other steps still tell something.
    GoOn,
    /// Nothing after it can work.
    End,
    /// Power could do harm: everything stays off, and nobody is to connect the board to anything.
    Unsafe,
}

/// What carries a step out.
#[derive(Clone, Copy)]
pub enum How {
    Run(for<'c> fn(&'c mut Cx) -> Work<'c>),
    /// Defined, and not possible before this is there.
    WaitsFor(&'static str),
}

/// A part of a step that is not carried out yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Part {
    pub what: &'static str,
    pub waits_for: &'static str,
}

/// One step.
pub struct Step {
    pub id: &'static str,
    /// Test of `verify_b153b.md`.
    pub covers: &'static str,
    /// For the person at the jig.
    pub title: &'static str,
    pub what: &'static str,
    pub start: Start,
    pub if_failed: IfFailed,
    /// Not to be cut short: a stop waits for its end.
    pub whole: bool,
    pub how: How,
    pub left_out: &'static [Part],
    /// Limits still to be decided.
    pub open: &'static [&'static str],
}

impl fmt::Debug for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Step").field(&self.id).finish()
    }
}

impl Step {
    pub fn waits_for(&self) -> Option<&'static str> {
        match self.how {
            How::Run(_) => None,
            How::WaitsFor(what) => Some(what),
        }
    }
}

const FW_9: &str = "FW-9, the calibration of the power meter";
const EXPANDER: &str = "a readout of the I/O expander's inputs in the firmware API";

const BASE: Step = Step {
    id: "",
    covers: "",
    title: "",
    what: "",
    start: Start::On,
    if_failed: IfFailed::GoOn,
    whole: false,
    how: How::WaitsFor(""),
    left_out: &[],
    open: &[],
};

const UNPOWERED: Step = Step {
    start: Start::Off,
    ..BASE
};

const SAFETY: Step = Step {
    if_failed: IfFailed::Unsafe,
    ..UNPOWERED
};

/// The steps, in the order of a run.
pub static STEPS: &[Step] = &[
    Step {
        id: "PLUG-7",
        covers: "PLUG-7",
        title: "Solder joints of the plug",
        what: "every plug contact with a test point behind it below 10 ohm, and the voltage of each one alone",
        how: How::Run(steps::plug_joints),
        open: &["voltage or resistance from which two contacts count as shorted"],
        ..SAFETY
    },
    Step {
        id: "PWR-1",
        covers: "PWR-1",
        title: "First power",
        what: "5 V at the receptacle, limited to 100 mA: the supply must not reach its limit",
        how: How::Run(steps::first_power),
        open: &["input current 500 ms after power is on"],
        ..SAFETY
    },
    Step {
        id: "PWR-2",
        covers: "PWR-2",
        title: "Supply voltages",
        what: "3.80 V and 3.30 V rails at 5 and 20 V",
        how: How::Run(steps::rails),
        open: &["input current at 20 V"],
        ..SAFETY
    },
    Step {
        id: "MCU-1",
        covers: "MCU-1",
        title: "Write the firmware",
        what: "the bootloader shows up behind the hub, the firmware is written and starts",
        if_failed: IfFailed::End,
        whole: true,
        how: How::Run(steps::firmware),
        open: &["voltage of the receptacle's CC1 with a default Rp"],
        ..UNPOWERED
    },
    Step {
        id: "MCU-2",
        covers: "MCU-2",
        title: "Boot button",
        what: "a reset with the button held starts the bootloader, without it the firmware",
        how: How::Run(steps::boot_button),
        ..BASE
    },
    Step {
        id: "MCU-3",
        covers: "MCU-3",
        title: "Reset",
        what: "NRST restarts the microcontroller and switches the I/O expander's outputs off",
        how: How::Run(steps::reset_line),
        ..BASE
    },
    Step {
        id: "HUB-1",
        covers: "HUB-1",
        title: "USB hub",
        what: "the hub is on USB with 480 Mbit/s",
        how: How::Run(steps::hub),
        ..BASE
    },
    Step {
        id: "HUB-2",
        covers: "HUB-2",
        title: "USB ports",
        what: "a high-speed device on each of ports 2 to 4 gives 1 MiB back",
        how: How::Run(steps::hub_ports),
        ..BASE
    },
    Step {
        id: "HUB-3",
        covers: "HUB-3",
        title: "USB data switch",
        what: "cut, the device leaves the plug and the pads are connected; connected, the other way round",
        how: How::Run(steps::data_cut),
        ..BASE
    },
    Step {
        id: "HUB-4",
        covers: "HUB-4",
        title: "USB power detection",
        what: "TP301 at 5 V, at 20 V and with power from the plug only",
        how: How::Run(steps::hub_vbus),
        ..BASE
    },
    Step {
        id: "HUB-5",
        covers: "HUB-5",
        title: "Start of the USB hub",
        what: "the hub's reset on TP302 rises once, 15 to 30 ms after the 3.3 V rail",
        how: How::Run(steps::hub_reset),
        left_out: &[Part {
            what: "TP302 below 0.3 V while PC13 is low, and high again",
            waits_for: "a hold of the hub's reset in the firmware API: debug.pin_set refuses PC13",
        }],
        ..UNPOWERED
    },
    Step {
        id: "RCPT-1",
        covers: "RCPT-1",
        title: "Computer side, cable detection",
        what: "Rp of 0.5, 1.5 and 3 A on either CC contact is read on that contact",
        how: How::Run(steps::receptacle_cc),
        ..BASE
    },
    Step {
        id: "RCPT-2",
        covers: "RCPT-2",
        title: "Computer side, voltage",
        what: "the board's reading of the receptacle's VBUS at 5, 9, 15 and 20 V",
        how: How::Run(steps::receptacle_volts),
        left_out: &[
            Part {
                what: "reading within 1 % of the jig's meter",
                waits_for: FW_9,
            },
            Part {
                what: "PD contracts of 9, 15 and 20 V; the jig supplies these voltages without a contract",
                waits_for: "a request for a PD voltage in the firmware API",
            },
        ],
        ..BASE
    },
    Step {
        id: "RCPT-3",
        covers: "RCPT-3",
        title: "Computer side, debug lines",
        what: "a debug probe on the receptacle's SBU contacts gets the microcontroller's IDCODE",
        how: How::Run(steps::receptacle_swd),
        open: &["the IDCODE to expect"],
        ..BASE
    },
    Step {
        id: "PLUG-1",
        covers: "PLUG-1",
        title: "Start from the plug",
        what: "without power Rd is on A5 only; with 5 V on the plug the board starts",
        how: How::Run(steps::dead_battery),
        ..UNPOWERED
    },
    Step {
        id: "PLUG-2",
        covers: "PLUG-2",
        title: "Device side, cable detection",
        what: "Rd and the Rp of 3 A on A5, nothing on B5",
        how: How::Run(steps::plug_cc),
        left_out: &[Part {
            what: "Rd and Rp on B5, and its voltage as the board reads it",
            waits_for: "the modes of CC2 in the firmware API",
        }],
        open: &["resistance from which B5 counts as open, tolerance of the Rp"],
        ..BASE
    },
    Step {
        id: "PLUG-3",
        covers: "PLUG-3",
        title: "Device side, cable marker",
        what: "Ra on B5 with pad 1 of JP201 high, gone with it low",
        how: How::Run(steps::plug_ra),
        left_out: &[Part {
            what: "Rd on B5 still works afterwards",
            waits_for: "the modes of CC2 in the firmware API",
        }],
        open: &["tolerance of the Ra of about 1.1 kohm"],
        ..BASE
    },
    Step {
        id: "PLUG-4",
        covers: "PLUG-4",
        title: "Device side, power contract",
        what: "a PD sink on the plug gets a contract of 5 V",
        how: How::Run(steps::pd_source),
        left_out: &[Part {
            what: "contract of 5 V as a sink",
            waits_for: "a PD sink on the plug in the firmware",
        }],
        ..BASE
    },
    Step {
        id: "SBU-1",
        covers: "SBU-1",
        title: "Signal lines, charge pump",
        what: "TP904 while it runs and stopped",
        how: How::Run(steps::charge_pump),
        open: &["level of TP904 stopped, about 3.5 V"],
        ..BASE
    },
    Step {
        id: "SBU-2",
        covers: "SBU-2",
        title: "Signal lines, supply",
        what: "VIO at 1.2, 1.8 and 3.3 V, with 20 mA both ways, and off",
        how: How::Run(steps::vio),
        left_out: &[Part {
            what: "VIO as the board reads it, within 20 mV",
            waits_for: "VIO_S in the firmware API",
        }],
        open: &["movement of VIO with 20 mA: 50 mV is provisional"],
        ..BASE
    },
    Step {
        id: "SBU-3",
        covers: "SBU-3",
        title: "Signal lines, send and receive",
        what: "both SBU lines drive and read at 1.2, 1.8 and 3.3 V",
        how: How::Run(steps::push_pull),
        ..BASE
    },
    Step {
        id: "SBU-4",
        covers: "SBU-4",
        title: "Signal lines, I2C",
        what: "a read at 400 kHz, either way round, at 1.8 and 3.3 V",
        how: How::Run(steps::i2c),
        ..BASE
    },
    Step {
        id: "SBU-5",
        covers: "SBU-5",
        title: "Signal lines, pull-ups",
        what: "2.2 kohm to VIO on both SBU lines when on, nothing when off",
        how: How::Run(steps::pull_ups),
        left_out: &[Part {
            what: "the microcontroller's own pull-ups on PB10 and PB11",
            waits_for: "MCU_PU_EN in the firmware API",
        }],
        ..BASE
    },
    Step {
        id: "SBU-6",
        covers: "SBU-6",
        title: "Signal lines, voltage",
        what: "the board's reading of 0.5 and 1.5 V on both SBU lines",
        how: How::Run(steps::adc),
        ..BASE
    },
    Step {
        id: "HDR-1",
        covers: "HDR-1",
        title: "Header lines",
        what: "H1 to H3 at 1.8 and 3.3 V, H0 at 3.3 V: drive and read; H0's voltage reading at 1.0 and 2.5 V",
        how: How::Run(steps::lines),
        left_out: &[Part {
            what: "the 1.8 kohm pull-ups of H1 to H3",
            waits_for: "MCU_PU_EN in the firmware API",
        }],
        open: &["levels H0 to H3 drive"],
        ..BASE
    },
    Step {
        id: "HDR-3",
        covers: "HDR-3",
        title: "Header lines without power",
        what: "3.3 V on a header line does not reach the 3.3 V rail of a board that is off",
        how: How::Run(steps::unpowered),
        ..UNPOWERED
    },
    Step {
        id: "HDR-4",
        covers: "HDR-4",
        title: "Relay",
        what: "conducts when on, above 1 Mohm at 20 V when off",
        how: How::Run(steps::relay),
        open: &["on-resistance at 100 mA"],
        ..BASE
    },
    Step {
        id: "HDR-5",
        covers: "HDR-5",
        title: "Power on the header",
        what: "J701.10 on with 100 mA and off, at 5 and 20 V, and the voltage of its transistor's gate",
        how: How::Run(steps::header_vbus),
        open: &["time the gate takes"],
        ..BASE
    },
    Step {
        id: "HDR-6",
        covers: "HDR-6",
        title: "Extension line",
        what: "PA1 drives and reads J702.1",
        how: How::Run(steps::pd_io),
        left_out: &[Part {
            what: "voltage reading of 1.0 V within 20 mV",
            waits_for: "an ADC channel on PA1 in the firmware API",
        }],
        open: &["levels PA1 drives"],
        ..BASE
    },
    Step {
        id: "VB-1",
        covers: "VB-1",
        title: "Power on the plug",
        what: "plug VBUS on with 1 A, and off",
        how: How::Run(steps::switch),
        open: &[
            "drop at 1 A: 0.3 V is provisional",
            "rise time",
            "voltage of J702.5",
        ],
        ..BASE
    },
    Step {
        id: "VB-2",
        covers: "VB-2",
        title: "Power lock of the extension",
        what: "J702.2 high switches plug VBUS off, released it comes back",
        how: How::Run(steps::inhibit),
        ..BASE
    },
    Step {
        id: "VB-3",
        covers: "VB-3",
        title: "Current reading",
        what: "0 and 2.5 A at 5 and 20 V, and 1 A from the plug to the computer side, which reads negative",
        how: How::Run(steps::current),
        left_out: &[Part {
            what: "accuracy after calibration",
            waits_for: FW_9,
        }],
        open: &["offset and gain a board may have before calibration"],
        ..BASE
    },
    Step {
        id: "VB-4",
        covers: "VB-4",
        title: "Voltage reading of the plug",
        what: "the board's reading of plug VBUS at 5 and 20 V",
        how: How::Run(steps::plug_volts),
        left_out: &[Part {
            what: "reading within 1 % of the jig's meter",
            waits_for: FW_9,
        }],
        ..BASE
    },
    Step {
        id: "VB-5",
        covers: "VB-5",
        title: "Fast cut-off",
        what: "with the cut at 1 A, a step of the load from 0.5 to 1.5 A switches plug VBUS off",
        how: How::WaitsFor("a cut current of 1 A: the firmware takes 3.6 A at least (FW-76)"),
        open: &["time from the load step to the cut"],
        ..BASE
    },
    Step {
        id: "VB-6",
        covers: "VB-6",
        title: "Power from the plug",
        what: "5 V on the plug feed 1 A into the computer side",
        how: How::Run(steps::reverse_power),
        open: &["voltage of the receptacle's VBUS at 1 A"],
        ..BASE
    },
    Step {
        id: "PWR-3",
        covers: "PWR-3",
        title: "Supply from either side",
        what: "the board starts from the receptacle alone and from the plug alone; drop of each input diode",
        how: How::Run(steps::input_diodes),
        open: &["lowest and highest drop of the input diodes"],
        ..UNPOWERED
    },
    Step {
        id: "RCPT-4",
        covers: "RCPT-4",
        title: "Computer side, overvoltage",
        what: "the board runs on with 7 V through 1 kohm on the receptacle's CC1",
        how: How::Run(steps::receptacle_fault),
        left_out: &[Part {
            what: "the protection's fault flag",
            waits_for: EXPANDER,
        }],
        ..BASE
    },
    Step {
        id: "PLUG-5",
        covers: "PLUG-5",
        title: "Device side, overvoltage",
        what: "the board runs on with 7 V through 1 kohm on the plug's A5",
        how: How::Run(steps::plug_fault),
        left_out: &[Part {
            what: "the protection's fault flag",
            waits_for: EXPANDER,
        }],
        ..BASE
    },
    Step {
        id: "HDR-2",
        covers: "HDR-2",
        title: "Header lines, overvoltage",
        what: "current with +20 V and -20 V on each header line for 100 ms",
        how: How::Run(steps::line_faults),
        open: &["current of H0, about 17 mA"],
        ..BASE
    },
    Step {
        id: "HDR-1-again",
        covers: "HDR-1",
        title: "Header lines after overvoltage",
        what: "HDR-1 once more",
        how: How::Run(steps::lines),
        ..BASE
    },
    Step {
        id: "UI-1",
        covers: "UI-1",
        title: "Lights",
        what: "red alone, green alone, both off",
        how: How::Run(steps::leds),
        open: &["brightness and colour thresholds"],
        ..BASE
    },
    Step {
        id: "UI-2",
        covers: "UI-2",
        title: "Button and switch",
        what: "voltage of PA7 in all four positions",
        how: How::Run(steps::button_and_switch),
        ..BASE
    },
    Step {
        id: "SYS-1",
        covers: "SYS-1",
        title: "Everything off in reset",
        what: "with NRST held, both VBUS outputs, relay, VIO and SBU are off and USB data is on the plug",
        how: How::Run(steps::reset_state),
        ..BASE
    },
    Step {
        id: "PLUG-6",
        covers: "PLUG-6",
        title: "Plug lets go",
        what: "with NRST held, no signal of the plug pulls more than about 3 uA",
        how: How::Run(steps::plug_released),
        ..BASE
    },
    Step {
        id: "MCU-4",
        covers: "MCU-4",
        title: "Calibration",
        what: "serial number and calibration written and read back",
        how: How::WaitsFor(FW_9),
        ..BASE
    },
];

/// The step called `id`.
pub fn find(id: &str) -> Option<&'static Step> {
    STEPS.iter().find(|s| s.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_id_is_there_once() {
        for (n, step) in STEPS.iter().enumerate() {
            let first = STEPS.iter().position(|s| s.id == step.id);
            assert_eq!(first, Some(n), "{} is there twice", step.id);
        }
    }

    #[test]
    fn every_step_says_what_it_is() {
        for s in STEPS {
            assert!(!s.title.is_empty() && !s.what.is_empty(), "{}", s.id);
            assert_ne!(s.waits_for(), Some(""), "{} names what it waits for", s.id);
            assert!(s.id.starts_with(s.covers), "{} covers {}", s.id, s.covers);
        }
    }

    #[test]
    fn nothing_is_powered_before_the_safety_steps() {
        let first: Vec<&str> = STEPS.iter().take(3).map(|s| s.id).collect();
        assert_eq!(first, ["PLUG-7", "PWR-1", "PWR-2"]);
        for s in STEPS {
            let is_first = first.contains(&s.id);
            assert_eq!(s.if_failed == IfFailed::Unsafe, is_first, "{}", s.id);
        }
    }
}
