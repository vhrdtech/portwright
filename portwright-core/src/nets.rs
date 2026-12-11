//! Net names of the MCU pins (STM32G0B1CE, LQFP48) per board revision, for the `debug` level: `pw debug pin set
//! RELAY_EN high` instead of `PA5` on a B153A. The firmware only knows `McuPin { port, pin }`; the names live here,
//! on the host, which picks the table of the revision the dongle reports (`device.board`).
//!
//! Sources: B153A from `hw/b153_portwright/doc/hw_b153a.md` §11 "MCU pin map" (hw `cd5cc93`); B153B from the
//! netlist of `hw/b153_portwright/source/b153b` (U201) and `doc/notes_b153b.md`. Keep them in step with the boards.

use portwright_api::{GpioPort, McuPin};
pub use portwright_board::Revision;

/// One MCU pin and the net on it.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Net {
    /// Net name as in the schematic (`~` for active low). Two pins tied on the board carry the same name.
    pub name: &'static str,
    /// Other names the same net is asked for by.
    pub aliases: &'static [&'static str],
    pub pin: McuPin,
    /// LQFP48 pin number.
    pub package_pin: u8,
    /// What it does on the board.
    pub note: &'static str,
}

const fn net(
    name: &'static str,
    aliases: &'static [&'static str],
    port: GpioPort,
    pin: u8,
    package_pin: u8,
    note: &'static str,
) -> Net {
    Net {
        name,
        aliases,
        pin: McuPin { port, pin },
        package_pin,
        note,
    }
}

use GpioPort::{A, B, C, D, F};

