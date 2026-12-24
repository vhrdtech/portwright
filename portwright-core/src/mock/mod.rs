//! [portwright_mock], a dongle in the same process, and what of it needs this library: [MockDeviceExt] opens a mock as a
//! [Dongle], [rom] and [blank] simulate the STM32 ROM bootloader of an update and a first flash, [release] serves
//! firmware releases, [swd_target] is the debug probe with a target behind it.
//!
//! ```no_run
//! # async fn demo() -> portwright_core::Result<()> {
//! use portwright_core::mock::{MockDevice, MockDeviceExt as _};
//!
//! let mock = MockDevice::start("tests/plug");
//! let dongle = mock.open().await?;
//! assert_eq!(dongle.device().variant().await?, portwright_core::api::BoardVariant::Main);
//! # Ok(()) }
//! ```

pub mod blank;
pub(crate) mod boot_page;
pub mod release;
pub(crate) mod rom;
pub mod swd_target;

use std::sync::Arc;

pub use portwright_mock::*;

use crate::device::DeviceEntry;
use crate::{Dongle, Result};

/// A [MockDevice] as this library reaches dongles.
pub trait MockDeviceExt {
    /// The entry to open it with [Dongle::open_entry].
    fn entry(&self) -> DeviceEntry;

    /// The entry as `pw device list` shows a dongle on a bench: its serial, the USB path [BENCH_USB_PATH] and the
    /// API version, still reaching this mock.
    fn bench_entry(&self) -> impl Future<Output = DeviceEntry> + Send;

    /// The same entry at the USB path `usb_path`, for a bench with several dongles.
    fn bench_entry_at(&self, usb_path: &str) -> impl Future<Output = DeviceEntry> + Send;

    /// Opens the mock as a [Dongle].
    fn open(&self) -> impl Future<Output = Result<Dongle>> + Send;

    /// The dongle's debug probe, attached to the SWD target of its scene ([swd_target]): what a bench's host opens
    /// for `pw swd memtest`.
    fn probes(&self) -> Arc<swd_target::MockProbes>;
}

impl MockDeviceExt for MockDevice {
    fn entry(&self) -> DeviceEntry {
        DeviceEntry::in_process(self.path())
    }

    async fn bench_entry(&self) -> DeviceEntry {
        self.bench_entry_at(BENCH_USB_PATH).await
    }

    async fn bench_entry_at(&self, usb_path: &str) -> DeviceEntry {
        let state = self.state().await;
        let mut entry = DeviceEntry::bench(self.path(), &state.serial, &state.label, usb_path);
        entry.api_version = Some(self.handle().api_version().await);
        entry.board = self.handle().usb_board().await;
        entry
    }

    async fn open(&self) -> Result<Dongle> {
        Dongle::open_entry(self.entry()).await
    }

    fn probes(&self) -> Arc<swd_target::MockProbes> {
        swd_target::MockProbes::new(self.handle())
    }
}
