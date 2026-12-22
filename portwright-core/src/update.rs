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
use wire_weaver_client::follow::UsbBus;
use ww_boot_rom::Timeouts;
use ww_boot_rom::stm32g0::DOUBLEWORD_BYTES;
use ww_boot_rom::ww_stm32_dfu::Image;

use crate::any_line::{AnyLine, ApiLine, Line};
use crate::device::{DeviceEntry, Dongle};
use crate::first_flash::{Boards, Site, no_boards, reboot_to_rom, start, write_image};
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
    /// [FLASH_SIZE_BYTES]) or none starts the flash: checked before the dongle reboots into its bootloader.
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
        let refuse = |why: String| Err(Error::Link(format!("the firmware ELF {why}")));
        // what the write needs, told while the old firmware still runs
        let aligned = match image.aligned(DOUBLEWORD_BYTES as u32) {
            Ok(aligned) => aligned,
            Err(e) => return refuse(format!("cannot be written: {e}")),
        };
        let head = aligned
            .segments
            .iter()
            .find(|s| s.addr == FLASH_START)
            .and_then(|s| s.data.get(..DOUBLEWORD_BYTES));
        if head.is_none_or(|head| head.iter().all(|b| *b == 0xFF)) {
            return refuse(format!("has no firmware at {FLASH_START:#010x}"));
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

impl crate::levels::Device<'_> {
    /// The running firmware's name, version and build.
    pub async fn firmware_version(&self) -> Result<FirmwareVersion> {
        Ok(FirmwareVersion::from_summary(&self.firmware().await?))
    }
}

