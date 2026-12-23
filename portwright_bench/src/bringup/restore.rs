//! The state a board was found in, and putting it back: after every check that switched something, on a stop and at
//! the end.

use portwright_core::api::{ButtonAction, DataPath, Orientation, SbuFunction, VbusMode};
use portwright_core::{Dongle, Error, Result};
use serde::{Deserialize, Serialize};
use ww_si::{Ampere, Millis, Prefix, Second, Volt, Watt};

/// A VBUS switch's mode, in the units of the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Switch {
    Off,
    On {
        max_mv: i32,
    },
    Auto {
        max_mv: i32,
        max_ma: i32,
        max_mw: i32,
        /// Missing in a file from before the trip delay (FW-114).
        #[serde(default)]
        trip_delay_ms: u32,
    },
}

fn milli(v: f64) -> i32 {
    // a float to integer cast saturates
    (v * 1e3).round() as i32
}

impl Switch {
    fn of(m: &VbusMode) -> Result<Self> {
        Ok(match m {
            VbusMode::ForceOff => Switch::Off,
            VbusMode::ForceOn { max_voltage } => Switch::On {
                max_mv: milli(max_voltage.to_f64()),
            },
            VbusMode::Auto {
                max_voltage,
                max_current,
                max_power,
                trip_delay,
            } => Switch::Auto {
                max_mv: milli(max_voltage.to_f64()),
                max_ma: milli(max_current.to_f64()),
                max_mw: milli(max_power.to_f64()),
                trip_delay_ms: trip_delay.value,
            },
            VbusMode::Unknown(_) => return Err(newer("VBUS mode")),
        })
    }
}

/// A value this build has no name for cannot be put back, so nothing may change it.
fn newer(what: &str) -> Error {
    Error::Incompatible(format!("the board has a {what} this build does not know"))
}

impl From<Switch> for VbusMode {
    fn from(s: Switch) -> Self {
        let volt = |mv| Volt::new(Prefix::Milli, mv);
        match s {
            Switch::Off => VbusMode::ForceOff,
            Switch::On { max_mv } => VbusMode::ForceOn {
                max_voltage: volt(max_mv),
            },
            Switch::Auto {
                max_mv,
                max_ma,
                max_mw,
                trip_delay_ms,
            } => VbusMode::Auto {
                max_voltage: volt(max_mv),
                max_current: Ampere::new(Prefix::Milli, max_ma),
                max_power: Watt::new(Prefix::Milli, max_mw),
                trip_delay: Millis::new(trip_delay_ms),
            },
        }
    }
}

/// Which way round the plug's cable is taken to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    Auto,
    Normal,
    Swapped,
}

impl From<Orientation> for Way {
    fn from(o: Orientation) -> Self {
        match o {
            Orientation::Auto => Way::Auto,
            Orientation::Normal => Way::Normal,
            Orientation::Swapped => Way::Swapped,
        }
    }
}

impl From<Way> for Orientation {
    fn from(w: Way) -> Self {
        match w {
            Way::Auto => Orientation::Auto,
            Way::Normal => Orientation::Normal,
            Way::Swapped => Orientation::Swapped,
        }
    }
}

/// What a press of the button does (`inputs.button_action`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Press {
    Nothing,
    ToggleVbus,
    CycleVbus,
    ToggleData,
}

impl Press {
    fn of(a: ButtonAction) -> Result<Self> {
        Ok(match a {
            ButtonAction::Off => Press::Nothing,
            ButtonAction::ToggleVbus => Press::ToggleVbus,
            ButtonAction::CycleVbus => Press::CycleVbus,
            ButtonAction::ToggleData => Press::ToggleData,
            ButtonAction::Unknown(_) => return Err(newer("button action")),
        })
    }
}

impl From<Press> for ButtonAction {
    fn from(p: Press) -> Self {
        match p {
            Press::Nothing => ButtonAction::Off,
            Press::ToggleVbus => ButtonAction::ToggleVbus,
            Press::CycleVbus => ButtonAction::CycleVbus,
            Press::ToggleData => ButtonAction::ToggleData,
        }
    }
}

/// Everything a check may change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    pub plug_vbus: Switch,
    pub plug_data_connected: bool,
    pub header_vbus: Switch,
    pub relay_closed: bool,
    pub vio_mv: i32,
    /// Something had the SBU lines: every SBU check is left out then.
    pub sbu_in_use: bool,
    pub sbu_pull_ups: bool,
    pub plug_orientation: Way,
    pub meter_window_us: i32,
    pub button_action: Press,
}

/// VIO in mV. A supply that the board switched off by itself answers an error until the next write: 0.
async fn vio_mv(d: &Dongle) -> Result<i32> {
    match d.vio().level().await {
        Ok(v) => Ok(milli(v.to_f64())),
        Err(Error::Device { .. }) => Ok(0),
        Err(e) => Err(e),
    }
}

