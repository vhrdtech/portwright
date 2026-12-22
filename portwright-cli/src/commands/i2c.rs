//! `portwright i2c` - scan a bus, read and write devices (CLI-12): the plug's SBU lines (`i2c[0]`, through the SBU
//! owner) or the header's H1 / H2 (`i2c[1]`, taken from `uart[1]`).
//!
//! Every command makes the bus a master for its own duration and gives the pins back after, so `uart[1]` and the SBU
//! are free again when it returns. On the plug the pull-ups are `pw sbu pullups on` (the DUT usually has its own).

use std::io::{self, Write};

use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;
use clap::{Args, Subcommand, ValueEnum};
use portwright_core::levels::Side;
use portwright_core::ww_i2c::I2cAddress;
use portwright_core::{Dongle, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Bus {
    /// The plug SBU lines
    Plug,
    /// Header H1 (SCL) and H2 (SDA)
    Header,
}

impl Bus {
    fn side(self) -> Side {
        match self {
            Bus::Plug => Side::Plug,
            Bus::Header => Side::Header,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Bus::Plug => "plug",
            Bus::Header => "header",
        }
    }
}

#[derive(Debug, Args)]
pub struct BusArgs {
    /// Which bus
    #[arg(long, value_enum, default_value = "plug", global = true)]
    pub bus: Bus,

    /// SCL frequency in Hz, 10000 to 400000
    #[arg(long, default_value_t = 100_000, value_name = "HZ", global = true)]
    pub speed: u32,
}

/// A number as `0x48`, `48h`-free: hex with `0x`, else decimal.
fn parse_u8(text: &str) -> std::result::Result<u8, String> {
    let n = match text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        Some(hex) => u8::from_str_radix(hex, 16),
        None => text.parse(),
    };
    n.map_err(|_| format!("`{text}` is not a byte: 0x00..0xff or 0..255"))
}

fn parse_address(text: &str) -> std::result::Result<u8, String> {
    let n = parse_u8(text)?;
    if n > 0x7f {
        return Err(format!("`{text}` is not a 7-bit address: 0x00..0x7f"));
    }
    Ok(n)
}

#[derive(Debug, Subcommand)]
pub enum I2c {
    /// Addresses on the bus that answer
    #[command(after_help = "Examples:\n  pw i2c scan\n  pw i2c scan --bus header --speed 400000")]
    Scan {
        #[command(flatten)]
        bus: BusArgs,
    },

    /// Read bytes from a device, optionally from one of its registers
    #[command(
        after_help = "Examples:\n  pw i2c read 0x48 2 --reg 0x00\n  pw i2c read 0x50 16 --bus header"
    )]
    Read {
        /// 7-bit device address, 0x48 or 72
        #[arg(value_parser = parse_address)]
        address: u8,
        /// Number of bytes
        #[arg(value_parser = clap::value_parser!(u16).range(1..=256))]
        len: u16,
        /// Register (or any bytes) written first, then a repeated start
        #[arg(long, value_parser = parse_u8, value_name = "BYTE")]
        reg: Vec<u8>,
        #[command(flatten)]
        bus: BusArgs,
    },

    /// Write bytes to a device
    #[command(after_help = "Example: pw i2c write 0x48 0x01 0x60 0xa0")]
    Write {
        /// 7-bit device address, 0x48 or 72
        #[arg(value_parser = parse_address)]
        address: u8,
        /// Bytes: 0x60 or 96; the first is usually a register
        #[arg(required = true, value_parser = parse_u8, value_name = "BYTE")]
        data: Vec<u8>,
        #[command(flatten)]
        bus: BusArgs,
    },
}

struct Found {
    bus: Bus,
    addresses: Vec<u8>,
}

impl Render for Found {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        for a in &self.addresses {
            writeln!(out, "{}", th.value(format!("0x{a:02x}")))?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "bus": self.bus.name(),
            "addresses": self.addresses,
        })
    }
}

#[derive(Debug)]
struct Bytes {
    bytes: Vec<u8>,
}

impl Render for Bytes {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let hex: Vec<String> = self.bytes.iter().map(|b| format!("{b:02x}")).collect();
        writeln!(out, "{}", th.value(hex.join(" ")))
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "bytes": self.bytes })
    }
}

fn address(a: u8) -> Result<I2cAddress> {
    I2cAddress::seven(a).ok_or_else(|| portwright_core::Error::Link(format!("bad address {a:#x}")))
}

