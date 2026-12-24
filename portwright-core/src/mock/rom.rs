//! The STM32 ROM bootloader of a mock dongle (CLI-60): a firmware update of an in-process dongle runs the same
//! [update_with] as over USB, with a simulated ROM that shows up after `device.boot.reboot(Updater)`. When the ROM
//! leaves, the boot page decides ([super::boot_page]) and the mock boots what was written: an image of
//! [super::release::mock_firmware_elf] makes it report that image's version and variant as a release build; any other
//! image leaves them as they were.

use portwright_board::boot::image::FLASH_START;
use portwright_board::boot::{BootWord, Entry};
use wire_weaver_client::follow::Bus;
use wire_weaver_client::{DeviceInfo, UsbDevice, UsbId, UsbPath};
use ww_boot_rom::Timeouts;
use ww_stm32_dfu::proto::{ROM_DFU_PID, ST_VID};
use ww_stm32_dfu::sim::SimStm32Dfu;

use super::MockHandle;
use super::boot_page::{self, Outcome};
use crate::any_line::AnyLine;
use crate::device::DeviceEntry;
use crate::first_flash::Site;
use crate::update::{FirmwareImage, UpdateReport, UpdateStep, rom_serial, update_with};
use crate::variant::VariantChange;
use crate::{Error, Result};

/// The STM32G0B1CE's ROM DFU alternate setting 0: 256 pages of 2 KiB.
const G0B1_FLASH_LAYOUT: &str = "@Internal Flash  /0x08000000/256*002Kg";
/// The G0 ROM's transfer size and flash word.
const TRANSFER_SIZE_BYTES: usize = 1024;
const FLASH_WORD_BYTES: usize = 8;

