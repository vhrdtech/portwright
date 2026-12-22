//! Net names of the B153B's MCU pins (STM32G0B1CE, LQFP48), for the `debug` level: `pw debug pin set GPIO_H3 high`
//! instead of `PB5`. The firmware only knows `McuPin { port, pin }`; the names live here, on the host.
//!
//! Source: the netlist of `hw/b153_portwright/source/b153b` (U201) and `doc/notes_b153b.md`. Keep it in step with the
//! board.

use portwright_api::{GpioPort, McuPin};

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

/// Every MCU GPIO of the B153B (U201), in package pin order. The relay, header VBUS, `SBU_TO_USB` and `DATA_CUT` are
/// on the I2C expander U202 and have no MCU pin.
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

/// The net `name` (any case, with or without the `~` of an active-low net, or an alias), or a port pin (`PA5`). A name
/// two tied pins share gives the first of them in package pin order.
pub fn lookup(name: &str) -> Option<&'static Net> {
    let wanted = name.trim();
    let bare = |n: &str| n.trim_start_matches('~').to_ascii_uppercase();
    let wanted_bare = bare(wanted);
    B153B
        .iter()
        .find(|n| bare(n.name) == wanted_bare || n.aliases.iter().any(|a| bare(a) == wanted_bare))
        .or_else(|| port_pin(wanted).and_then(net_of))
}

/// The pin of net `name`, see [lookup]; a port pin (`PB7`) also when no net is on it.
pub fn pin(name: &str) -> Option<McuPin> {
    lookup(name).map(|n| n.pin).or_else(|| port_pin(name))
}

/// The net on `pin`.
pub fn net_of(pin: McuPin) -> Option<&'static Net> {
    B153B.iter().find(|n| n.pin == pin)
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

    #[test]
    fn names_aliases_and_port_pins() {
        assert_eq!(pin("PWR_EN"), Some(McuPin { port: B, pin: 13 }));
        assert_eq!(pin("pwr_en"), Some(McuPin { port: B, pin: 13 }));
        assert_eq!(pin("LED_RED"), Some(McuPin { port: D, pin: 0 }));
        assert_eq!(pin("HUB_RESET"), pin("~HUB_RESET"));
        assert_eq!(pin("HUB_RESET_N"), pin("~HUB_RESET"));
        assert_eq!(pin("NRST"), Some(McuPin { port: F, pin: 2 }));
        assert_eq!(pin("USB_DP"), Some(McuPin { port: A, pin: 12 }));
        assert_eq!(lookup("PA6").map(|n| n.name), Some("CP_PWM"));
        assert_eq!(pin("pb12"), Some(McuPin { port: B, pin: 12 }));
        assert_eq!(
            pin("PE3"),
            Some(McuPin {
                port: GpioPort::E,
                pin: 3
            }),
            "a port pin without a net"
        );
        assert_eq!(pin("PA16"), None);
        assert_eq!(pin("NOPE"), None);
        assert_eq!(pin("RELAY_EN"), None, "on the expander, no MCU pin");
        assert_eq!(port_pin_name(McuPin { port: B, pin: 12 }), "PB12");
    }

    #[test]
    fn tied_pins_share_a_name() {
        assert_eq!(
            pin("RCPT_CC2"),
            Some(McuPin { port: B, pin: 15 }),
            "the UCPD pin of two tied pins"
        );
        assert_eq!(lookup("PA10").map(|n| n.name), Some("RCPT_CC2"));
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

    #[test]
    fn every_gpio_is_listed_once() {
        for (i, a) in B153B.iter().enumerate() {
            assert!(a.pin.pin <= 15, "{}", a.name);
            for b in &B153B[i + 1..] {
                assert_ne!(a.pin, b.pin, "{} and {} on one pin", a.name, b.name);
                assert_ne!(a.package_pin, b.package_pin, "{} and {}", a.name, b.name);
            }
        }
        assert_eq!(B153B.len(), 44, "every GPIO of the LQFP48");
    }
}