/// Every MCU GPIO of the B153A, in package pin order.
pub const B153A: &[Net] = &[
    net(
        "HUB_RESET_N",
        &[],
        C,
        13,
        1,
        "hub RESET_N (rework on rev A), drive high to run the hub",
    ),
    net(
        "~PWR_FLT",
        &["PWR_FLT"],
        C,
        14,
        2,
        "U601 fault input, open drain, needs internal pull-up",
    ),
    net(
        "SBU_PU_EN",
        &[],
        C,
        15,
        3,
        "3K3 SBU pull-ups on, external pull-down",
    ),
    net(
        "LED_RED",
        &[],
        F,
        0,
        8,
        "red LED, 1K, active high (TIM14_CH1)",
    ),
    net(
        "LED_GREEN",
        &[],
        F,
        1,
        9,
        "green LED, 1K, active high (TIM15_CH1N)",
    ),
    net(
        "~HUB_RESET",
        &["NRST"],
        F,
        2,
        10,
        "NRST; rev A: cut from the hub",
    ),
    net("SBU2", &[], A, 0, 11, "plug SBU2, V_SBU domain"),
    net("SBU1", &[], A, 1, 12, "plug SBU1, V_SBU domain"),
    net("IO9", &["H0"], A, 2, 13, "header pin 3, H0"),
    net("AN1", &["VBUS_IN"], A, 3, 14, "receptacle VBUS / 7.17"),
    net(
        "HUB_I2C_EN",
        &[],
        A,
        4,
        15,
        "hub SDA pull-up supply, drive high; free in rev B",
    ),
    net("RELAY_EN", &[], A, 5, 16, "photo-MOS relay"),
    net(
        "PWR_EN",
        &[],
        A,
        6,
        17,
        "plug VBUS switch enable, external pull-down",
    ),
    net(
        "USER_SW_BTN",
        &["BUTTON"],
        A,
        7,
        18,
        "button + slide switch, analog (ADC1_IN7)",
    ),
    net("AN0", &["CURRENT"], B, 0, 19, "VBUS current (INA181)"),
    net("PB1", &[], B, 1, 20, "tied to PB3 / header pin 1"),
    net("SBU_OE", &[], B, 2, 21, "TXS0102 OE, external pull-down"),
    net("HUB_I2C_SCL", &[], B, 10, 22, "I2C2"),
    net("PB11", &[], B, 11, 23, "tied to SBU2_VT"),
    net("IO10", &["H3"], B, 12, 24, "header pin 4, H3"),
    net("IO5", &["A2"], B, 13, 25, "plug A2, no OVP"),
    net("HUB_I2C_SDA", &[], B, 14, 26, "I2C2"),
    net("PD1_CC2", &[], B, 15, 27, "UCPD1 CC2, receptacle"),
    net("PD1_CC1", &[], A, 8, 28, "UCPD1 CC1, receptacle"),
    net(
        "DATA_CUT",
        &[],
        A,
        9,
        29,
        "U701 S, external pull-down; UCPD1_DBCC1",
    ),
    net("GND", &[], C, 6, 30, "tied to GND, never output"),
    net("+3V3", &[], C, 7, 31, "tied to 3.3 V, never output"),
    net(
        "SBU_TO_USB",
        &[],
        A,
        10,
        32,
        "U901 S, external pull-down; UCPD1_DBCC2; variant strap at boot",
    ),
    net("USB_D-", &["USB_DM"], A, 11, 33, "MCU USB to hub port 1"),
    net("USB_D+", &["USB_DP"], A, 12, 34, "MCU USB to hub port 1"),
    net("SWDIO", &[], A, 13, 35, "receptacle SBU2, TP201"),
    net(
        "SWCLK_BOOT0",
        &["SWCLK", "BOOT0"],
        A,
        14,
        36,
        "receptacle SBU1, TP202, 100K pull-down, BOOT0",
    ),
    net(
        "CC_DA_EN",
        &[],
        A,
        15,
        37,
        "debug-accessory Rp on receptacle CC, external pull-down",
    ),
    net("PD2_CC1", &[], D, 0, 38, "UCPD2 CC1, plug"),
    net(
        "5V_EN",
        &["VBUS_SW_EN"],
        D,
        1,
        39,
        "header +5V switch, external pull-down; UCPD2_DBCC1",
    ),
    net("PD2_CC2", &[], D, 2, 40, "UCPD2 CC2, plug"),
    net(
        "VSBU_SEL",
        &[],
        D,
        3,
        41,
        "V_SBU 1.8 / 3.3 V, external pull-down; UCPD2_DBCC2",
    ),
    net("IO7", &["H1"], B, 3, 42, "header pin 1, H1"),
    net("IO8", &["H2"], B, 4, 43, "header pin 2, H2"),
    net("IO6", &["B2"], B, 5, 44, "plug B2, no OVP"),
    net("PB6", &[], B, 6, 45, "tied to SBU2_VT"),
    net("PB7", &[], B, 7, 46, "tied to SBU1_VT"),
    net(
        "SBU1_VT",
        &[],
        B,
        8,
        47,
        "plug SBU1 through the level shifter",
    ),
    net(
        "SBU2_VT",
        &[],
        B,
        9,
        48,
        "plug SBU2 through the level shifter",
    ),
];

