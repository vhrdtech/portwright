//! The production test of a rev B board on the test jig (`pw-hwtest`, CORE-30): one board after another, each with a
//! result file of its own, and a summary of the batch.
//!
//! [catalog] lists the steps, [steps] carries them out, [run] orders them for one board and keeps it safe, [batch]
//! takes one board after another, [operator] is what the person at the jig sees. The jig is behind [jig::Jig], the
//! computer behind the bring-up runner's [Site], whose limits, values and files are used here too.

pub mod batch;
pub mod catalog;
pub mod cli;
pub mod jig;
pub mod operator;
pub mod report;
pub mod run;
#[cfg(feature = "mock")]
pub mod sim;
pub mod steps;

use std::sync::Arc;
use std::time::Duration;

use portwright_core::first_flash::{Boards, RomBoard, rom_boards};
use portwright_core::image::FirmwareImage;
use portwright_core::{DeviceEntry, Dongle, Error};

use crate::bringup::record::Record;
use crate::bringup::report::{CheckResult, Value};
use crate::bringup::restore::Found;
use crate::bringup::site::{Site, UsbSeen};
use crate::bringup::{hub_of, is_behind};
use jig::{CcEnd, CcPin, Connector, Jig, JigError, Node, RpLevel, Supply};

/// The jig and the computer it hangs on.
pub trait Rig: Send + Sync {
    fn jig(&self) -> &dyn Jig;
    fn site(&self) -> &dyn Site;
    /// Where a board without firmware is looked for.
    fn boards(&self) -> Boards;
}

/// VBUS of a step that says nothing else.
const VBUS_V: f64 = 5.0;
/// Current limit of the receptacle's supply while nothing is loaded: what a USB 2.0 port gives.
const RUN_LIMIT_A: f64 = 0.5;
/// Ramp of every supply (verify_b153b.md PWR-1).
const RAMP: Duration = Duration::from_millis(10);
/// How long a board has to show up on USB, or a USB device to come or go. After it the board counts as not there.
const USB_WAIT: Duration = Duration::from_secs(10);
/// Pause between two looks at the USB listing.
const LOOK_EVERY: Duration = Duration::from_millis(250);

/// Why a step ended before its end.
#[derive(Debug)]
pub enum Halt {
    /// The board did not do what it must: it fails.
    Board(String),
    /// The jig or its computer: nothing is known about the board.
    Bench(String),
}

impl From<Error> for Halt {
    /// An answer of the board, or none.
    fn from(e: Error) -> Self {
        Halt::Board(e.to_string())
    }
}

impl From<JigError> for Halt {
    fn from(e: JigError) -> Self {
        Halt::Bench(e.to_string())
    }
}

/// The computer's own trouble with USB, which is not the board's.
fn listing(e: Error) -> Halt {
    Halt::Bench(e.to_string())
}

