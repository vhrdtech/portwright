//! The bring-up runner for the first rev B boards (`pw-bringup`): every check that needs no jig and no hands, on a
//! board at the other end of an SSH session, into one result file.
//!
//! [catalog] lists the checks, [checks] carries them out, [run] orders them, keeps the board safe and writes the
//! [report]. The computer around the board is a [site::Site], which tests replace with mock dongles.

pub mod catalog;
pub mod checks;
pub mod cli;
pub mod report;
pub mod restore;
pub mod run;
pub mod site;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use portwright_core::api::{VbusMode, VbusState};
use portwright_core::first_flash::Boards;
use portwright_core::image::FirmwareImage;
use portwright_core::{DeviceEntry, Dongle, Error, Result, vbus};
use serde::{Deserialize, Serialize};

use report::{Bound, Limit, Reading, Value};
use site::Site;

/// How the board is set up on the bench.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "snake_case")]
pub enum Setup {
    /// One board on the computer, nothing on its plug or header
    Alone,
    /// The computer to board 1, the plug of board 1 in the receptacle of board 2
    Chain,
    /// A board with a phone or a reMarkable on its plug: VIO, pull-ups and SBU stay off, plug VBUS stays at 5 V
    Device,
}

impl Setup {
    pub const fn name(self) -> &'static str {
        match self {
            Setup::Alone => "alone",
            Setup::Chain => "chain",
            Setup::Device => "device",
        }
    }
}

impl fmt::Display for Setup {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.pad(self.name())
    }
}

/// Die temperature that stops every power step: 35 °C below the 105 °C junction limit. Chosen for the first boards;
/// a rev A board idles at 33.6 °C.
///
/// The reading is approximate: about ±7 °C at 70 °C, so a stop comes at 77 °C at the latest. The firmware converts
/// by the line through the two factory points, TS_CAL1 at 30 °C and TS_CAL2 at 130 °C, each ±5 °C, and the sensor's
/// linearity is up to ±2 °C (DS13560 rev 6, tables 5 and 70; not tested in production). On a chip with a blank
/// TS_CAL2 it takes the typical slope of 2.5 mV/°C (2.3 to 2.7): about ±10 °C. The ADC's error comes on top.
pub const TEMPERATURE_STOP_C: f64 = 70.0;
/// Rise over the start of the run that stops every power step, chosen for the first boards. About ±5 °C: most of
/// the factory points' error cancels, those of slope and linearity stay.
pub const TEMPERATURE_RISE_STOP_C: f64 = 25.0;

/// What the die temperature can and cannot tell, for whoever reads a result.
pub const TEMPERATURE_NOTE: &str = "Die temperatures are approximate: about ±7 °C at 70 °C, about ±5 °C for a rise \
     of 25 °C. The sensor is in the STM32G0. It does not protect the power switches, the relay or the connectors.";

/// Highest VBUS a check switches on: the plug and the header get 5 V, never a higher contract of the computer.
pub const VBUS_MAX_V: f64 = vbus::DEFAULT_MAX_VOLTAGE_V;

/// Port of the board's own hub the plug's USB data is on (HUB-2).
const PLUG_PORT: u8 = 2;

/// How long a board has to come back after it was started, restarted or its hub was reset. Not a limit of a check:
/// after it the board counts as gone.
const COME_BACK: Duration = Duration::from_secs(20);
/// Pause between two looks at the USB listing.
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// Why a check ended early.
#[derive(Debug)]
pub enum Halt {
    /// It does not apply here: the reason.
    NotRun(String),
    /// The board or the computer answered with an error.
    Error(Error),
}

impl From<Error> for Halt {
    fn from(e: Error) -> Self {
        Halt::Error(e)
    }
}