/// Updates the in-process dongle `dongle` reaches under `path` through a simulated ROM bootloader.
pub(crate) async fn update(
    dongle: AnyLine,
    path: &str,
    image: (&FirmwareImage, VariantChange),
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<UpdateReport> {
    let mock = super::running(path)
        .ok_or_else(|| Error::NoDevice(format!("no mock dongle runs under {path}")))?;
    let (uid, reboots, page) = mock.with(|s| (s.uid, s.reboots.len(), s.boot_page)).await;
    let uid_hex = dongle.uid().await.ok();
    let entry = dongle.entry().clone();
    let serial = rom_serial(&entry, uid_hex.as_deref());
    let sim = SimStm32Dfu::with_layout(
        G0B1_FLASH_LAYOUT,
        uid_words(uid),
        TRANSFER_SIZE_BYTES,
        FLASH_WORD_BYTES,
    );
    if let Some(page) = page {
        sim.preload(FLASH_START, &boot_page::page_as(page));
    }
    let mut bus = RomBus {
        mock,
        sim,
        entry: entry.clone(),
        serial,
        reboots,
        booted: false,
    };
    let mut report = update_with(&mut bus, dongle, image, &Timeouts::default(), on_step).await?;
    // a scene's serial number is not one the ROM's own derives from; the host lists the dongle under the scene's
    report.serial.clone_from(&entry.serial);
    report.seconds = rom_seconds(report.bytes);
    Ok(report)
}

/// Seconds a dongle's ROM bootloader takes for an image of `bytes`, from the updates measured on B153A (CLI-10:
/// about 44 s for 415 KB): the mock reports this instead of its own few milliseconds, so a transcript is the same
/// on every run.
pub(crate) fn rom_seconds(bytes: usize) -> f64 {
    const REBOOTS_S: f64 = 3.0;
    const BYTES_PER_S: f64 = 10_000.0;
    // one division: 3.8248, not 3.8247999999999998
    (REBOOTS_S * BYTES_PER_S + bytes as f64) / BYTES_PER_S
}

/// The mock's UID as the three words the ROM builds its serial number from.
pub(super) fn uid_words(uid: [u8; 12]) -> [u32; 3] {
    let w =
        |i: usize| u32::from_le_bytes([uid[i * 4], uid[i * 4 + 1], uid[i * 4 + 2], uid[i * 4 + 3]]);
    [w(0), w(1), w(2)]
}

/// The USB bus as the update sees it: nothing new until the firmware asked to reboot, then the ROM bootloader,
/// then, once the ROM has left, the firmware it started.
struct RomBus {
    mock: MockHandle,
    sim: SimStm32Dfu,
    /// The dongle as it was listed before.
    entry: DeviceEntry,
    serial: String,
    /// Reboot requests the mock had seen before the update.
    reboots: usize,
    booted: bool,
}

impl RomBus {
    /// The mock starts what the ROM wrote, or the ROM again.
    async fn boot(&mut self) {
        if self.booted {
            return;
        }
        match boot_page::start(&self.sim, Entry::Jump, &mut BootWord::default()) {
            Outcome::Rom => self.sim.reset(),
            Outcome::Firmware(firmware) => {
                self.booted = true;
                if let Some(f) = firmware {
                    self.mock.boot(f.version, f.variant).await;
                }
            }
        }
    }
}

impl Bus for RomBus {
    async fn list(&mut self) -> anyhow::Result<Vec<DeviceInfo>> {
        let reboots = self.mock.with(|s| s.reboots.len()).await;
        if reboots == self.reboots {
            return Ok(vec![]);
        }
        if self.sim.left().is_some() {
            self.boot().await;
        }
        if self.booted {
            return Ok(vec![DeviceInfo {
                location: "in_process".into(),
                manufacturer: "vhrd.tech".into(),
                product: "portwright".into(),
                serials: vec![self.serial.clone()],
                user_label: String::new(),
                api: Some(wire_weaver_client::ApiInfo {
                    gid: crate::device::API_GID.into(),
                    version: semver::Version::new(0, 0, 0),
                    signature: wire_weaver_client::ww_version::ApiHashOwned { hash: vec![] },
                    short_name: None,
                    board: None,
                }),
                usb: None,
            }]);
        }
        Ok(vec![DeviceInfo {
            location: format!("sim {ST_VID:04x}:{ROM_DFU_PID:04x}"),
            manufacturer: "STMicroelectronics".into(),
            product: "STM32  BOOTLOADER".into(),
            serials: vec![self.serial.clone()],
            user_label: String::new(),
            api: None,
            usb: Some(UsbDevice {
                id: UsbId::new(ST_VID, ROM_DFU_PID),
                serial: None,
                path: Some(UsbPath::new("3", &[2])?),
            }),
        }])
    }
}

impl Site for RomBus {
    type Io = SimStm32Dfu;

    async fn open(&self, _serial: &str) -> std::result::Result<SimStm32Dfu, ww_stm32_dfu::Error> {
        Ok(self.sim.clone())
    }

    async fn dongle(&self, _serial: &str) -> Result<DeviceEntry> {
        Ok(self.entry.clone().relisted().await)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use portwright_board::calibration::{Calibration, Constants};

    use crate::any_line::{AnyLine, Line};
    use crate::device::Dongle;
    use crate::first_flash::Boards;
    use crate::mock::release::mock_firmware_elf;
    use crate::mock::{MockDevice, MockDeviceExt as _, OtherLine};
    use crate::update::came_back;
    use crate::update::{FirmwareImage, UpdateStep};
    use crate::variant::VariantChange;
    use crate::{Error, Mismatch};

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mock_dongle_updates_to_a_mock_image() {
        let mock = MockDevice::start("core/rom/update");
        let calibration = Calibration::to_api(Calibration::new(Constants {
            vbus_in_offset_mv: 12,
            ..Default::default()
        }));
        let stored = calibration.clone();
        mock.with(move |s| s.calibration = stored).await;
        let image = FirmwareImage::from_elf(&mock_firmware_elf([0, 25, 0])).unwrap();
        let mut steps = vec![];
        let report = AnyLine::open_entry(mock.entry())
            .await
            .unwrap()
            .update_firmware(
                &Boards::None,
                &image,
                VariantChange::Refuse,
                |step, _, _| {
                    if steps.last() != Some(&step) {
                        steps.push(step);
                    }
                },
            )
            .await
            .unwrap();
        assert_eq!(
            report.old.map(|o| o.to_string()).as_deref(),
            Some("portwright-mock 0.2.0 standard (debug)")
        );
        assert_eq!(
            report.new.to_string(),
            "portwright-mock 0.25.0 standard (release)"
        );
        assert_eq!(report.bytes, image.update_bytes());
        assert_eq!(steps.first(), Some(&UpdateStep::Reboot));
        assert!(steps.contains(&UpdateStep::Write), "{steps:?}");
        let state = mock.state().await;
        assert_eq!(state.firmware_version, [0, 25, 0]);
        assert_eq!(state.reboots, [ww_dfu::BootTarget::Updater]);
        assert_eq!(state.calibration, calibration);

        // a second update finds the ROM again
        let again = mock_firmware_elf([0, 26, 0]);
        let image = FirmwareImage::from_elf(&again).unwrap();
        let dongle = AnyLine::open_entry(mock.entry()).await.unwrap();
        let report = dongle
            .update_firmware(&Boards::None, &image, VariantChange::Refuse, |_, _, _| {})
            .await
            .unwrap();
        assert_eq!(report.new.version, "0.26.0");
    }

    /// Skew test of CLI-66: a firmware on the wire line before or after this host's is refused by the typed client,
    /// with the line named, and updated all the same.
    async fn updates_from(other: OtherLine, path: &str, line: Line, version: &str, wire: &str) {
        let mock = MockDevice::start_other_line(path, Default::default(), other);
        // without the descriptors' API version only link setup can tell the line
        let refused = mock.open().await.err();
        assert_wire_line(refused.as_ref(), version, wire);
        // with it, an older line is known before anything connects; a newer one can't be told from this host's
        let listed = mock.bench_entry().await;
        let expected = if line == Line::Older {
            Line::Older
        } else {
            Line::ThisHost
        };
        assert_eq!(listed.api_line(), Some(expected));
        let refused = Dongle::open_entry(listed.clone()).await.err();
        assert_wire_line(refused.as_ref(), version, wire);

        let dongle = AnyLine::open_entry(listed).await.unwrap();
        assert_eq!(dongle.api().line, line);
        let image = FirmwareImage::from_elf(&mock_firmware_elf([0, 30, 0])).unwrap();
        let report = dongle
            .update_firmware(&Boards::None, &image, VariantChange::Refuse, |_, _, _| {})
            .await
            .unwrap();
        assert_eq!(
            (
                report.old_api.version.as_str(),
                report.old_api.wire.as_deref()
            ),
            (version, Some(wire))
        );
        assert_eq!(report.old_api.line, line);
        assert_eq!(
            report.old.map(|o| o.to_string()).as_deref(),
            Some("portwright-mock 0.2.0 (debug)")
        );
        assert_eq!(report.new_api.line, Line::ThisHost);
        assert_eq!(
            report.new.to_string(),
            "portwright-mock 0.30.0 standard (release)"
        );
        assert_eq!(mock.state().await.reboots, [ww_dfu::BootTarget::Updater]);
        assert_eq!(mock.bench_entry().await.api_line(), Some(Line::ThisHost));

        let typed = mock.open().await.unwrap();
        assert_eq!(
            typed.device().firmware_version().await.unwrap().version,
            "0.30.0"
        );
        typed.close().await.unwrap();
    }

    fn assert_wire_line(refused: Option<&Error>, version: &str, wire: &str) {
        let Some(Error::Mismatch(Mismatch::WireLine(line))) = refused else {
            panic!("{refused:?}");
        };
        assert_eq!(line.device_version, version);
        assert_eq!(
            line.device_wire.map(|w| w.to_string()).as_deref(),
            Some(wire)
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mock_on_the_line_before_is_updated_to_this_line() {
        let path = "core/rom/line-before";
        updates_from(OtherLine::Previous, path, Line::Older, "0.10.0", "w3.0").await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn mock_on_the_line_after_is_updated_to_this_line() {
        let path = "core/rom/line-after";
        updates_from(OtherLine::Next, path, Line::Newer, "1.0.0", "w5.0").await;
    }

    /// A dongle that comes back on another line than this host's tells its version, as an update's result.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn back_on_another_line_is_no_error() {
        let path = "core/rom/back-before";
        let mock = MockDevice::start_other_line(path, Default::default(), OtherLine::Previous);
        let listed = mock.bench_entry().await;
        let find = async |_: &str| Ok(listed.clone());
        let (version, api) = came_back(find, &listed.serial, Duration::ZERO)
            .await
            .unwrap();
        assert_eq!(version.to_string(), "portwright-mock 0.2.0 (debug)");
        assert_eq!(api.line, Line::Older);
        assert_eq!(api.wire.as_deref(), Some("w3.0"));
    }
}
