//! `portwright adc` - read the analog channels by name (CLI-22, API-12): the meter's VBUS and current, the supply,
//! the die temperature, the button, the header's H0 (`h0`), the one header pin on an analog input, the plug's SBU
//! lines (`sbu1`, `sbu2`) and, on rev B, the plug's VBUS (`vbus_plug`) (FW-99).
//!
//! The firmware samples the pins only once they are asked for; the first read of one takes a few milliseconds longer.
//! `h0`, `sbu1` and `sbu2` answer "in use" while another function has the pin.

use std::io::{self, Write};

use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::Theme;
use clap::Subcommand;
use portwright_core::DeviceErrorKind;
use portwright_core::Dongle;
use portwright_core::adc::{Channel, Sample, channels, not_on_board, read};
use serde_json::json;

#[derive(Debug, Subcommand)]
pub enum Adc {
    /// Read analog channels: value with unit and the converter's raw code
    ///
    /// Without a channel, every channel that can be read now: h0, sbu1 and sbu2 are left out while another function
    /// has the pin. A channel is a name (`vbus_in`, `current`, `vdda`, `temperature`, `button`, `h0`, `sbu1`, `sbu2`,
    /// `vbus_plug` on rev B) or its index; `adc list` shows them.
    #[command(
        after_help = "Examples:\n  pw adc read\n  pw adc read vbus_in current\n  pw adc read sbu1 sbu2\n  pw adc read h0 --format json"
    )]
    Read {
        /// Channel name or index; several allowed
        #[arg(value_name = "CHANNEL")]
        channels: Vec<String>,
    },

    /// List the channels with their units and converter resolution
    List,
}

/// The channels `names` ask for, in the order asked; every one when empty.
fn select(all: &[Channel], names: &[String]) -> anyhow::Result<Vec<Channel>> {
    if names.is_empty() {
        return Ok(all.to_vec());
    }
    names
        .iter()
        .map(|n| {
            let by_index = n.parse::<usize>().ok().and_then(|i| all.get(i));
            let found = by_index.or_else(|| all.iter().find(|c| c.name.eq_ignore_ascii_case(n)));
            found.cloned().ok_or_else(|| {
                let known: Vec<&str> = all.iter().map(|c| c.name.as_str()).collect();
                anyhow::anyhow!("no channel `{n}`: the channels are {}", known.join(", "))
            })
        })
        .collect()
}

struct Samples(Vec<Sample>);

impl Render for Samples {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let width = self
            .0
            .iter()
            .map(|s| s.channel.name.len())
            .max()
            .unwrap_or(0);
        let values: Vec<String> = self.0.iter().map(Sample::text).collect();
        let vwidth = values.iter().map(String::len).max().unwrap_or(0);
        for (s, value) in self.0.iter().zip(&values) {
            let key = format!("{:<width$}", s.channel.name);
            let shown = format!("{value:>vwidth$}");
            writeln!(out, "{}  {}  raw {}", th.key(&key), th.value(&shown), s.raw)?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::Value::Array(self.0.iter().map(sample_json).collect())
    }

    fn jsonl(&self) -> Vec<serde_json::Value> {
        self.0.iter().map(sample_json).collect()
    }
}

fn sample_json(s: &Sample) -> serde_json::Value {
    json!({
        "channel": s.channel.name,
        "index": s.channel.index,
        "value": s.value,
        "unit": s.channel.unit,
        "raw": s.raw,
        "calibrated": s.channel.calibrated,
        "t_ms": s.t_ms,
    })
}

struct Channels(Vec<Channel>);

impl Render for Channels {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        for c in &self.0 {
            let cal = if c.calibrated {
                "calibrated"
            } else {
                "nominal"
            };
            let name = format!("{:<12}", c.name);
            writeln!(
                out,
                "{}  {:>2}  {:<3} {} bit, {cal}",
                th.key(&name),
                c.index,
                c.unit,
                c.bits
            )?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::Value::Array(self.0.iter().map(channel_json).collect())
    }

    fn jsonl(&self) -> Vec<serde_json::Value> {
        self.0.iter().map(channel_json).collect()
    }
}

fn channel_json(c: &Channel) -> serde_json::Value {
    json!({
        "channel": c.name,
        "index": c.index,
        "unit": c.unit,
        "bits": c.bits,
        "calibrated": c.calibrated,
    })
}