impl AnyLine {
    /// Updates the firmware of this dongle and connects to the new one.
    ///
    /// The old firmware reboots into the ROM bootloader, which erases, writes and verifies `image`. The first
    /// doubleword is erased first and written last: a board that loses power in between starts its ROM bootloader
    /// again, and [crate::first_flash] writes it from there. A rev A board is refused before it reboots.
    ///
    /// `boards` is where the bootloader is looked for; an in-process mock dongle that is none of them has its own.
    pub async fn update_firmware(
        self,
        boards: &Boards,
        image: &FirmwareImage,
        mut on_step: impl FnMut(UpdateStep, u64, u64),
    ) -> Result<UpdateReport> {
        let timeouts = Timeouts::default();
        #[cfg(feature = "mock")]
        if let Boards::Sim(sim) = boards {
            let site = &mut sim.clone();
            let mut report = update_with(site, self, image, &timeouts, &mut on_step).await?;
            report.seconds = crate::mock::rom::rom_seconds(report.bytes);
            return Ok(report);
        }
        #[cfg(feature = "mock")]
        if let crate::device::ConnectTo::InProcess(path) = &self.entry().connect {
            let path = path.clone();
            return crate::mock::rom::update(self, &path, image, &mut on_step).await;
        }
        match boards {
            Boards::None => Err(no_boards()),
            _ => update_with(&mut UsbBus, self, image, &timeouts, &mut on_step).await,
        }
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

/// What follows an update that stopped before the image was whole.
const WRITE_AGAIN: &str = "go on with `pw fw first-flash`, after a power cycle if the board is no longer listed, or with \
     `pw fw update` if it still runs a firmware";
/// What follows one that stopped after that.
const START_AGAIN: &str = "the new firmware is written and verified: a power cycle starts it, or \
                           `pw fw first-flash` if the board is still in its bootloader";

/// [AnyLine::update_firmware] on `site`, USB or a simulation.
pub(crate) async fn update_with(
    site: &mut impl Site,
    dongle: AnyLine,
    image: &FirmwareImage,
    timeouts: &Timeouts,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<UpdateReport> {
    let started = Instant::now();
    let old = dongle.firmware_version().await.ok();
    let old_api = dongle.api().clone();
    let uid = dongle.uid().await.ok();
    let serial = rom_serial(dongle.entry(), uid.as_deref());

    refuse_rev_a(&dongle).await?;
    let mut dfu = reboot_to_rom(site, dongle, &serial, timeouts, on_step)
        .await
        .map_err(|e| interrupted(e, WRITE_AGAIN))?;
    write_image(&mut dfu, image, on_step)
        .await
        .map_err(|e| interrupted(Error::Link(e.to_string()), WRITE_AGAIN))?;
    let (new, new_api) = start(site, dfu, &serial, timeouts, on_step)
        .await
        .map_err(|e| interrupted(e, START_AGAIN))?;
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

/// `e` of an update that stopped on the way, with `next`: how to go on from there.
fn interrupted(e: Error, next: &str) -> Error {
    let told = |why: String| format!("firmware update: {why}; {next}");
    match e {
        Error::Link(why) => Error::Link(told(why)),
        Error::Timeout(why) => Error::Timeout(told(why)),
        other => other,
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::first_flash::BootButtonChoice;
    use crate::first_flash::tests::{
        BUTTON_OPTR, QUICK, blank, chip, flash, flash_image, on_threads,
    };
    use crate::mock::blank::SimBoards;
    use crate::mock::release::mock_firmware_elf;
    use ww_boot_rom::sim::{Fault, Running};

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

    fn image(minor: u32) -> FirmwareImage {
        FirmwareImage::from_elf(&mock_firmware_elf([0, minor, 0])).unwrap()
    }

    /// A board with firmware 0.25.0 and a working boot button.
    async fn in_use(name: &str) -> SimBoards {
        let sim = blank(&[name]);
        chip(&sim).set_optr(BUTTON_OPTR);
        flash(&sim, BootButtonChoice::Set).await.unwrap();
        sim
    }

    async fn update(
        sim: &SimBoards,
        image: &FirmwareImage,
        on_step: &mut impl FnMut(UpdateStep, u64, u64),
    ) -> Result<UpdateReport> {
        let dongle = AnyLine::open_entry(sim.dongles().await.remove(0)).await?;
        update_with(&mut sim.clone(), dongle, image, &QUICK, on_step).await
    }

    fn flashed(sim: &SimBoards, image: &FirmwareImage) -> bool {
        image
            .image
            .segments
            .iter()
            .all(|s| chip(sim).rom().memory(s.addr, s.data.len()) == s.data)
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn update_reboots_writes_and_reads_the_version_back() {
        let sim = in_use("update/steps").await;
        let mut steps = vec![];
        let report = update(&sim, &image(26), &mut |step, _, _| {
            if steps.last() != Some(&step) {
                steps.push(step);
            }
        })
        .await
        .unwrap();
        assert!(flashed(&sim, &image(26)), "the image is in the flash");
        assert_eq!(report.serial, chip(&sim).rom().serial());
        assert_eq!(report.bytes, image(26).len());
        assert_eq!(
            report.old.map(|v| v.to_string()).as_deref(),
            Some("portwright-mock 0.25.0 (release)")
        );
        assert_eq!(report.new.to_string(), "portwright-mock 0.26.0 (release)");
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
                UpdateStep::Verify,
                UpdateStep::WaitFirmware,
            ]
        );
        assert_eq!(chip(&sim).option_writes(), 0);
    }

    /// Power cut or link lost at every request of an update (FW-100): the board always comes back by itself, in its
    /// bootloader or with one whole firmware, and the command the error names ends in the new firmware. After a power
    /// cut that takes a power cycle, after a lost link nothing: the board had its power all along.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn an_update_cut_at_any_request_is_repeated_from_the_host() {
        let sim = in_use("update/count").await;
        let before = chip(&sim).requests();
        update(&sim, &image(26), &mut |_, _, _| {}).await.unwrap();
        let requests = chip(&sim).requests() - before;
        assert!(requests > 20, "{requests} requests are no whole update");
        let cases: Vec<(usize, Fault)> = (0..requests)
            .flat_map(|at| [(at, Fault::PowerCut), (at, Fault::LinkLost)])
            .collect();
        on_threads(&cases, async |cases| {
            // one board for all of them, each updated from the version the last one left
            let sim = in_use(&format!("update/{:?}", cases[0])).await;
            let mut old = image(25);
            for (minor, &(at, fault)) in (26..).zip(cases) {
                let new = image(minor);
                cut_at(&sim, at, fault, &old, &new).await;
                old = new;
            }
        });
    }

    async fn cut_at(
        sim: &SimBoards,
        at: usize,
        fault: Fault,
        old: &FirmwareImage,
        new: &FirmwareImage,
    ) {
        let name = format!("{fault:?} at {at}");
        chip(sim).fail_at(at, fault);
        let stopped = update(sim, new, &mut |_, _, _| {}).await.unwrap_err();
        match fault {
            Fault::PowerCut => chip(sim).power_cycle(),
            Fault::LinkLost => chip(sim).link_back(),
        }
        match chip(sim).running() {
            Running::Bootloader => {
                assert!(
                    stopped.to_string().contains("`pw fw first-flash`"),
                    "{name}: {stopped}"
                );
                if let Err(e) = flash_image(sim, new, BootButtonChoice::Set).await {
                    // the ROM had taken the request to start the new firmware and does so when it is asked next
                    let started = chip(sim).running() == Running::Flash;
                    assert!(
                        started && stopped.to_string().contains("written and verified"),
                        "{name}: first flash after {stopped}: {e}"
                    );
                }
            }
            Running::Flash => {
                assert!(
                    flashed(sim, old) || flashed(sim, new),
                    "{name}: half an image runs after {stopped}"
                );
                update(sim, new, &mut |_, _, _| {})
                    .await
                    .unwrap_or_else(|e| panic!("{name}: update after {stopped}: {e}"));
            }
            other => panic!("{name}: {other:?} after {stopped}"),
        }
        assert!(flashed(sim, new), "{name}");
        assert_eq!(chip(sim).running(), Running::Flash, "{name}");
        assert_eq!(chip(sim).option_writes(), 0, "{name}");
        assert_eq!(sim.dongles().await.len(), 1, "{name}");
    }

    #[test]
    fn image_outside_the_flash_is_refused() {
        let at = |addr, len| FirmwareImage::in_flash(Image::from_bin(addr, vec![0; len]).unwrap());
        assert!(at(FLASH_START, 512 * 1024).is_ok());
        let e = at(0x1FFF_7800, 16).err().unwrap();
        assert!(e.to_string().contains("outside the flash"), "{e}");
        assert!(at(FLASH_START + 1024, 512 * 1024).is_err());
    }

    /// Such an image cannot be written first doubleword last: refused while the old firmware still runs.
    #[test]
    fn image_that_does_not_start_the_flash_is_refused() {
        for (addr, data) in [
            (FLASH_START + 2048, vec![1; 64]),
            (FLASH_START, vec![0xFF; 64]),
        ] {
            let e = FirmwareImage::in_flash(Image::from_bin(addr, data).unwrap()).unwrap_err();
            assert!(e.to_string().contains("has no firmware at"), "{e}");
        }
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