/// What a run tells while it goes.
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    Start(&'static catalog::Check),
    Value(&'a Value),
    End(&'a report::CheckResult),
}

/// Called with every [Event].
pub type OnEvent = Box<dyn FnMut(Event<'_>) + Send + Sync>;

/// What a check works with.
pub struct Cx {
    pub(crate) site: Arc<dyn Site>,
    pub(crate) setup: Setup,
    pub(crate) image: Option<Arc<FirmwareImage>>,
    pub(crate) boards: Boards,
    /// The board the run is about, `None` while its link is down.
    pub(crate) first: Option<Dongle>,
    pub(crate) entry: DeviceEntry,
    /// The board on the first one's plug, once a check of a chain started it.
    pub(crate) second: Option<Dongle>,
    pub(crate) values: Vec<Value>,
    pub(crate) on_event: OnEvent,
    pub(crate) start_temperature_c: Option<f64>,
    /// Set by a failed safety check.
    pub(crate) power_stopped: Option<String>,
}

/// The two boards of a chain; the others have the first only.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Which {
    First,
    Second,
}

impl Cx {
    pub(crate) fn first(&self) -> Result<&Dongle> {
        self.first.as_ref().ok_or_else(gone)
    }

    pub(crate) fn board(&self, which: Which) -> Result<&Dongle> {
        match which {
            Which::First => self.first(),
            Which::Second => self.second.as_ref().ok_or_else(gone),
        }
    }

    fn put(&mut self, name: &str, reading: Reading, limit: Option<Limit>) -> bool {
        let value = Value::new(name, reading, limit);
        let good = value.verdict != report::Verdict::Fail;
        (self.on_event)(Event::Value(&value));
        self.values.push(value);
        good
    }

    /// A number without a limit.
    pub(crate) fn measured(&mut self, name: &str, value: f64, unit: &str) {
        self.put(name, number(value, unit), None);
    }

    /// A text without an expectation.
    pub(crate) fn noted(&mut self, name: &str, value: impl Into<String>) {
        let value = value.into();
        self.put(name, Reading::Text { value }, None);
    }

    /// A number that must be from `min` to `max`, as `source` says. Whether it is.
    pub(crate) fn within(
        &mut self,
        name: &str,
        value: f64,
        unit: &str,
        (min, max): (Option<f64>, Option<f64>),
        source: &str,
    ) -> bool {
        let limit = Limit {
            bound: Bound::Range { min, max },
            source: source.to_owned(),
        };
        self.put(name, number(value, unit), Some(limit))
    }

    /// A text that must be `expected`, as `source` says. Whether it is.
    pub(crate) fn expect(
        &mut self,
        name: &str,
        value: impl Into<String>,
        expected: &str,
        source: &str,
    ) -> bool {
        let limit = Limit {
            bound: Bound::Expected {
                expected: expected.to_owned(),
            },
            source: source.to_owned(),
        };
        let value = value.into();
        self.put(name, Reading::Text { value }, Some(limit))
    }

    /// No later step switches power: `why`. The first reason stays.
    pub(crate) fn stop_power(&mut self, why: String) {
        self.power_stopped.get_or_insert(why);
    }

    /// Reads the die temperature into the values as `name`, and stops power when it is too high.
    pub(crate) async fn read_temperature(&mut self, name: &str) -> Result<f64> {
        let t = self.first()?.meter().temperature().await?;
        // whole degrees: the sensor is not better than that, see [TEMPERATURE_STOP_C]
        let c = (f64::from(t.coord.value) / 1e3).round();
        self.measured(name, c, "°C");
        if c >= TEMPERATURE_STOP_C {
            self.stop_power(format!(
                "die temperature about {c} °C, the stop is at {TEMPERATURE_STOP_C} °C"
            ));
        }
        if let Some(start) = self.start_temperature_c
            && c - start >= TEMPERATURE_RISE_STOP_C
        {
            self.stop_power(format!(
                "die temperature about {c} °C, {} °C above the start; the stop is at {TEMPERATURE_RISE_STOP_C} °C",
                c - start
            ));
        }
        Ok(c)
    }

    /// Whether VBUS_IN is 5 V: with a higher contract nothing is switched through to the plug or the header.
    pub(crate) async fn five_volts_in(&self) -> std::result::Result<(), Halt> {
        let v = self.first()?.meter().reading().await?.vbus_in.to_f64();
        if v > VBUS_MAX_V {
            return Err(Halt::NotRun(format!(
                "VBUS_IN is {v:.2} V: only 5 V goes to the plug and the header"
            )));
        }
        Ok(())
    }

    /// Puts plug VBUS on at 5 V, with the firmware's guard at [VBUS_MAX_V].
    pub(crate) async fn plug_on(&mut self) -> std::result::Result<(), Halt> {
        self.five_volts_in().await?;
        let on = vbus::force_on(VBUS_MAX_V);
        self.first()?.plug().set_vbus_mode(on).await?;
        let state = self.first()?.plug().vbus().await?;
        self.vbus_is("plug_vbus_on", &state, "on");
        Ok(())
    }

    pub(crate) async fn plug_off(&mut self) -> std::result::Result<(), Halt> {
        self.first()?
            .plug()
            .set_vbus_mode(VbusMode::ForceOff)
            .await?;
        let state = self.first()?.plug().vbus().await?;
        self.vbus_is("plug_vbus_off", &state, "off");
        Ok(())
    }

    /// A VBUS switch that must be `expected`. Another state, a cut by the over-current comparator with them, stops
    /// every later power step.
    pub(crate) fn vbus_is(&mut self, name: &str, state: &VbusState, expected: &str) {
        let is = vbus_text(state);
        if !self.expect(name, is.clone(), expected, VBUS_SOURCE) {
            self.stop_power(format!("{name} reads {is:?}, not {expected:?}"));
        }
    }

    /// USB path of the first board's own hub.
    pub(crate) fn hub_path(&self) -> Result<String> {
        self.entry
            .path
            .rsplit_once('.')
            .map(|(hub, _)| hub.to_owned())
            .ok_or_else(|| {
                Error::Link(format!(
                    "USB path {:?} is not behind the board's hub",
                    self.entry.path
                ))
            })
    }

    /// Path every USB device on the plug is at or behind.
    pub(crate) fn plug_path(&self) -> Result<String> {
        Ok(format!("{}.{PLUG_PORT}", self.hub_path()?))
    }

    /// How many USB devices are listed on the plug.
    pub(crate) async fn on_plug(&self) -> Result<usize> {
        let plug = self.plug_path()?;
        let seen = self.site.usb().await?;
        Ok(seen.iter().filter(|d| is_behind(&d.path, &plug)).count())
    }

    /// Waits until some USB device is listed on the plug (`true`) or none is; how long it took, `None` when it did
    /// not come to it within [COME_BACK].
    pub(crate) async fn wait_on_plug(&self, some: bool) -> Result<Option<Duration>> {
        let mut waited = Duration::ZERO;
        while (self.on_plug().await? > 0) != some {
            if waited >= COME_BACK {
                return Ok(None);
            }
            self.site.wait(LOOK_EVERY).await;
            waited += LOOK_EVERY;
        }
        Ok(Some(waited))
    }

    /// Opens a board once it is listed and answers, for [COME_BACK] at most; how long that took.
    pub(crate) async fn connect(&mut self, which: Which) -> Result<Duration> {
        let mut waited = Duration::ZERO;
        loop {
            let last = match self.try_connect(which).await {
                Ok(dongle) => {
                    match which {
                        Which::First => self.first = Some(dongle),
                        Which::Second => self.second = Some(dongle),
                    }
                    return Ok(waited);
                }
                Err(e) => e,
            };
            if waited >= COME_BACK {
                return Err(last);
            }
            self.site.wait(LOOK_EVERY).await;
            waited += LOOK_EVERY;
        }
    }

    async fn try_connect(&self, which: Which) -> Result<Dongle> {
        let plug = self.plug_path()?;
        let listed = self.site.dongles().await?;
        let entry = listed
            .into_iter()
            .find(|e| match which {
                Which::First => e.serial == self.entry.serial,
                Which::Second => is_behind(&e.path, &plug),
            })
            .ok_or_else(|| Error::NoDevice(format!("the {} board is not listed", which.name())))?;
        let dongle = Dongle::open_entry(entry).await?;
        // a link that opened to a board on its way down does not answer this
        dongle.device().boot_count().await?;
        Ok(dongle)
    }

    /// Closes the link to a board, which may be gone already.
    pub(crate) async fn close(&mut self, which: Which) {
        let dongle = match which {
            Which::First => self.first.take(),
            Which::Second => self.second.take(),
        };
        if let Some(d) = dongle {
            // closing the link to a board that left has nothing more to say
            _ = d.close().await;
        }
    }

    /// The board a check of [catalog::Stage::Reset] works on: in a chain the second one, started and connected, since
    /// the first can cut its power when it hangs; else the only one.
    pub(crate) async fn target(&mut self) -> std::result::Result<Which, Halt> {
        if self.setup != Setup::Chain {
            return Ok(Which::First);
        }
        self.plug_on().await?;
        self.connect(Which::Second).await?;
        Ok(Which::Second)
    }
}

impl Which {
    const fn name(self) -> &'static str {
        match self {
            Which::First => "first",
            Which::Second => "second",
        }
    }
}

/// Where the states of a VBUS switch are promised.
const VBUS_SOURCE: &str = "portwright_api Plug::vbus_mode, Header::vbus_sw_mode";

fn number(value: f64, unit: &str) -> Reading {
    Reading::Number {
        value: (value * 1e6).round() / 1e6,
        unit: unit.to_owned(),
    }
}

fn gone() -> Error {
    Error::Link("the board does not answer".to_owned())
}

/// Whether the device at USB path `path` is at `port` or behind it.
fn is_behind(path: &str, port: &str) -> bool {
    path.strip_prefix(port)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// `on`, `off`, `fault`, `tripped: HardwareOverCurrent`
fn vbus_text(state: &VbusState) -> String {
    match state {
        VbusState::Off => "off".to_owned(),
        VbusState::On => "on".to_owned(),
        VbusState::Fault => "fault".to_owned(),
        VbusState::Tripped(why) => format!("tripped: {why:?}"),
        VbusState::Unknown(_) => "a state this build does not know".to_owned(),
    }
}
