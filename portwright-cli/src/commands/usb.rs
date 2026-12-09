//! `portwright usb` - USB data to the device under test: the plug's data switch (U701, CLI-6) and `usb cycle`, an
//! unplug without touching the cable (CLI-26). Power to the DUT is `portwright power`; the header's own switched VBUS
//! and relay are `portwright header`.

use std::io::{self, Write};
use std::time::Duration;

use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;
use clap::Subcommand;
use portwright_core::api::{DataPath, VbusState};
use portwright_core::usb::{OFF_MAX, UsbCycle, UsbWait, VidPid, WaitResult};

/// Default off time of `usb cycle`.
const DEFAULT_CYCLE_OFF: &str = "500ms";
/// Default time `usb cycle --wait` waits for the device.
const DEFAULT_WAIT_TIMEOUT: &str = "5s";
/// Longest time `usb cycle --wait` waits.
const WAIT_TIMEOUT_MAX: Duration = Duration::from_secs(600);

#[derive(Debug, Subcommand)]
pub enum Usb {
    /// Show whether USB data reaches the DUT
    Status,
    /// Connect USB data (D+/D-) to the DUT
    Connect,
    /// Disconnect USB data from the DUT, without touching VBUS
    Disconnect,
    /// Cut USB data for a while and connect it again: an unplug without touching the cable
    ///
    /// The dongle times the off period. With `--wait` the command then waits until the OS lists that USB device
    /// again and prints how long it took; exit code 5 when it is not listed within `--timeout`.
    Cycle {
        /// How long data stays cut (at most 60 s)
        #[arg(long, value_name = "DURATION", default_value = DEFAULT_CYCLE_OFF, value_parser = parse_off)]
        off: Duration,
        /// Plug VBUS off for the same time too, a real unplug; needs plug VBUS on (`pw power on`)
        #[arg(long)]
        with_power: bool,
        /// Wait until the OS lists this USB device (as lsusb writes it) again
        #[arg(long, value_name = "VID:PID")]
        wait: Option<VidPid>,
        /// How long `--wait` waits, from when data is connected again
        #[arg(long, value_name = "DURATION", default_value = DEFAULT_WAIT_TIMEOUT, requires = "wait",
              value_parser = parse_timeout)]
        timeout: Duration,
    },
}

/// A `usb cycle` off time: above zero, at most [OFF_MAX].
fn parse_off(text: &str) -> Result<Duration, String> {
    let off = humantime::parse_duration(text).map_err(|err| err.to_string())?;
    if off.is_zero() || off > OFF_MAX {
        return Err(format!(
            "the off time must be above 0 and at most {}s",
            OFF_MAX.as_secs()
        ));
    }
    Ok(off)
}

/// A `usb cycle --timeout`: above zero, at most [WAIT_TIMEOUT_MAX].
fn parse_timeout(text: &str) -> Result<Duration, String> {
    let timeout = humantime::parse_duration(text).map_err(|err| err.to_string())?;
    if timeout.is_zero() || timeout > WAIT_TIMEOUT_MAX {
        return Err(format!(
            "the timeout must be above 0 and at most {}s",
            WAIT_TIMEOUT_MAX.as_secs()
        ));
    }
    Ok(timeout)
}

fn fmt_data(data: DataPath) -> &'static str {
    match data {
        DataPath::Connected => "connected",
        DataPath::Cut => "cut",
    }
}

/// Whether USB data reaches the DUT.
struct Data(DataPath);

impl Render for Data {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let text = fmt_data(self.0);
        match self.0 {
            DataPath::Connected => writeln!(out, "{}: {}", th.key("data"), th.ok(text)),
            DataPath::Cut => writeln!(out, "{}: {}", th.key("data"), th.value(text)),
        }
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "data": fmt_data(self.0) })
    }
}

/// One `usb cycle`: data is connected again; plug VBUS with `--with-power`; the wait with `--wait`.
struct Cycled {
    cycle: UsbCycle,
    with_power: bool,
}

/// Seconds with the precision a USB enumeration time needs.
fn seconds(d: Duration) -> String {
    format!("{:.2} s", d.as_secs_f64())
}

impl Render for Cycled {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(
            out,
            "{}: {}",
            th.key("data"),
            th.ok(fmt_data(DataPath::Connected))
        )?;
        if self.with_power {
            let state = super::power::vbus_state_text(th, self.cycle.vbus);
            writeln!(out, "{}: {state}", th.key("plug vbus"))?;
        }
        if let Some(w) = &self.cycle.wait {
            let device = th.key(w.device.to_string());
            match w.listed_after {
                Some(after) => writeln!(
                    out,
                    "{device}: {} {}",
                    th.ok("listed again after"),
                    th.value(seconds(after))
                )?,
                None => writeln!(
                    out,
                    "{device}: {} {}",
                    th.bad("not listed within"),
                    th.value(seconds(w.timeout))
                )?,
            }
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        let wait = self.cycle.wait.as_ref().map(|w: &WaitResult| {
            serde_json::json!({
                "device": w.device.to_string(),
                "listed": w.listed_after.is_some(),
                "after_s": w.listed_after.map(|d| d.as_secs_f64()),
                "timeout_s": w.timeout.as_secs_f64(),
            })
        });
        serde_json::json!({
            "data": fmt_data(DataPath::Connected),
            "vbus": super::power::state_json(self.cycle.vbus),
            "wait": wait,
        })
    }
}

