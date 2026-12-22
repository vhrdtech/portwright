//! Firmware version and firmware update over USB without a probe (CLI-10, FW-12).
//!
//! The update asks the running firmware to reboot into the STM32 ROM bootloader (`device.boot.reboot(Updater)`),
//! follows the dongle by its USB serial number (the same in the firmware and in the ROM, FW-12) while the image is
//! written and verified over DFU, and connects to the firmware that came back to tell the new version. It talks to
//! the old firmware through [AnyLine], so a firmware on an older wire line of `portwright_api` is updated as well
//! (CLI-66).

use std::fmt;
use std::path::Path;
use std::time::{Duration, Instant};

use serde::Serialize;
use wire_weaver_client::DeviceInfo;
use wire_weaver_client::follow::{self, Bus, Follow};
use ww_boot_rom::ww_stm32_dfu::{self, Image, Stage};
use ww_boot_rom::{Timeouts, UpdateError};

use crate::any_line::{AnyLine, ApiLine, Line};
use crate::device::{DeviceEntry, Dongle};
use crate::{Error, Result};

/// What a firmware says about itself (`device.firmware`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FirmwareVersion {
    pub name: String,
    pub version: String,
    /// First 7 hex digits of the commit it was built from, `None` when built outside git.
    pub git: Option<String>,
    /// Uncommitted changes were present at build time.
    pub dirty: bool,
    pub profile: String,
}

impl FirmwareVersion {
    pub fn from_summary(s: &ww_firmware_info::FirmwareSummaryOwned) -> Self {
        let v = &s.version;
        let (git, dirty) = match &s.git {
            Some(g) => (Some(short_commit(&g.commit)), g.dirty),
            None => (None, false),
        };
        let profile = match &s.profile {
            ww_firmware_info::BuildProfileOwned::Release => "release".to_string(),
            ww_firmware_info::BuildProfileOwned::Debug => "debug".to_string(),
            ww_firmware_info::BuildProfileOwned::Other(name) => name.as_str().to_string(),
            _ => "unknown".to_string(),
        };
        FirmwareVersion {
            name: s.name.as_str().to_string(),
            version: format!("{}.{}.{}", v.major, v.minor, v.patch),
            git,
            dirty,
            profile,
        }
    }
}

/// The first 7 hex digits of a commit id, as `git` abbreviates it.
pub(crate) fn short_commit(commit: &[u8]) -> String {
    let hex: String = commit.iter().map(|b| format!("{b:02x}")).collect();
    hex.chars().take(7).collect()
}

impl fmt::Display for FirmwareVersion {
    /// `portwright 0.20.18 (a1b2c3d-dirty, release)`
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} (", self.name, self.version)?;
        if let Some(git) = &self.git {
            write!(f, "{git}{}, ", if self.dirty { "-dirty" } else { "" })?;
        }
        write!(f, "{})", self.profile)
    }
}

/// A firmware image to write: an ELF file, as `cargo build` makes it.
pub struct FirmwareImage {
    pub(crate) image: Image,
}

impl fmt::Debug for FirmwareImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FirmwareImage")
            .field("bytes", &self.image.len())
            .field("segments", &self.image.segments.len())
            .finish()
    }
}

/// Main flash of the STM32G0B1CE: an image writes only here, never the option bytes or the system memory.
pub const FLASH_START: u32 = 0x0800_0000;
/// Size of the main flash.
pub const FLASH_SIZE_BYTES: u32 = 512 * 1024;

impl FirmwareImage {
    /// The load segments of a firmware ELF, refused when one lies outside the main flash ([FLASH_START],
    /// [FLASH_SIZE_BYTES]): checked before the dongle reboots into its bootloader.
    pub fn from_elf(bytes: &[u8]) -> Result<Self> {
        let image = Image::from_elf(bytes)
            .map_err(|e| Error::Link(format!("reading the firmware ELF: {e}")))?;
        Self::in_flash(image)
    }

