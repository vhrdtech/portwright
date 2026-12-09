//! Board logic of the portwright firmware (B153, STM32G0B1): the parts of `fw/portwright` that need no hardware, kept
//! apart so they are unit-tested on the host, as `portwright_dap` does for the CMSIS-DAP framing. The firmware owns the
//! pins and peripherals and calls through here with what it read.
//!
//! - [`gpio`]: the plug GPIO bank: its contacts as MCU pins, host modes as pin changes and back.
//! - [`boot`]: the early boot: ROM bootloader request, boot-loop count, start after a jump, the hub hold on RTC_OUT1 (rev A), the
//!   USB serial number the ROM reports.
//! - [`hub`]: the USB hub U301, board variant from its strap and the per-variant hub configuration.
//! - [`pd`]: the PD source on the plug CC: the offer, the answer to a Request, the message log ring.
//! - [`pins`]: the MCU pins of the `debug` level: refused pins, the pin claim table (MCU pin -> holding function),
//!   the electrical rules of a pin change.
//! - [`power`]: the VBUS switches, their modes and the guard.
//! - [`sbu`]: who holds the plug SBU lines, the cable orientation from their idle levels, the pins of `uart[0]`.
//! - [`ucpd`]: CC roles of UCPD1 / UCPD2 the `debug` level may set on this board.
#![no_std]

pub mod boot;
pub mod gpio;
pub mod hub;
pub mod pd;
pub mod pins;
pub mod power;
pub mod sbu;
pub mod ucpd;
