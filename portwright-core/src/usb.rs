//! An unplug without touching the cable (CLI-26): `plug.usb_cycle` on the dongle, then a wait until the host's OS
//! lists the device under test again.
//!
//! The dongle times the off period. The wait is the host's: it watches the OS's USB device list for the device's
//! VID:PID with a new device id (a re-enumerated device gets a new bus address), from just before the cycle, so an
//! enumeration that finishes before the dongle's answer arrives still counts. The time it reports starts when the
//! answer arrives, which is when data is connected again. A mock dongle (CORE-17) answers the wait from its scene,
//! on the scene clock.

use std::collections::HashSet;
use std::fmt;
use std::pin::Pin;
use std::str::FromStr;
use std::time::{Duration, Instant};

use futures_core::Stream;
use portwright_api::VbusState;
use ww_si::Second;

use crate::device::ConnectTo;
use crate::{Dongle, Error, Result};

/// Longest off time of a cycle the firmware takes (`portwright_board::power::MAX_CYCLE_OFF_MS`); a longer one is
/// `InvalidArgument`.
pub const OFF_MAX: Duration =
    Duration::from_millis(portwright_board::power::MAX_CYCLE_OFF_MS as u64);

/// A USB device's vendor and product id, written `0bda:9210` as `lsusb` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct VidPid {
    pub vid: u16,
    pub pid: u16,
}

impl fmt::Display for VidPid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04x}:{:04x}", self.vid, self.pid)
    }
}

/// A string that is not `VID:PID` in hex.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{0:?}: expected VID:PID in hex, e.g. 0bda:9210")]
pub struct BadVidPid(pub String);

impl FromStr for VidPid {
    type Err = BadVidPid;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let bad = || BadVidPid(s.to_owned());
        let (vid, pid) = s.trim().split_once(':').ok_or_else(bad)?;
        let hex = |h: &str| {
            let h = h.strip_prefix("0x").unwrap_or(h);
            if h.is_empty() || h.len() > 4 {
                return None;
            }
            u16::from_str_radix(h, 16).ok()
        };
        Ok(VidPid {
            vid: hex(vid).ok_or_else(bad)?,
            pid: hex(pid).ok_or_else(bad)?,
        })
    }
}

/// What to wait for after a cycle: the device, and for how long.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsbWait {
    pub device: VidPid,
    pub timeout: Duration,
}

/// The end of a wait: how long it took until the OS listed the device again, `None` when it did not within the
/// timeout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WaitResult {
    pub device: VidPid,
    pub timeout: Duration,
    pub listed_after: Option<Duration>,
}

/// One USB cycle as it went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UsbCycle {
    /// Plug VBUS when data was connected again.
    pub vbus: VbusState,
    /// The wait, when one was asked for.
    pub wait: Option<WaitResult>,
}

impl Dongle {
    /// Cuts USB data to the device under test for `off` and connects it again (with `with_vbus` plug VBUS too, a real
    /// unplug), then with `wait` waits until the OS lists that device again. A wait that runs out is no error: its
    /// [WaitResult::listed_after] is `None`.
    pub async fn usb_cycle(
        &self,
        off: Duration,
        with_vbus: bool,
        wait: Option<UsbWait>,
    ) -> Result<UsbCycle> {
        // past i32 ms the dongle refuses it as it refuses anything over OFF_MAX: InvalidArgument
        let off_ms = i32::try_from(off.as_millis()).unwrap_or(i32::MAX);
        let watch = match (&wait, &self.entry().connect) {
            (Some(w), ConnectTo::Usb { .. }) => Some(OsWatch::start(w.device).await?),
            _ => None,
        };
        let vbus = self
            .plug()
            .usb_cycle(Second::milli(off_ms), with_vbus)
            .await?;
        let reconnected = Instant::now();
        let Some(w) = wait else {
            return Ok(UsbCycle { vbus, wait: None });
        };
        let listed_after = match (watch, &self.entry().connect) {
            (Some(watch), _) => watch.wait(w, reconnected).await?,
            #[cfg(feature = "mock")]
            (None, ConnectTo::InProcess(path)) => {
                crate::mock::wait_listed(path, (w.device.vid, w.device.pid), w.timeout)
                    .await
                    .flatten()
            }
            (None, _) => None,
        };
        Ok(UsbCycle {
            vbus,
            wait: Some(WaitResult {
                device: w.device,
                timeout: w.timeout,
                listed_after,
            }),
        })
    }
}

/// The OS's USB device list from just before a cycle: the ids `device` had then and the hotplug events since.
struct OsWatch {
    events: nusb::hotplug::HotplugWatch,
    before: HashSet<nusb::DeviceId>,
}

impl OsWatch {
    async fn start(device: VidPid) -> Result<Self> {
        // watching first: a device listed after the list below is in the events
        let events =
            nusb::watch_devices().map_err(|e| Error::Link(format!("watching USB devices: {e}")))?;
        let before = nusb::list_devices()
            .await
            .map_err(|e| Error::Link(format!("listing USB devices: {e}")))?
            .filter(|d| matches(device, d))
            .map(|d| d.id())
            .collect();
        Ok(OsWatch { events, before })
    }

    /// Waits until `w.device` is listed with an id it didn't have before the cycle; the time since `from`.
    async fn wait(mut self, w: UsbWait, from: Instant) -> Result<Option<Duration>> {
        let deadline = tokio::time::Instant::from_std(from + w.timeout);
        loop {
            let next = std::future::poll_fn(|cx| Pin::new(&mut self.events).poll_next(cx));
            match tokio::time::timeout_at(deadline, next).await {
                Err(_elapsed) => return Ok(None),
                Ok(None) => return Err(Error::Link("the USB hotplug watch ended".to_owned())),
                Ok(Some(nusb::hotplug::HotplugEvent::Connected(d)))
                    if matches(w.device, &d) && !self.before.contains(&d.id()) =>
                {
                    return Ok(Some(from.elapsed()));
                }
                Ok(Some(_)) => {}
            }
        }
    }
}

fn matches(device: VidPid, d: &nusb::DeviceInfo) -> bool {
    d.vendor_id() == device.vid && d.product_id() == device.pid
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vid_pid_parses_as_lsusb_writes_it() {
        let id: VidPid = "0bda:9210".parse().unwrap();
        assert_eq!(
            id,
            VidPid {
                vid: 0x0bda,
                pid: 0x9210
            }
        );
        assert_eq!(id.to_string(), "0bda:9210");
        assert_eq!(
            "0x1209:0x1".parse::<VidPid>().unwrap().to_string(),
            "1209:0001"
        );
        assert_eq!(
            "C0DE:CAFE".parse::<VidPid>().unwrap().to_string(),
            "c0de:cafe"
        );
        for bad in ["", "0bda", "0bda:", ":9210", "0bda:92100", "xyz:1", "1:2:3"] {
            assert!(bad.parse::<VidPid>().is_err(), "{bad}");
        }
    }
}
