//! UCPD1 as the receptacle's sink: the Rd a USB-C computer keeps VBUS on for. The boot page sets it up, as a strobed
//! dead-battery Rd stays off after every reset but a power-on, and the firmware takes it over as it is.

/// `UCPD_CFGR1` without `UCPDEN`, as embassy's driver sets it: HSI16 / 2 (`PSC_USBPDCLK`), `IFRGAP` 17, `TRANSWIN` 8,
/// `HBITCLKDIV` 13. The same for UCPD2.
pub const CFGR1: u32 = (1 << 17) | ((8 - 1) << 11) | ((17 - 1) << 6) | (13 - 1);
/// `UCPDEN` in `UCPD_CFGR1`: the rest of the register takes writes only while it is 0.
pub const UCPDEN: u32 = 1 << 31;
/// `UCPD_CR` of a sink on both CC lines: `CCENABLE` (11:10), `ANAMODE` (9).
pub const RECEPTACLE_SINK_CR: u32 = 0b11 << 10 | 1 << 9;