/// `usb cycle`: exit 5 when the device was not listed in time, 1 when `--with-power` left plug VBUS other than on.
fn cycle(
    ctx: &Context,
    off: Duration,
    with_power: bool,
    wait: Option<UsbWait>,
) -> anyhow::Result<ExitCode> {
    let cycle = super::with_dongle(ctx, async |dongle| {
        dongle.usb_cycle(off, with_power, wait).await
    })?;
    Output::stdout(ctx).emit(&Cycled { cycle, with_power })?;
    Ok(cycle_exit(&cycle, with_power))
}

fn cycle_exit(cycle: &UsbCycle, with_power: bool) -> ExitCode {
    if with_power && cycle.vbus != VbusState::On {
        ExitCode::Failure
    } else if cycle.wait.is_some_and(|w| w.listed_after.is_none()) {
        ExitCode::Timeout
    } else {
        ExitCode::Success
    }
}

fn print_data(ctx: &Context, data: DataPath) -> anyhow::Result<()> {
    Output::stdout(ctx).emit(&Data(data))
}

pub fn run(ctx: &Context, command: Usb) -> anyhow::Result<ExitCode> {
    match command {
        Usb::Status => {
            let data = super::with_dongle(ctx, async |dongle| dongle.plug().data().await)?;
            print_data(ctx, data)?;
            Ok(ExitCode::Success)
        }
        Usb::Connect => {
            let data = super::with_dongle(ctx, async |dongle| {
                dongle.plug().set_data(DataPath::Connected).await?;
                dongle.plug().data().await
            })?;
            print_data(ctx, data)?;
            Ok(if matches!(data, DataPath::Connected) {
                ExitCode::Success
            } else {
                ExitCode::Failure
            })
        }
        Usb::Disconnect => {
            let data = super::with_dongle(ctx, async |dongle| {
                dongle.plug().set_data(DataPath::Cut).await?;
                dongle.plug().data().await
            })?;
            print_data(ctx, data)?;
            Ok(if matches!(data, DataPath::Cut) {
                ExitCode::Success
            } else {
                ExitCode::Failure
            })
        }
        Usb::Cycle {
            off,
            with_power,
            wait,
            timeout,
        } => cycle(
            ctx,
            off,
            with_power,
            wait.map(|device| UsbWait { device, timeout }),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_core::mock::MockDevice;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn connect_and_disconnect() {
        let mock = MockDevice::start("cli/usb_data");
        let dongle = mock.open().await.unwrap();
        assert_eq!(dongle.plug().data().await.unwrap(), DataPath::Connected);
        dongle.plug().set_data(DataPath::Cut).await.unwrap();
        assert_eq!(dongle.plug().data().await.unwrap(), DataPath::Cut);
        dongle.plug().set_data(DataPath::Connected).await.unwrap();
        assert_eq!(dongle.plug().data().await.unwrap(), DataPath::Connected);
        dongle.close().await.unwrap();
    }

    fn cycled(vbus: VbusState, listed_after: Option<Duration>) -> UsbCycle {
        UsbCycle {
            vbus,
            wait: Some(WaitResult {
                device: VidPid {
                    vid: 0x1209,
                    pid: 0x0001,
                },
                timeout: Duration::from_secs(5),
                listed_after,
            }),
        }
    }

    #[test]
    fn cycle_text_json_and_exit() {
        use crate::cli::Format;
        use crate::output::render;
        let ok = Cycled {
            cycle: cycled(VbusState::On, Some(Duration::from_millis(531))),
            with_power: true,
        };
        assert_eq!(
            render(Format::Text, &ok),
            "data: connected\nplug vbus: on\n1209:0001: listed again after 0.53 s\n"
        );
        assert_eq!(
            render(Format::Json, &ok),
            "{\"data\":\"connected\",\"vbus\":\"on\",\"wait\":{\"after_s\":0.531,\"device\":\"1209:0001\",\"listed\":true,\"timeout_s\":5.0}}\n"
        );
        assert_eq!(cycle_exit(&ok.cycle, true), ExitCode::Success);
        let late = Cycled {
            cycle: cycled(VbusState::Off, None),
            with_power: false,
        };
        assert_eq!(
            render(Format::Text, &late),
            "data: connected\n1209:0001: not listed within 5.00 s\n"
        );
        assert_eq!(cycle_exit(&late.cycle, false), ExitCode::Timeout);
        // VBUS that did not come back outranks the wait
        assert_eq!(cycle_exit(&late.cycle, true), ExitCode::Failure);
    }

    #[test]
    fn cycle_arguments_checked() {
        assert_eq!(parse_off("250ms"), Ok(Duration::from_millis(250)));
        assert!(parse_off("0s").is_err());
        assert!(parse_off("61s").is_err());
        assert_eq!(parse_timeout("10s"), Ok(Duration::from_secs(10)));
        assert!(parse_timeout("11min").is_err());
    }

    #[test]
    fn data_text_and_json() {
        use crate::cli::Format;
        use crate::output::render;
        assert_eq!(render(Format::Text, &Data(DataPath::Cut)), "data: cut\n");
        assert_eq!(
            render(Format::Json, &Data(DataPath::Connected)),
            "{\"data\":\"connected\"}\n"
        );
    }
}