/// Runs `f` with the bus a master, and gives the pins back whatever happens.
async fn on_bus<T>(
    dongle: &Dongle,
    args: &BusArgs,
    f: impl AsyncFnOnce(&portwright_core::levels::I2c<'_>) -> Result<T>,
) -> Result<T> {
    let i2c = dongle.i2c(args.bus.side());
    i2c.master(args.speed).await?;
    let result = f(&i2c).await;
    let freed = i2c.disable().await;
    let value = result?;
    freed?;
    Ok(value)
}

async fn scan(dongle: &Dongle, args: &BusArgs) -> Result<Found> {
    let found = on_bus(dongle, args, async |i2c| i2c.scan().await).await?;
    Ok(Found {
        bus: args.bus,
        addresses: found
            .iter()
            .filter_map(|a| match a {
                I2cAddress::Seven(a) => Some(a.value()),
                _ => None,
            })
            .collect(),
    })
}

async fn read(dongle: &Dongle, args: &BusArgs, addr: u8, reg: &[u8], len: u16) -> Result<Bytes> {
    let addr = address(addr)?;
    let bytes = on_bus(dongle, args, async |i2c| i2c.read(addr, reg, len).await).await?;
    Ok(Bytes { bytes })
}

async fn write(dongle: &Dongle, args: &BusArgs, addr: u8, data: &[u8]) -> Result<()> {
    let addr = address(addr)?;
    on_bus(dongle, args, async |i2c| i2c.write(addr, data).await).await
}

pub fn run(ctx: &Context, cmd: I2c) -> anyhow::Result<ExitCode> {
    match cmd {
        I2c::Scan { bus } => {
            let found = super::with_dongle(ctx, async |dongle| scan(dongle, &bus).await)?;
            Output::stdout(ctx).emit(&found)?;
        }
        I2c::Read {
            address,
            len,
            reg,
            bus,
        } => {
            let bytes = super::with_dongle(ctx, async |dongle| {
                read(dongle, &bus, address, &reg, len).await
            })?;
            Output::stdout(ctx).emit(&bytes)?;
        }
        I2c::Write { address, data, bus } => {
            super::with_dongle(ctx, async |dongle| {
                write(dongle, &bus, address, &data).await
            })?;
        }
    }
    Ok(ExitCode::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::Format;
    use crate::output::render;
    use portwright_core::mock::MockDevice;
    use portwright_core::mock::scene::Scene;

    fn args(bus: Bus) -> BusArgs {
        BusArgs {
            bus,
            speed: 100_000,
        }
    }

    #[test]
    fn numbers_are_hex_or_decimal() {
        assert_eq!(parse_u8("0x48"), Ok(0x48));
        assert_eq!(parse_u8("72"), Ok(72));
        assert!(parse_u8("0x100").is_err());
        assert!(parse_u8("zz").is_err());
        assert_eq!(parse_address("0x7f"), Ok(0x7f));
        assert!(parse_address("0x80").is_err());
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn scan_and_register_read_on_the_sensor_board() {
        let mock = MockDevice::start_scene("cli/i2c_sensor", Scene::I2cSensor);
        let dongle = mock.open().await.unwrap();
        dongle.vio().set_volts(3.3).await.unwrap();
        let found = scan(&dongle, &args(Bus::Plug)).await.unwrap();
        insta::assert_snapshot!(render(Format::Text, &found));
        insta::assert_snapshot!(render(Format::Json, &found));
        let temp = read(&dongle, &args(Bus::Plug), 0x48, &[0], 2)
            .await
            .unwrap();
        assert_eq!(temp.bytes.len(), 2);
        write(&dongle, &args(Bus::Plug), 0x48, &[1, 0x60, 0xa0])
            .await
            .unwrap();
        // the pins are given back after each command
        assert_eq!(
            dongle.sbu().function().await.unwrap(),
            portwright_core::api::SbuFunction::Off
        );
        // nobody home on the header bus, and UART gets its pins back
        let none = scan(&dongle, &args(Bus::Header)).await.unwrap();
        assert!(none.addresses.is_empty());
        assert_eq!(
            dongle.header().io_function().await.unwrap(),
            portwright_core::api::HeaderFunction::Uart
        );
        let e = read(&dongle, &args(Bus::Plug), 0x10, &[], 1)
            .await
            .unwrap_err();
        assert!(
            e.to_string().to_lowercase().contains("not acknowledged"),
            "{e}"
        );
        assert_eq!(
            dongle.sbu().function().await.unwrap(),
            portwright_core::api::SbuFunction::Off
        );
        dongle.close().await.unwrap();
    }
}