async fn window_us(d: &Dongle) -> Result<i32> {
    let window = d.device().settings().meter_window().await?;
    Ok((window.to_f64() * 1e6).round() as i32)
}

impl Found {
    pub async fn read(d: &Dongle) -> Result<Found> {
        Ok(Found {
            plug_vbus: Switch::of(&d.plug().vbus_mode().await?)?,
            plug_data_connected: d.plug().data().await? == DataPath::Connected,
            header_vbus: Switch::of(&d.header().vbus_sw_mode().await?)?,
            relay_closed: d.header().relay().await?,
            vio_mv: vio_mv(d).await?,
            sbu_in_use: d.sbu().function().await? != SbuFunction::Off,
            sbu_pull_ups: d.sbu().pullups().await?,
            plug_orientation: Way::from(d.plug().orientation().await?),
            meter_window_us: window_us(d).await?,
            button_action: Press::of(d.inputs().button_action().await?)?,
        })
    }

    /// Puts back what differs, what feeds something first. One step that fails does not keep the others from being
    /// tried; each failure is a line of the answer.
    pub async fn put_back(&self, d: &Dongle) -> Vec<String> {
        let mut failed = Vec::new();
        let mut note = |what: &str, r: Result<()>| {
            if let Err(e) = r {
                failed.push(format!("{what}: {e}"));
            }
        };
        note("header VBUS", self.header(d).await);
        note("relay", self.relay(d).await);
        // before VIO: nothing drives the lines while it changes
        note("SBU lines", self.sbu_off(d).await);
        note("VIO", self.vio(d).await);
        note("SBU pull-ups", self.sbu_pull_ups(d).await);
        note("plug orientation", self.orientation(d).await);
        note("plug VBUS", self.plug(d).await);
        note("plug USB data", self.data(d).await);
        note("setting meter_window", self.window(d).await);
        note("button action", self.button(d).await);
        failed
    }

    async fn header(&self, d: &Dongle) -> Result<()> {
        if Switch::of(&d.header().vbus_sw_mode().await?)? == self.header_vbus {
            return Ok(());
        }
        d.header().set_vbus_sw_mode(self.header_vbus.into()).await
    }

    async fn relay(&self, d: &Dongle) -> Result<()> {
        if d.header().relay().await? == self.relay_closed {
            return Ok(());
        }
        d.header().set_relay(self.relay_closed).await
    }

    async fn vio(&self, d: &Dongle) -> Result<()> {
        // written also when a fault reads as 0 mV: the write clears the fault
        if matches!(d.vio().level().await, Ok(v) if milli(v.to_f64()) == self.vio_mv) {
            return Ok(());
        }
        d.vio()
            .set_level(Volt::new(Prefix::Milli, self.vio_mv))
            .await
    }

    /// Lets go of the lines when a check left them in use, or pulled up.
    async fn sbu_off(&self, d: &Dongle) -> Result<()> {
        if self.sbu_in_use {
            return Ok(());
        }
        let used = d.sbu().function().await? != SbuFunction::Off;
        if used || d.sbu().pullups().await? != self.sbu_pull_ups {
            d.sbu().release().await?;
        }
        Ok(())
    }

    async fn sbu_pull_ups(&self, d: &Dongle) -> Result<()> {
        if d.sbu().pullups().await? == self.sbu_pull_ups {
            return Ok(());
        }
        d.sbu().set_pullups(self.sbu_pull_ups).await
    }

    async fn orientation(&self, d: &Dongle) -> Result<()> {
        if Way::from(d.plug().orientation().await?) == self.plug_orientation {
            return Ok(());
        }
        d.plug().set_orientation(self.plug_orientation.into()).await
    }

    async fn plug(&self, d: &Dongle) -> Result<()> {
        if Switch::of(&d.plug().vbus_mode().await?)? == self.plug_vbus {
            return Ok(());
        }
        d.plug().set_vbus_mode(self.plug_vbus.into()).await
    }

    async fn data(&self, d: &Dongle) -> Result<()> {
        if (d.plug().data().await? == DataPath::Connected) == self.plug_data_connected {
            return Ok(());
        }
        let path = if self.plug_data_connected {
            DataPath::Connected
        } else {
            DataPath::Cut
        };
        d.plug().set_data(path).await
    }

    async fn button(&self, d: &Dongle) -> Result<()> {
        if Press::of(d.inputs().button_action().await?)? == self.button_action {
            return Ok(());
        }
        d.inputs()
            .set_button_action(self.button_action.into())
            .await
    }

    async fn window(&self, d: &Dongle) -> Result<()> {
        if window_us(d).await? == self.meter_window_us {
            return Ok(());
        }
        d.device()
            .settings()
            .set_meter_window(Second::new(Prefix::Micro, self.meter_window_us))
            .await
    }
}