/// Every MCU GPIO of the B153B (U201), in package pin order. Rev B moved most functions to other pins and put the
/// relay, header VBUS, `SBU_TO_USB` and `DATA_CUT` on the I2C expander U202, which has no MCU pin.
pub const B153B: &[Net] = &[
    net(
        "~HUB_RESET",
        &["HUB_RESET_N"],
        C,
        13,
        1,
        "hub RESET_N, open drain only (100K pull-up)",
    ),
    net(
        "INT_I2C_SCL",
        &[],
        C,
        14,
        2,
        "internal I2C to the hub U301 and the expander U202",
    ),
    net(
        "INT_I2C_SDA",
        &[],
        C,
        15,
        3,
        "internal I2C to the hub U301 and the expander U202",
    ),
    net(
        "HUB_I2C_EN",
        &[],
        F,
        0,
        8,
        "internal I2C pull-ups on; low: the hub boots from its straps",
    ),
    net(
        "PLUG_CC2_RD_EN",
        &[],
        F,
        1,
        9,
        "Rd on the plug's CC2 when low, open drain",
    ),
    net(
        "~NRST",
        &["NRST"],
        F,
        2,
        10,
        "NRST, also resets the expander U202",
    ),
    net("VIO_S", &[], A, 0, 11, "VIO through 1K (ADC1_IN0)"),
    net(
        "PD_EXT_IO",
        &[],
        A,
        1,
        12,
        "expansion header PD_EXT_IO through 1K",
    ),
    net(
        "SBU2_DIR",
        &[],
        A,
        2,
        13,
        "SBU2 push-pull shifter direction, 10K pull-up: high reads the plug",
    ),
    net(
        "VBUS_RCPT_S",
        &["VBUS_IN"],
        A,
        3,
        14,
        "receptacle VBUS / 7.17 (ADC1_IN3)",
    ),
    net(
        "VIO_SP",
        &[],
        A,
        4,
        15,
        "VIO set point (DAC1_OUT1), 100K pull-down",
    ),
    net("VBUS_PLUG_S", &[], A, 5, 16, "plug VBUS / 7.17 (ADC1_IN5)"),
    net(
        "CP_PWM",
        &[],
        A,
        6,
        17,
        "VIO charge pump clock (TIM3_CH1), 10K pull-down",
    ),
    net(
        "USER_SW_BTN",
        &["BUTTON"],
        A,
        7,
        18,
        "button + slide switch, analog (ADC1_IN7)",
    ),
    net(
        "PLUG_I_S",
        &["CURRENT"],
        B,
        0,
        19,
        "plug VBUS current (INA181)",
    ),
    net("GPIO_H0", &["H0"], B, 1, 20, "header H0 through 330R"),
    net(
        "PLUG_CC2",
        &[],
        B,
        2,
        21,
        "plug CC2 (B5) sense, up to 5.5 V with VCONN",
    ),
    net(
        "SBU1_GPIO_OD",
        &[],
        B,
        10,
        22,
        "plug SBU1 through LSF0102, open drain",
    ),
    net(
        "SBU2_GPIO_OD",
        &[],
        B,
        11,
        23,
        "plug SBU2 through LSF0102, open drain",
    ),
    net(
        "MCU_PU_EN",
        &[],
        B,
        12,
        24,
        "1K8 pull-ups of H1..H3 on (Q203), gate pulled off",
    ),
    net(
        "PWR_EN",
        &[],
        B,
        13,
        25,
        "plug VBUS switch U601 enable, 10K pull-down",
    ),
    net(
        "SBU1_DIR",
        &[],
        B,
        14,
        26,
        "SBU1 push-pull shifter direction, 10K pull-up: high reads the plug",
    ),
    net("RCPT_CC2", &[], B, 15, 27, "UCPD1 CC2, receptacle"),
    net("RCPT_CC1", &[], A, 8, 28, "UCPD1 CC1, receptacle"),
    net(
        "UCPD1_DBCC1",
        &["DBCC1"],
        A,
        9,
        29,
        "UCPD1 dead-battery CC1, 100K to RCPT_CC1",
    ),
    net("GND", &[], C, 6, 30, "tied to GND, never output"),
    net("+3V3", &[], C, 7, 31, "tied to 3.3 V, never output"),
    net(
        "RCPT_CC2",
        &[],
        A,
        10,
        32,
        "UCPD1 dead-battery CC2, tied to PB15",
    ),
    net("USB_D-", &["USB_DM"], A, 11, 33, "MCU USB to the hub"),
    net("USB_D+", &["USB_DP"], A, 12, 34, "MCU USB to the hub"),
    net("SWDIO", &[], A, 13, 35, "SWD data, TP201"),
    net(
        "SWCLK_BOOT0",
        &["SWCLK", "BOOT0"],
        A,
        14,
        36,
        "SWD clock, TP202, BOOT0",
    ),
    net(
        "PLUG_RP_DA_EN",
        &[],
        A,
        15,
        37,
        "debug-accessory Rp on the plug's CC (Q201), gate pulled off",
    ),
    net(
        "LED_RED",
        &[],
        D,
        0,
        38,
        "red LED, 1K, active high (TIM16_CH1)",
    ),
    net(
        "LED_GREEN",
        &[],
        D,
        1,
        39,
        "green LED, 1K, active high (TIM17_CH1)",
    ),
    net("PLUG_CC1", &[], D, 2, 40, "UCPD2 CC2, plug CC1"),
    net(
        "PLUG_CC1",
        &[],
        D,
        3,
        41,
        "UCPD2 dead-battery CC2, tied to PD2",
    ),
    net("GPIO_H1", &["H1"], B, 3, 42, "header H1"),
    net("GPIO_H2", &["H2"], B, 4, 43, "header H2"),
    net("GPIO_H3", &["H3"], B, 5, 44, "header H3"),
    net("PB6", &[], B, 6, 45, "tied to PB11"),
    net("PB7", &[], B, 7, 46, "tied to PB10"),
    net(
        "SBU1_GPIO_PP",
        &[],
        B,
        8,
        47,
        "plug SBU1 through SN74LXC1T45, push-pull",
    ),
    net(
        "SBU2_GPIO_PP",
        &[],
        B,
        9,
        48,
        "plug SBU2 through SN74LXC1T45, push-pull",
    ),
];