    fn in_flash(image: Image) -> Result<Self> {
        let end = u64::from(FLASH_START) + u64::from(FLASH_SIZE_BYTES);
        for s in &image.segments {
            let s_end = u64::from(s.addr) + s.data.len() as u64;
            if s.addr < FLASH_START || s_end > end {
                return Err(Error::Link(format!(
                    "the firmware ELF writes {} bytes at {:#010x}, outside the flash {FLASH_START:#010x}..{end:#010x}",
                    s.data.len(),
                    s.addr
                )));
            }
        }
        Ok(FirmwareImage { image })
    }

    pub fn from_elf_file(path: &Path) -> Result<Self> {
        let bytes = std::fs::read(path)
            .map_err(|e| Error::Link(format!("reading {}: {e}", path.display())))?;
        Self::from_elf(&bytes)
    }

    /// Bytes to write.
    pub fn len(&self) -> usize {
        self.image.len()
    }

    pub fn is_empty(&self) -> bool {
        self.image.is_empty()
    }
}

/// Where an update is, for a progress bar.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum UpdateStep {
    /// Asking the firmware to reboot into the ROM bootloader.
    Reboot,
    /// Waiting for the ROM bootloader to show up on USB.
    WaitBootloader,
    Erase,
    Write,
    Verify,
    /// The first flash changes the option bytes ([crate::first_flash]): the board must keep its power from here on.
    BootButton,
    /// Waiting for the new firmware to show up on USB.
    WaitFirmware,
}

impl fmt::Display for UpdateStep {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            UpdateStep::Reboot => "reboot into the bootloader",
            UpdateStep::WaitBootloader => "wait for the bootloader",
            UpdateStep::Erase => "erase",
            UpdateStep::Write => "write",
            UpdateStep::Verify => "verify",
            UpdateStep::BootButton => "set the boot button",
            UpdateStep::WaitFirmware => "wait for the firmware",
        })
    }
}

/// How an update went.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct UpdateReport {
    /// USB serial number, the same before and after.
    pub serial: String,
    /// `None` when the old firmware's `device.firmware` could not be read.
    pub old: Option<FirmwareVersion>,
    /// The `portwright_api` the old firmware spoke.
    pub old_api: ApiLine,
    pub new: FirmwareVersion,
    /// The `portwright_api` the new firmware speaks: on another line than this host's ([Line]), only the device
    /// contract is reachable, until a firmware of this host's line is written.
    pub new_api: ApiLine,
    /// Bytes written.
    pub bytes: usize,
    pub seconds: f64,
}

/// Timeouts of the steps of an update.
pub type UpdateTimeouts = Timeouts;

impl crate::levels::Device<'_> {
    /// The running firmware's name, version and build.
    pub async fn firmware_version(&self) -> Result<FirmwareVersion> {
        Ok(FirmwareVersion::from_summary(&self.firmware().await?))
    }
}

impl AnyLine {
    /// Updates the firmware of this dongle and connects to the new one. See [update_with] for what happens.
    pub async fn update_firmware(
        self,
        image: &FirmwareImage,
        mut on_step: impl FnMut(UpdateStep, u64, u64),
    ) -> Result<UpdateReport> {
        #[cfg(feature = "mock")]
        if let crate::device::ConnectTo::InProcess(path) = &self.entry().connect {
            let path = path.clone();
            return crate::mock::rom::update(self, &path, image, &mut on_step).await;
        }
        update_with(
            self,
            image,
            &mut follow::UsbBus,
            async |info: &DeviceInfo| {
                let serial = info.serials.first().cloned().unwrap_or_default();
                ww_stm32_dfu::usb::NusbIo::open_by_serial(&serial, 0).await
            },
            async |serial: &str| {
                let entries = crate::device::list().await?;
                let sel = crate::Selector::Serial(serial.to_string());
                Ok(crate::device::select(&entries, Some(&sel))?.clone())
            },
            Timeouts::default(),
            &mut on_step,
        )
        .await
    }
}