/// What a board's test tells while it goes.
#[derive(Clone, Copy, Debug)]
pub enum Event<'a> {
    Start(&'static catalog::Step),
    Value(&'a Value),
    End(&'static catalog::Step, &'a CheckResult),
}

/// Called with every [Event].
pub type OnEvent = Box<dyn FnMut(Event<'_>) + Send>;

/// What a step works with.
pub struct Cx {
    pub(crate) rig: Arc<dyn Rig>,
    pub(crate) image: Arc<FirmwareImage>,
    /// USB path of the jig's port, or of a hub on it. Needed when other Portwrights are on the computer.
    pub(crate) usb_port: Option<String>,
    /// The board, `None` while it is not powered or runs no firmware.
    pub(crate) dongle: Option<Dongle>,
    /// How the board's outputs were at its start, all off.
    pub(crate) at_start: Option<Found>,
    /// Known once the board was seen on USB.
    pub(crate) serial: Option<String>,
    pub(crate) firmware: Option<String>,
    pub(crate) values: Vec<Value>,
    pub(crate) on_event: OnEvent,
}

impl Record for Cx {
    fn take(&mut self, value: Value) {
        (self.on_event)(Event::Value(&value));
        self.values.push(value);
    }
}

/// A board on USB.
pub(crate) enum Seen {
    Bootloader(RomBoard),
    Firmware(DeviceEntry),
}

/// A limit from `min` to `max`.
pub(crate) type Range = (Option<f64>, Option<f64>);

/// `centre` give or take `percent`.
pub(crate) fn percent(centre: f64, percent: f64) -> Range {
    around(centre, centre * percent / 100.0)
}

/// `centre` give or take `by`.
pub(crate) fn around(centre: f64, by: f64) -> Range {
    (Some(centre - by), Some(centre + by))
}

pub(crate) fn at_least(min: f64) -> Range {
    (Some(min), None)
}

pub(crate) fn at_most(max: f64) -> Range {
    (None, Some(max))
}

impl Cx {
    pub(crate) fn jig(&self) -> &dyn Jig {
        self.rig.jig()
    }

    pub(crate) async fn wait(&self, time: Duration) {
        self.rig.site().wait(time).await;
    }

    pub(crate) fn board(&self) -> Result<&Dongle, Halt> {
        self.dongle
            .as_ref()
            .ok_or_else(|| Halt::Board("the board does not answer".to_owned()))
    }

    /// Takes the voltage of `node` down without a limit.
    pub(crate) async fn volts(&mut self, name: &str, node: Node) -> Result<f64, Halt> {
        let v = self.jig().volts(node).await?;
        self.measured(name, v, "V");
        Ok(v)
    }

    /// Takes the voltage of `node` down, which must be in `range`.
    pub(crate) async fn volts_in(
        &mut self,
        name: &str,
        node: Node,
        range: Range,
        source: &str,
    ) -> Result<f64, Halt> {
        let v = self.jig().volts(node).await?;
        self.within(name, v, "V", range, source);
        Ok(v)
    }

    pub(crate) async fn supply(
        &self,
        at: Connector,
        volts: f64,
        limit_a: f64,
    ) -> Result<(), Halt> {
        let supply = Supply {
            volts,
            limit_a,
            ramp: RAMP,
        };
        Ok(self.jig().supply(at, Some(supply)).await?)
    }

    /// The jig as a plain computer: 5 V and the default Rp on CC1 of the receptacle.
    pub(crate) async fn supply_as_host(&self) -> Result<(), Halt> {
        let rp = CcEnd::Rp(RpLevel::Default);
        self.jig()
            .cc(Connector::Receptacle, CcPin::Cc1, rp)
            .await?;
        self.supply(Connector::Receptacle, VBUS_V, RUN_LIMIT_A)
            .await
    }

    /// Everything of the jig off, the link to the board closed.
    pub(crate) async fn power_down(&mut self) -> Result<(), Halt> {
        self.close().await;
        Ok(self.jig().all_off().await?)
    }

    /// Starts the board anew on 5 V and connects to its firmware.
    pub(crate) async fn power_up(&mut self) -> Result<(), Halt> {
        self.power_down().await?;
        self.supply_as_host().await?;
        self.connect().await
    }

    pub(crate) async fn close(&mut self) {
        if let Some(d) = self.dongle.take() {
            // closing the link to a board that left has nothing more to say
            _ = d.close().await;
        }
    }

    /// Whether the device at `path` can be the board on the jig.
    fn is_on_jig(&self, path: &str) -> bool {
        self.usb_port.as_deref().is_none_or(|p| is_behind(path, p))
    }

    fn is_the_board(&self, serial: &str) -> bool {
        self.serial.as_deref().is_none_or(|s| s == serial)
    }

    /// The board in its ROM bootloader, `None` while there is none.
    pub(crate) async fn rom_board(&self) -> Result<Option<RomBoard>, Halt> {
        let mut found = rom_boards(&self.rig.boards()).await.map_err(listing)?;
        found.retain(|b| self.is_on_jig(&b.path) && self.is_the_board(&b.serial));
        only(found)
    }

    /// Waits for the board in either state, for [USB_WAIT] at most.
    pub(crate) async fn wait_for_board(&self) -> Result<Option<Seen>, Halt> {
        let mut waited = Duration::ZERO;
        loop {
            if let Some(rom) = self.rom_board().await? {
                return Ok(Some(Seen::Bootloader(rom)));
            }
            if let Some(entry) = self.listed().await? {
                return Ok(Some(Seen::Firmware(entry)));
            }
            if waited >= USB_WAIT {
                return Ok(None);
            }
            self.wait(LOOK_EVERY).await;
            waited += LOOK_EVERY;
        }
    }

    /// Waits for the board in its ROM bootloader, for [USB_WAIT] at most.
    pub(crate) async fn wait_for_rom(&self) -> Result<Option<RomBoard>, Halt> {
        let mut waited = Duration::ZERO;
        loop {
            let found = self.rom_board().await?;
            if found.is_some() || waited >= USB_WAIT {
                return Ok(found);
            }
            self.wait(LOOK_EVERY).await;
            waited += LOOK_EVERY;
        }
    }

    /// The board's running firmware on USB, not opened; `None` while it is not listed.
    pub(crate) async fn listed(&self) -> Result<Option<DeviceEntry>, Halt> {
        let mut found = self.rig.site().dongles().await.map_err(listing)?;
        found.retain(|e| self.is_on_jig(&e.path) && self.is_the_board(&e.serial));
        only(found)
    }

    /// Opens the board once it is listed and answers, for [USB_WAIT] at most.
    pub(crate) async fn connect(&mut self) -> Result<(), Halt> {
        self.close().await;
        let mut waited = Duration::ZERO;
        let dongle = loop {
            let last = match self.try_connect().await? {
                Ok(d) => break d,
                Err(e) => e,
            };
            if waited >= USB_WAIT {
                return Err(last.into());
            }
            self.wait(LOOK_EVERY).await;
            waited += LOOK_EVERY;
        };
        self.serial = Some(dongle.entry().serial.clone());
        self.firmware = Some(dongle.device().firmware_version().await?.to_string());
        if self.at_start.is_none() {
            self.at_start = Some(Found::read(&dongle).await?);
        }
        self.dongle = Some(dongle);
        Ok(())
    }

    async fn try_connect(&self) -> Result<portwright_core::Result<Dongle>, Halt> {
        let Some(entry) = self.listed().await? else {
            let what = "the board's firmware does not show up on USB".to_owned();
            return Ok(Err(Error::NoDevice(what)));
        };
        let open = async {
            let dongle = Dongle::open_entry(entry).await?;
            // a link that opened to a board on its way down does not answer this
            dongle.device().boot_count().await?;
            Ok(dongle)
        };
        Ok(open.await)
    }

    /// USB path of the board's own hub.
    pub(crate) fn hub_path(&self) -> Result<String, Halt> {
        Ok(hub_of(&self.board()?.entry().path)?)
    }

    pub(crate) async fn usb(&self) -> Result<Vec<UsbSeen>, Halt> {
        self.rig.site().usb().await.map_err(listing)
    }

    /// Waits until a USB device is listed at `path` or none is, as `is_there` says, for [USB_WAIT] at most. What is
    /// there at the end.
    pub(crate) async fn wait_at(
        &self,
        path: &str,
        is_there: bool,
    ) -> Result<Option<UsbSeen>, Halt> {
        let mut waited = Duration::ZERO;
        loop {
            let seen = self.usb().await?.into_iter().find(|d| d.path == path);
            if seen.is_some() == is_there || waited >= USB_WAIT {
                return Ok(seen);
            }
            self.wait(LOOK_EVERY).await;
            waited += LOOK_EVERY;
        }
    }
}

/// The only one of `found`. Two are the bench's trouble: a step must not work on another board.
fn only<T>(mut found: Vec<T>) -> Result<Option<T>, Halt> {
    if found.len() > 1 {
        return Err(Halt::Bench(format!(
            "{} boards on the computer: name the jig's port with --usb-port",
            found.len()
        )));
    }
    Ok(found.pop())
}