async fn read_channels(
    dongle: &Dongle,
    names: &[String],
) -> portwright_core::Result<anyhow::Result<Vec<Sample>>> {
    let all = channels(dongle).await?;
    for name in names {
        if !all.iter().any(|c| c.name.eq_ignore_ascii_case(name))
            && let Some(why) = not_on_board(dongle, name).await?
        {
            return Ok(Err(anyhow::anyhow!(why)));
        }
    }
    let wanted = match select(&all, names) {
        Ok(w) => w,
        Err(e) => return Ok(Err(e)),
    };
    let mut samples = Vec::with_capacity(wanted.len());
    for c in &wanted {
        match read(dongle, c).await {
            Ok(sample) => samples.push(sample),
            // a bare read leaves out a pin another function has, and the SBU lines of a rev B board without VIO
            Err(e)
                if names.is_empty()
                    && matches!(
                        e.device_kind(),
                        Some(DeviceErrorKind::InUse | DeviceErrorKind::NoPower)
                    ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(Ok(samples))
}

pub fn run(ctx: &Context, command: Adc) -> anyhow::Result<ExitCode> {
    match command {
        Adc::Read { channels } => {
            let samples =
                super::with_dongle(ctx, async |dongle| read_channels(dongle, &channels).await)??;
            Output::stdout(ctx).emit(&Samples(samples))?;
        }
        Adc::List => {
            let all = super::with_dongle(ctx, async |dongle| channels(dongle).await)?;
            Output::stdout(ctx).emit(&Channels(all))?;
        }
    }
    Ok(ExitCode::Success)
}

#[cfg(test)]
mod tests {
    use super::*;
    use portwright_core::mock::{MockDevice, MockState};
    use portwright_core::nets::Revision;

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn reads_named_channels() {
        let mock = MockDevice::start("cli/adc");
        let dongle = mock.open().await.unwrap();
        let names = vec!["vbus_in".to_owned(), "temperature".to_owned()];
        let samples = read_channels(&dongle, &names).await.unwrap().unwrap();
        assert_eq!(samples[0].channel.name, "vbus_in");
        assert!(
            (samples[0].value - 5.0).abs() < 1e-9,
            "{}",
            samples[0].value
        );
        assert_eq!(samples[0].text(), "5.000 V");
        assert_eq!(samples[1].text(), "30.0 °C");
        // no channel: every one
        let all = read_channels(&dongle, &[]).await.unwrap().unwrap();
        assert_eq!(all.len(), 9);
        assert_eq!(all[8].channel.name, "vbus_plug");
        // by index and by a wrong name
        assert!(
            read_channels(&dongle, &["1".to_owned()])
                .await
                .unwrap()
                .is_ok()
        );
        let err = read_channels(&dongle, &["nope".to_owned()])
            .await
            .unwrap()
            .unwrap_err();
        assert!(err.to_string().contains("vbus_in"), "{err}");
        // H0 driven by the GPIO bank: named it is in use, a bare read leaves it out
        dongle
            .gpio(portwright_core::levels::Side::Header)
            .set_mode(0, portwright_core::ww_gpio::Mode::Input, None)
            .await
            .unwrap();
        let err = read_channels(&dongle, &["h0".to_owned()])
            .await
            .unwrap_err();
        assert_eq!(err.device_kind(), Some(DeviceErrorKind::InUse), "{err}");
        let all = read_channels(&dongle, &[]).await.unwrap().unwrap();
        assert_eq!(all.len(), 8);
        // the same for the SBU lines while the plug bank has them
        dongle
            .gpio(portwright_core::levels::Side::Plug)
            .set_mode(0, portwright_core::ww_gpio::Mode::Input, None)
            .await
            .unwrap();
        let err = read_channels(&dongle, &["sbu2".to_owned()])
            .await
            .unwrap_err();
        assert_eq!(err.device_kind(), Some(DeviceErrorKind::InUse), "{err}");
        let all = read_channels(&dongle, &[]).await.unwrap().unwrap();
        assert_eq!(all.len(), 6);
        dongle.close().await.unwrap();
    }

    /// Rev A has no plug VBUS sense: the channel is not listed, and asking for it says so and names `vbus_in`.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn rev_a_has_no_plug_vbus() {
        let mock = MockDevice::start_with("cli/adc-rev-a", MockState::at(Revision::A));
        let dongle = mock.open().await.unwrap();
        let all = read_channels(&dongle, &[]).await.unwrap().unwrap();
        assert_eq!(all.len(), 8);
        assert!(all.iter().all(|s| s.channel.name != "vbus_plug"));
        let err = read_channels(&dongle, &["vbus_plug".to_owned()])
            .await
            .unwrap()
            .unwrap_err()
            .to_string();
        assert!(err.contains("rev A") && err.contains("`vbus_in`"), "{err}");
        dongle.close().await.unwrap();
    }
}