/// The USB serial number the ROM bootloader reports for this dongle: the firmware's own serial when it is already in
/// the ROM's 12-hex form (FW-12), else computed from the UID (older firmware, which has no `device.boot` anyway).
pub(crate) fn rom_serial(entry: &DeviceEntry, uid_hex: Option<&str>) -> String {
    if entry.serial.len() == 12 {
        return entry.serial.clone();
    }
    let words = uid_hex.filter(|h| h.len() == 24).and_then(|h| {
        let word = |i: usize| u32::from_str_radix(&h[i * 8..i * 8 + 8], 16).ok();
        // the UID is shown as the bytes of UID[0], UID[1], UID[2], little-endian
        let le = |i: usize| word(i).map(u32::swap_bytes);
        Some([le(0)?, le(1)?, le(2)?])
    });
    match words {
        Some(w) => ww_boot_rom::stm32_serial(w),
        None => entry.serial.clone(),
    }
}

/// The update, with the bus, the DFU interface and how to find the dongle again given (a simulation in the tests):
/// 1. read the old firmware's version, on whatever wire line it is, and refuse a rev A board ([refuse_rev_a]),
/// 2. `device.boot.reboot(Updater)`, close the link,
/// 3. wait for the ROM bootloader with the same serial, erase, write and verify `image`, jump to it,
/// 4. wait for the firmware to come back, `find` it by serial and read its version ([came_back]).
pub async fn update_with<I: ww_stm32_dfu::DfuIo>(
    dongle: AnyLine,
    image: &FirmwareImage,
    bus: &mut impl Bus,
    open: impl AsyncFn(&DeviceInfo) -> std::result::Result<I, ww_stm32_dfu::Error>,
    find: impl AsyncFn(&str) -> Result<DeviceEntry>,
    timeouts: Timeouts,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<UpdateReport> {
    let started = Instant::now();
    let to_app = timeouts.to_app;
    let entry = dongle.entry().clone();
    let old = dongle.firmware_version().await.ok();
    let old_api = dongle.api().clone();
    let uid = dongle.uid().await.ok();
    let serial = rom_serial(&entry, uid.as_deref());

    refuse_rev_a(&dongle).await?;
    on_step(UpdateStep::Reboot, 0, 1);
    dongle.reboot(ww_dfu::BootTarget::Updater).await?;
    // the firmware resets right away: the link is gone, closing it can fail
    let _gone = dongle.close().await;
    on_step(UpdateStep::WaitBootloader, 0, 1);

    let mut progress = |stage: Stage, done: u64, total: u64| {
        let step = match stage {
            Stage::Erase => UpdateStep::Erase,
            Stage::Write => UpdateStep::Write,
            Stage::Verify => UpdateStep::Verify,
        };
        on_step(step, done, total);
    };
    // the wait for the firmware is the last thing `stm32_dfu_update_with` does: the bar says so from the verify end
    ww_boot_rom::stm32_dfu_update_with(
        &Follow::new(&serial),
        bus,
        open,
        &image.image,
        None,
        &mut progress,
        timeouts,
    )
    .await
    .map_err(follow_error)?;

    let (new, new_api) = came_back(find, &serial, to_app).await?;
    Ok(UpdateReport {
        serial,
        old,
        old_api,
        new,
        new_api,
        bytes: image.len(),
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// Refuses a board that reports revision A. The firmware is for rev B, whose green LED is on PD1: on rev A that pin
/// switches the header's VBUS.
pub(crate) async fn refuse_rev_a(dongle: &AnyLine) -> Result<()> {
    match dongle.board_revision().await? {
        Some(revision) if revision.trim() == "A" => Err(Error::Incompatible(
            "the board is revision A, and this version works on revision B only; the last firmware for revision A is \
             release v0.38.0 (tag rev-a-final), written with portwright 0.38.0"
                .to_owned(),
        )),
        _ => Ok(()),
    }
}

/// The firmware that came back after an update, listed by `serial` and read within `within`: a firmware that just
/// enumerated can take a moment to answer, so the listing and the read are tried again every [RETRY_PAUSE].
pub(crate) async fn came_back(
    find: impl AsyncFn(&str) -> Result<DeviceEntry>,
    serial: &str,
    within: Duration,
) -> Result<(FirmwareVersion, ApiLine)> {
    answered(within, async || read_back(find(serial).await?).await).await
}

/// The version and API of the firmware `entry` lists. The line its USB descriptors name picks the client before
/// anything connects: this host's on this host's line, the dynamic client ([AnyLine]) on any other, where the new
/// version is the update's result and no error.
async fn read_back(entry: DeviceEntry) -> Result<(FirmwareVersion, ApiLine)> {
    if entry.api_line() == Some(Line::ThisHost) {
        let back = Dongle::open_entry(entry).await?;
        let new = back.device().firmware_version().await;
        let api = back.api();
        let _closed = back.close().await;
        return Ok((new?, api));
    }
    let back = AnyLine::open_entry(entry).await?;
    let new = back.firmware_version().await;
    let api = back.api().clone();
    let _closed = back.close().await;
    Ok((new?, api))
}

/// How long [answered] waits between two tries.
const RETRY_PAUSE: Duration = Duration::from_millis(200);

/// `attempt` until it answers `Ok`, again every [RETRY_PAUSE] while `within` lasts; its last error after that.
pub(crate) async fn answered<T>(
    within: Duration,
    attempt: impl AsyncFn() -> Result<T>,
) -> Result<T> {
    let deadline = tokio::time::Instant::now() + within;
    loop {
        match attempt().await {
            Ok(answer) => return Ok(answer),
            Err(e) if tokio::time::Instant::now() + RETRY_PAUSE > deadline => return Err(e),
            Err(_not_yet) => tokio::time::sleep(RETRY_PAUSE).await,
        }
    }
}

fn follow_error(e: UpdateError) -> Error {
    match e {
        UpdateError::Follow(follow::FollowError::Timeout { .. }) => {
            Error::Timeout(format!("firmware update: {e}"))
        }
        e => Error::Link(format!("firmware update: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockDevice;
    use wire_weaver_client::UsbLocation;
    use ww_boot_rom::ww_stm32_dfu::proto::{ROM_DFU_PID, ST_VID};
    use ww_boot_rom::ww_stm32_dfu::sim::SimStm32Dfu;

    /// A firmware that just enumerated and doesn't answer yet is asked again until it does.
    #[tokio::test(start_paused = true)]
    async fn a_firmware_still_booting_is_asked_again() {
        let tries = std::cell::Cell::new(0);
        let answer = answered(Duration::from_secs(10), async || {
            tries.set(tries.get() + 1);
            match tries.get() {
                ..3 => Err(Error::Timeout("FirmwareInfo::FIRMWARE".to_owned())),
                n => Ok(n),
            }
        })
        .await;
        assert_eq!(answer.unwrap(), 3);
    }

    /// One that never answers gives its last error once the time is over, not before.
    #[tokio::test(start_paused = true)]
    async fn a_firmware_that_never_answers_gives_its_last_error() {
        let started = tokio::time::Instant::now();
        let tries = std::cell::Cell::new(0);
        let answer = answered(Duration::from_secs(1), async || {
            tries.set(tries.get() + 1);
            Err::<(), _>(Error::Timeout(format!("try {}", tries.get())))
        })
        .await;
        assert!(
            matches!(&answer, Err(Error::Timeout(m)) if m == "try 6"),
            "{answer:?}"
        );
        assert_eq!(started.elapsed(), Duration::from_secs(1));
    }

    /// The mock's UID as the three words the ROM builds its serial number from.
    fn uid_words(uid: [u8; 12]) -> [u32; 3] {
        let w = |i: usize| u32::from_le_bytes(uid[i * 4..i * 4 + 4].try_into().unwrap());
        [w(0), w(1), w(2)]
    }

    /// A bus with the simulated ROM on it between the reboot request and the leave.
    struct SimBus<'m> {
        mock: &'m MockDevice,
        sim: SimStm32Dfu,
        serial: String,
    }

    impl Bus for SimBus<'_> {
        async fn list(&mut self) -> anyhow::Result<Vec<DeviceInfo>> {
            let rebooted = !self.mock.state().await.reboots.is_empty();
            if !rebooted {
                return Ok(vec![]);
            }
            if self.sim.left().is_some() {
                return Ok(vec![DeviceInfo {
                    location: "sim c0de:cafe".into(),
                    manufacturer: "vhrd.tech".into(),
                    product: "portwright".into(),
                    serials: vec![self.serial.clone()],
                    user_label: String::new(),
                    api: Some(wire_weaver_client::ApiInfo {
                        gid: crate::device::API_GID.into(),
                        version: semver::Version::new(0, 5, 1),
                        signature: wire_weaver_client::ww_version::ApiHashOwned { hash: vec![] },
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
                usb: Some(UsbLocation {
                    bus_id: "1".into(),
                    port_chain: vec![3],
                    vid: ST_VID,
                    pid: ROM_DFU_PID,
                }),
            }])
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn update_reboots_writes_and_reads_the_version_back() {
        let mock = MockDevice::start("core/update");
        let uid = mock.state().await.uid;
        let sim = SimStm32Dfu::h72x(uid_words(uid));
        let serial = sim.serial();
        let image = FirmwareImage {
            image: Image::from_bin(0x0800_0000, vec![0xA5; 3000]).unwrap(),
        };
        let mut bus = SimBus {
            mock: &mock,
            sim: sim.clone(),
            serial: serial.clone(),
        };
        let mut steps = vec![];
        let report = update_with(
            AnyLine::open_entry(mock.entry()).await.unwrap(),
            &image,
            &mut bus,
            async |_: &DeviceInfo| Ok(sim.clone()),
            async |s: &str| {
                assert_eq!(s, serial);
                Ok(mock.entry())
            },
            Timeouts::default(),
            &mut |step, _, _| {
                if steps.last() != Some(&step) {
                    steps.push(step);
                }
            },
        )
        .await
        .unwrap();
        assert_eq!(mock.state().await.reboots, [ww_dfu::BootTarget::Updater]);
        assert_eq!(&sim.memory(0x0800_0000, 3000), &vec![0xA5; 3000]);
        assert_eq!(sim.left(), Some(0x0800_0000));
        assert_eq!(report.serial, serial);
        assert_eq!(report.bytes, 3000);
        assert_eq!(report.old.as_ref(), Some(&report.new));
        assert_eq!(report.new.to_string(), "portwright-mock 0.2.0 (debug)");
        assert_eq!(
            (report.old_api.line, report.new_api.line),
            (Line::ThisHost, Line::ThisHost)
        );
        assert_eq!(
            steps,
            [
                UpdateStep::Reboot,
                UpdateStep::WaitBootloader,
                UpdateStep::Erase,
                UpdateStep::Write,
                UpdateStep::Verify
            ]
        );
    }

    #[test]
    fn image_outside_the_flash_is_refused() {
        let at = |addr, len| FirmwareImage::in_flash(Image::from_bin(addr, vec![0; len]).unwrap());
        assert!(at(FLASH_START, 512 * 1024).is_ok());
        let e = at(0x1FFF_7800, 16).err().unwrap();
        assert!(e.to_string().contains("outside the flash"), "{e}");
        assert!(at(FLASH_START + 1024, 512 * 1024).is_err());
    }

    #[test]
    fn rom_serial_from_the_uid_of_a_firmware_with_the_long_serial() {
        let entry = DeviceEntry::in_process("x");
        let uid = "530016000A50315448313520";
        assert_eq!(rom_serial(&entry, Some(uid)), "204B319B5431");
        let mut short = entry;
        short.serial = "204B319B5431".into();
        assert_eq!(rom_serial(&short, None), "204B319B5431");
    }
}