/// The net table of board revision `rev`.
pub const fn table(rev: Revision) -> &'static [Net] {
    match rev {
        Revision::A => B153A,
        Revision::B => B153B,
    }
}

/// The board revision a dongle reports in `device.board` (`"A"`, `"B"`); `None` for one this host doesn't know.
pub fn revision(reported: &str) -> Option<Revision> {
    match reported.trim() {
        "A" => Some(Revision::A),
        "B" => Some(Revision::B),
        _ => None,
    }
}

/// The net `name` of revision `rev` (any case, with or without the `~` of an active-low net, or an alias), or a
/// port pin (`PA5`). A name two tied pins share gives the first of them in package pin order.
pub fn lookup(rev: Revision, name: &str) -> Option<&'static Net> {
    let wanted = name.trim();
    let bare = |n: &str| n.trim_start_matches('~').to_ascii_uppercase();
    let wanted_bare = bare(wanted);
    table(rev)
        .iter()
        .find(|n| bare(n.name) == wanted_bare || n.aliases.iter().any(|a| bare(a) == wanted_bare))
        .or_else(|| port_pin(wanted).and_then(|p| net_of(rev, p)))
}

/// The pin of net `name` on revision `rev`, see [lookup]; a port pin (`PB7`) also when no net is on it.
pub fn pin(rev: Revision, name: &str) -> Option<McuPin> {
    lookup(rev, name).map(|n| n.pin).or_else(|| port_pin(name))
}

/// Whether `name` is a net of any revision or a port pin: what the command line accepts before it knows the board.
pub fn known(name: &str) -> bool {
    [Revision::A, Revision::B]
        .into_iter()
        .any(|rev| pin(rev, name).is_some())
}

/// The net on `pin` of revision `rev`.
pub fn net_of(rev: Revision, pin: McuPin) -> Option<&'static Net> {
    table(rev).iter().find(|n| n.pin == pin)
}

/// `PA5`, `pb12`: a port letter A..F and a pin 0..=15.
pub fn port_pin(s: &str) -> Option<McuPin> {
    let s = s.trim().to_ascii_uppercase();
    let rest = s.strip_prefix('P')?;
    let mut chars = rest.chars();
    let port = match chars.next()? {
        'A' => A,
        'B' => B,
        'C' => C,
        'D' => D,
        'E' => GpioPort::E,
        'F' => F,
        _ => return None,
    };
    let pin: u8 = chars.as_str().parse().ok()?;
    (pin <= 15).then_some(McuPin { port, pin })
}

/// `PA5`.
pub fn port_pin_name(pin: McuPin) -> String {
    let port = match pin.port {
        A => 'A',
        B => 'B',
        C => 'C',
        D => 'D',
        GpioPort::E => 'E',
        F => 'F',
    };
    format!("P{port}{}", pin.pin)
}

