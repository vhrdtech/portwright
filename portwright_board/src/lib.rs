//! Board logic of the portwright firmware (B153, STM32G0B1): the parts of `fw/portwright` that need no hardware, kept
//! apart so they are unit-tested on the host, as `portwright_dap` does for the CMSIS-DAP framing. The firmware owns the
//! pins and peripherals and calls through here with what it read.
//!
//! - [`adc`]: the channels of `adc`: order, names, units and ranges.
//! - [`acm`]: the serial port function of `uart[0]`: its line setting, when it owns the UART, what its terminal is told.
//! - [`expander`]: the I/O expander U202: its outputs typed, the bus it shares with the hub and the hub's reset line.
//! - [`gpio`]: the GPIO banks, plug and header: their MCU pins, host modes as pin changes and back.
//! - [`boot`]: what the boot page and the firmware agree on, the crate `portwright_boot`.
//! - [`button`]: the push button and the slide switch on one ADC input.
//! - [`calibration`]: the meter's calibration: its constants, their limits, the stored record.
//! - [`clients`]: which of the clients served side by side has a stream.
//! - [`clock`]: a time as `clock` writes it, and what `clock.info` answers.
//! - [`crash`]: what the HardFault entry finds on a full stack, and whether a log line is being written.
//! - [`die_temperature`]: the die temperature from the sensor's two factory points.
//! - [`header`]: who has the header's H1 / H2 (`uart[1]`, `i2c[1]` or the GPIO bank) and the handover between them.
//! - [`hub`]: the USB hub U301: the hub configuration per board variant.
//! - [`i2c`]: the I2C buses: pins, set-up checks, request shapes and the failures a bus reports.
//! - [`meter`]: the meter's decimated samples, each the mean of the ADC sequences of its interval.
//! - [`net`]: the USB network interface: addresses, DHCP answers, who may open the WebSocket, the start page.
//! - [`pd`]: the PD source on the plug CC: the offer, the answer to a Request, the records of the message log.
//! - [`per_port`]: what the plug and the header each have one of, by the port and not by an index.
//! - [`pins`]: the MCU pins of the `debug` level: refused pins, the pin claim table (MCU pin -> holding function),
//!   the electrical rules of a pin change.
//! - [`plug_cc`]: what `plug.cc` answers: the DUT's pull on the plug's A5, from the registers of UCPD2.
//! - [`plug_sink`]: whether the plug shows Rd: the board as a sink when it runs from the plug alone.
//! - [`power`]: the VBUS switches, their modes and the guard.
//! - [`ring`]: the bounded queues between a firmware task and the API server.
//! - [`rx_pool`]: the received chunks of both UARTs on their way to the host, and which port may take a slot of them.
//! - [`sbu`]: who holds the plug SBU lines, the cable orientation from their idle levels, the pins of `uart[0]`, the
//!   order the level translators, pull-ups and USB switch are set in, the modes of `gpio[0]`.
//! - [`shortcut`]: what a press of the button does on the device itself.
//! - [`soft_i2c`]: the bit-banged I2C master of that bus.
//! - [`ucpd`]: CC roles of UCPD1 / UCPD2 the `debug` level may set on this board.
//! - [`vbus_guard`]: what the guard takes from the VBUS readings of an ADC update, each at the supply of its moment.
//! - [`vio`]: VIO, the level of the SBU lines and H1..H3: what a board takes, the check of a host's level.
#![no_std]

pub mod acm;
pub mod adc;
pub mod button;
pub mod calibration;
pub mod can;
pub mod clients;
pub mod clock;
pub mod crash;
pub mod die_temperature;
pub mod expander;
pub mod gpio;
pub mod header;
pub mod hub;
pub mod i2c;
pub mod meter;
pub mod net;
pub mod off_after;
pub mod pd;
pub mod per_port;
pub mod pin_events;
pub mod pins;
pub mod plug_cc;
pub mod plug_sink;
pub mod power;
pub mod ring;
pub mod rx_pool;
pub mod sbu;
pub mod shortcut;
pub mod soft_i2c;
pub mod trip_delay;
pub mod ucpd;
pub mod vbus_guard;
pub mod vio;

pub use portwright_boot as boot;