#[cfg(test)]
mod tests {
    use super::*;
    use Revision::{A as RevA, B as RevB};

    #[test]
    fn names_aliases_and_port_pins() {
        assert_eq!(pin(RevA, "RELAY_EN"), Some(McuPin { port: A, pin: 5 }));
        assert_eq!(pin(RevA, "relay_en"), Some(McuPin { port: A, pin: 5 }));
        assert_eq!(pin(RevA, "PWR_FLT"), pin(RevA, "~PWR_FLT"));
        assert_eq!(pin(RevA, "NRST"), Some(McuPin { port: F, pin: 2 }));
        assert_eq!(pin(RevA, "USB_DP"), Some(McuPin { port: A, pin: 12 }));
        assert_eq!(lookup(RevA, "PA5").map(|n| n.name), Some("RELAY_EN"));
        assert_eq!(pin(RevA, "pb12"), Some(McuPin { port: B, pin: 12 }));
        assert_eq!(
            pin(RevA, "PE3"),
            Some(McuPin {
                port: GpioPort::E,
                pin: 3
            }),
            "a port pin without a net"
        );
        assert_eq!(pin(RevA, "PA16"), None);
        assert_eq!(pin(RevA, "NOPE"), None);
        assert_eq!(port_pin_name(McuPin { port: B, pin: 12 }), "PB12");
    }

    #[test]
    fn each_revision_names_its_own_pins() {
        assert_eq!(pin(RevA, "PWR_EN"), Some(McuPin { port: A, pin: 6 }));
        assert_eq!(pin(RevB, "PWR_EN"), Some(McuPin { port: B, pin: 13 }));
        assert_eq!(pin(RevA, "LED_RED"), Some(McuPin { port: F, pin: 0 }));
        assert_eq!(pin(RevB, "LED_RED"), Some(McuPin { port: D, pin: 0 }));
        assert_eq!(pin(RevB, "RELAY_EN"), None, "on the expander, no MCU pin");
        assert_eq!(pin(RevA, "CP_PWM"), None);
        assert_eq!(
            net_of(RevB, McuPin { port: A, pin: 6 }).map(|n| n.name),
            Some("CP_PWM")
        );
        assert_eq!(
            pin(RevB, "RCPT_CC2"),
            Some(McuPin { port: B, pin: 15 }),
            "the UCPD pin of two tied pins"
        );
        assert_eq!(lookup(RevB, "PA10").map(|n| n.name), Some("RCPT_CC2"));
        assert!(known("RELAY_EN") && known("CP_PWM") && known("PA5"));
        assert!(!known("NOPE"));
        assert_eq!(revision("A"), Some(RevA));
        assert_eq!(revision("B"), Some(RevB));
        assert_eq!(revision("C"), None);
    }

    #[test]
    fn tables_are_consistent() {
        for rev in [RevA, RevB] {
            let t = table(rev);
            for (i, a) in t.iter().enumerate() {
                assert!(a.pin.pin <= 15, "{}", a.name);
                for b in &t[i + 1..] {
                    assert_ne!(a.pin, b.pin, "{} and {} on one pin", a.name, b.name);
                    assert_ne!(a.package_pin, b.package_pin, "{} and {}", a.name, b.name);
                }
            }
            assert_eq!(t.len(), 44, "every GPIO of the LQFP48");
        }
        for (i, a) in B153A.iter().enumerate() {
            for b in &B153A[i + 1..] {
                assert_ne!(a.name, b.name);
            }
        }
        let shared: Vec<_> = B153B
            .iter()
            .enumerate()
            .flat_map(|(i, a)| B153B[i + 1..].iter().filter(move |b| b.name == a.name))
            .map(|n| n.name)
            .collect();
        assert_eq!(
            shared,
            ["RCPT_CC2", "PLUG_CC1"],
            "only tied pins share a name"
        );
    }
}
