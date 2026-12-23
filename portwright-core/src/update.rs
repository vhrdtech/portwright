//! Firmware version and firmware update over USB without a probe (CLI-10, FW-12).
//!
//! The update asks the running firmware to reboot into the STM32 ROM bootloader (`device.boot.reboot(Updater)`),
//! follows the dongle by its USB serial number (the same in the firmware and in the ROM, FW-12) while the image is
//! written and verified over DFU, and connects to the firmware that came back to tell the new version. It talks to
//! the old firmware through [AnyLine], so a firmware on an older wire line of `portwright_api` is updated as well
//! (CLI-66). The boot page in page 0 is never written here, only by a first flash (FW-104).

use std::fmt;
use std::time::{Duration, Instant};

use portwright_board::boot::image::{LAYOUT, PageInfo};
use serde::Serialize;
use wire_weaver_client::follow::UsbBus;
use ww_boot_rom::Timeouts;
use ww_boot_rom::ww_stm32_dfu::{DfuIo, Dfuse};

use crate::any_line::{AnyLine, ApiLine, Line};
use crate::device::{DeviceEntry, Dongle};
use crate::first_flash::{Boards, Site, dfu_progress, no_boards, reboot_to_rom, start};
pub use crate::image::FirmwareImage;
use crate::image::read_page;
use crate::release::{FIRST_FLASH_COMMAND, UPDATE_COMMAND};
use crate::variant::{self, FirmwareVariant, VariantChange};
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
    /// Which firmware of the release it is, `None` when it does not tell.
    #[serde(serialize_with = "variant_name")]
    pub variant: Option<FirmwareVariant>,
}

fn variant_name<S: serde::Serializer>(
    variant: &Option<FirmwareVariant>,
    s: S,
) -> std::result::Result<S::Ok, S::Error> {
    variant.map(FirmwareVariant::name).serialize(s)
}

impl FirmwareVersion {
    /// Without the variant, which `device.firmware` does not have.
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
            variant: None,
        }
    }
}

/// The first 7 hex digits of a commit id, as `git` abbreviates it.
pub(crate) fn short_commit(commit: &[u8]) -> String {
    let hex: String = commit.iter().map(|b| format!("{b:02x}")).collect();
    hex.chars().take(7).collect()
}

impl fmt::Display for FirmwareVersion {
    /// `portwright 0.20.18 lab (a1b2c3d-dirty, release)`
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} ", self.name, self.version)?;
        if let Some(variant) = self.variant {
            write!(f, "{variant} ")?;
        }
        f.write_str("(")?;
        if let Some(git) = &self.git {
            write!(f, "{git}{}, ", if self.dirty { "-dirty" } else { "" })?;
        }
        write!(f, "{})", self.profile)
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
    /// Version of the board's boot page, which an update leaves as it is.
    pub boot_page_version: u16,
    /// Version of the boot page in the image. Another one than the board's works the same way for the firmware.
    pub image_boot_page_version: u16,
    pub seconds: f64,
}

impl crate::levels::Device<'_> {
    /// The running firmware's name, version, variant and build.
    pub async fn firmware_version(&self) -> Result<FirmwareVersion> {
        Ok(FirmwareVersion {
            variant: self.firmware_variant().await?,
            ..FirmwareVersion::from_summary(&self.firmware().await?)
        })
    }
}

impl AnyLine {
    /// Updates the firmware of this dongle and connects to the new one.
    ///
    /// The old firmware reboots into the ROM bootloader, which erases, writes and verifies `image` behind the boot page.
    /// The image's header is erased first and written last: a board that loses power in between starts its ROM
    /// bootloader again, and [crate::first_flash] writes it from there. A rev A board and one whose boot page is missing
    /// or of another flash layout are refused before they reboot, and so is a release's image on a board whose firmware
    /// tells another revision than the signed one, or none. An image of the other variant than the board runs is refused
    /// too, unless `change` allows the switch.
    ///
    /// `boards` is where the bootloader is looked for; an in-process mock dongle that is none of them has its own.
    pub async fn update_firmware(
        self,
        boards: &Boards,
        image: &FirmwareImage,
        change: VariantChange,
        mut on_step: impl FnMut(UpdateStep, u64, u64),
    ) -> Result<UpdateReport> {
        let timeouts = Timeouts::default();
        #[cfg(feature = "mock")]
        if let Boards::Sim(sim) = boards {
            let site = &mut sim.clone();
            let mut report =
                update_with(site, self, (image, change), &timeouts, &mut on_step).await?;
            report.seconds = crate::mock::rom::rom_seconds(report.bytes);
            return Ok(report);
        }
        #[cfg(feature = "mock")]
        if let crate::device::ConnectTo::InProcess(path) = &self.entry().connect {
            let path = path.clone();
            return crate::mock::rom::update(self, &path, (image, change), &mut on_step).await;
        }
        match boards {
            Boards::None => Err(no_boards()),
            _ => update_with(&mut UsbBus, self, (image, change), &timeouts, &mut on_step).await,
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
fn write_again() -> String {
    format!(
        "go on with `{FIRST_FLASH_COMMAND}`, after a power cycle if the board is no longer listed, or with \
         `{UPDATE_COMMAND}` if it still runs a firmware"
    )
}

/// What follows one that stopped after that.
fn start_again() -> String {
    format!(
        "the new firmware is written and verified: a power cycle starts it, or `{FIRST_FLASH_COMMAND}` if the board is \
         still in its bootloader"
    )
}

/// [AnyLine::update_firmware] on `site`, USB or a simulation.
pub(crate) async fn update_with(
    site: &mut impl Site,
    dongle: AnyLine,
    (image, change): (&FirmwareImage, VariantChange),
    timeouts: &Timeouts,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<UpdateReport> {
    let started = Instant::now();
    let old = dongle.firmware_version().await.ok();
    let old_api = dongle.api().clone();
    let uid = dongle.uid().await.ok();
    let serial = rom_serial(dongle.entry(), uid.as_deref());

    check_revision(&dongle, image.signed_revision()).await?;
    variant::check(dongle.firmware_variant().await?, image.variant(), change)?;
    check_page(dongle.boot_page().await?)?;
    let mut dfu = reboot_to_rom(site, dongle, &serial, timeouts, on_step)
        .await
        .map_err(|e| interrupted(e, &write_again()))?;
    let page = page_in_flash(&mut dfu).await?;
    let bytes = image
        .write_behind_page(&mut dfu, &mut dfu_progress(on_step))
        .await
        .map_err(|e| interrupted(Error::Link(e.to_string()), &write_again()))?;
    let (new, new_api) = start(site, dfu, &serial, timeouts, on_step)
        .await
        .map_err(|e| interrupted(e, &start_again()))?;
    Ok(UpdateReport {
        serial,
        old,
        old_api,
        new,
        new_api,
        bytes,
        boot_page_version: page.version,
        image_boot_page_version: image.page().version,
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// Refuses a board that has no boot page, or one that starts images of another flash layout: what an update writes would
/// not start there.
fn check_page(page: Option<PageInfo>) -> Result<PageInfo> {
    let has = match page {
        Some(page) if page.layout == LAYOUT => return Ok(page),
        Some(page) => format!(
            "the boot page of this board is for flash layout {}, and this pw writes layout {LAYOUT}",
            page.layout
        ),
        None => "this board has no boot page, its firmware is of a release before it".to_owned(),
    };
    Err(Error::Incompatible(format!(
        "{has}; nothing was written; to change over, hold the boot button while plugging the board in, then \
         `{FIRST_FLASH_COMMAND}`"
    )))
}

/// The boot page as it is in the flash, right before the first erase: the firmware's word for it is not enough.
async fn page_in_flash<I: DfuIo>(dfu: &mut Dfuse<I>) -> Result<PageInfo> {
    let page = read_page(dfu)
        .await
        .map_err(|e| interrupted(Error::Link(e.to_string()), &write_again()))?;
    check_page(PageInfo::of_page(&page))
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

/// Refuses a board that reports revision A: the firmware is for rev B, whose green LED is on PD1, and on rev A that pin
/// switches the header's VBUS. With `signed`, the revision a release is signed for, also one that reports another
/// revision or none. The revision is what the running firmware says, not a reading of the board.
pub(crate) async fn check_revision(dongle: &AnyLine, signed: Option<&str>) -> Result<()> {
    let reported = dongle.board_revision().await?.unwrap_or_default();
    let reported = reported.trim();
    if reported == "A" {
        return Err(Error::Incompatible(
            "the board is revision A, and this version works on revision B only; the last firmware for revision A is \
             release v0.38.0 (tag rev-a-final), written with portwright 0.38.0"
                .to_owned(),
        ));
    }
    match signed {
        Some(signed) if reported.is_empty() => Err(Error::Incompatible(format!(
            "the firmware on this board does not tell the board's revision, and the release is for revision {signed}; \
             nothing was written"
        ))),
        Some(signed) if reported != signed => Err(Error::Incompatible(format!(
            "the board is revision {reported}, and the release is for revision {signed}; nothing was written"
        ))),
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
        BUTTON_OPTR, QUICK, chip, content, flash, flash_image, on_threads, state,
    };
    use crate::mock::MockState;
    use crate::mock::blank::SimBoards;
    use crate::mock::boot_page::page_as;
    use crate::mock::release::{crashing_firmware_elf, mock_firmware_elf, mock_firmware_elf_of};
    use portwright_board::boot::image::{FLASH_START, HEADER_START, IMAGE_START};
    use portwright_boot::BOOT_PAGE;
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
        in_use_as(name, "B").await
    }

    /// The same, a board whose firmware reports `revision`.
    async fn in_use_as(name: &str, revision: &str) -> SimBoards {
        let state = MockState {
            revision: revision.to_owned(),
            ..MockState::default()
        };
        let sim = SimBoards::blank([(format!("core/first-flash/{name}"), state)]);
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
        update_with(
            &mut sim.clone(),
            dongle,
            (image, VariantChange::Refuse),
            &QUICK,
            on_step,
        )
        .await
    }

    fn flashed(sim: &SimBoards, image: &FirmwareImage) -> bool {
        image.is_in(&content(sim))
    }

    fn is_page_0_as_before(sim: &SimBoards) -> bool {
        chip(sim).rom().memory(FLASH_START, BOOT_PAGE.len()) == BOOT_PAGE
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
        assert_eq!(report.bytes, image(26).update_bytes());
        assert_eq!(
            report.old.map(|v| v.to_string()).as_deref(),
            Some("portwright-mock 0.25.0 standard (release)")
        );
        assert_eq!(
            report.new.to_string(),
            "portwright-mock 0.26.0 standard (release)"
        );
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

    /// API-85: the other variant than the board runs is written only when the switch is allowed. Refused, the board does
    /// not even reboot.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_other_variant_is_written_only_when_asked() {
        let sim = in_use("update/variant").await;
        let old = image(25);
        let lab = mock_firmware_elf_of(FirmwareVariant::Lab, [0, 26, 0]);
        let lab = FirmwareImage::from_elf(&lab).unwrap();
        let e = update(&sim, &lab, &mut |_, _, _| {}).await.unwrap_err();
        assert!(matches!(e, Error::Incompatible(_)), "{e}");
        assert_eq!(
            e.to_string(),
            "incompatible firmware: the board runs the standard firmware, and the image is the lab firmware; nothing \
             was written; `--variant lab` switches"
        );
        assert!(flashed(&sim, &old), "nothing was written");
        let reboots = sim.mocks()[0].with(|s| s.reboots.len()).await;
        assert_eq!(reboots, 0);

        let dongle = AnyLine::open_entry(sim.dongles().await.remove(0))
            .await
            .unwrap();
        let allowed = (&lab, VariantChange::Allow);
        let report = update_with(&mut sim.clone(), dongle, allowed, &QUICK, &mut |_, _, _| {})
            .await
            .unwrap();
        assert_eq!(
            report.old.and_then(|o| o.variant),
            Some(FirmwareVariant::Standard)
        );
        assert_eq!(report.new.variant, Some(FirmwareVariant::Lab));
        // the next one keeps it
        let e = update(&sim, &image(27), &mut |_, _, _| {})
            .await
            .unwrap_err();
        assert!(e.to_string().contains("runs the lab firmware"), "{e}");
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
        match state(sim).await {
            Running::Bootloader => {
                assert!(
                    stopped.to_string().contains(FIRST_FLASH_COMMAND),
                    "{name}: {stopped}"
                );
                if let Err(e) = flash_image(sim, new, BootButtonChoice::Set).await {
                    // the ROM had taken the request to start the new firmware and does so when it is asked next
                    let started = state(sim).await == Running::Flash;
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
        assert_eq!(state(sim).await, Running::Flash, "{name}");
        assert!(is_page_0_as_before(sim), "{name}");
        assert_eq!(chip(sim).option_writes(), 0, "{name}");
        assert_eq!(sim.dongles().await.len(), 1, "{name}");
    }

    /// A board whose boot page is missing or of another layout is refused while its firmware still runs.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_board_of_another_layout_is_refused_before_it_reboots() {
        let other = page_as(PageInfo {
            layout: 2,
            version: 1,
        });
        for (name, page_0, names) in [
            ("none", vec![1; 2048], "has no boot page"),
            ("other", other, "for flash layout 2"),
        ] {
            let sim = in_use(&format!("update/page-{name}")).await;
            chip(&sim).rom().preload(FLASH_START, &page_0);
            // the chip starts again from what is there now
            chip(&sim).enter_bootloader();
            assert_eq!(state(&sim).await, Running::Bootloader);
            chip(&sim).power_cycle();
            let before = chip(&sim).requests();
            let refused = update(&sim, &image(26), &mut |_, _, _| {}).await;
            let refused = refused.unwrap_err();
            assert!(matches!(refused, Error::Incompatible(_)), "{refused:?}");
            let text = refused.to_string();
            assert!(text.contains(names), "{text}");
            assert!(text.contains("nothing was written"), "{text}");
            assert_eq!(
                chip(&sim).requests(),
                before,
                "{name}: the ROM was not asked"
            );
            assert_eq!(state(&sim).await, Running::Flash);

            // the way over: the whole image, by a first flash
            chip(&sim).press_boot0(true);
            chip(&sim).power_cycle();
            chip(&sim).press_boot0(false);
            let new = image(26);
            flash_image(&sim, &new, BootButtonChoice::Set)
                .await
                .unwrap();
            assert!(flashed(&sim, &new) && is_page_0_as_before(&sim), "{name}");
            assert_eq!(state(&sim).await, Running::Flash);
        }
    }

    /// A release goes only to the revision it is signed for. A file, which nobody signed for a revision, goes on.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_release_for_another_revision_is_refused_before_the_reboot() {
        for (name, revision, names) in [
            (
                "c",
                "C",
                "the board is revision C, and the release is for revision B",
            ),
            ("none", "", "does not tell the board's revision"),
        ] {
            let sim = in_use_as(&format!("update/revision-{name}"), revision).await;
            let before = chip(&sim).requests();
            let release = image(26).signed_for("B");
            let refused = update(&sim, &release, &mut |_, _, _| {}).await.unwrap_err();
            assert!(matches!(refused, Error::Incompatible(_)), "{refused:?}");
            let text = refused.to_string();
            assert!(text.contains(names), "{text}");
            assert!(text.contains("nothing was written"), "{text}");
            assert_eq!(chip(&sim).requests(), before, "{name}: the ROM was asked");
            assert_eq!(state(&sim).await, Running::Flash);

            update(&sim, &image(26), &mut |_, _, _| {}).await.unwrap();
            assert!(flashed(&sim, &image(26)), "{name}");
        }
        let sim = in_use("update/revision-b").await;
        let release = image(26).signed_for("B");
        update(&sim, &release, &mut |_, _, _| {}).await.unwrap();
        assert!(flashed(&sim, &release));
    }

    /// What the firmware says about its boot page is checked against the flash before anything is erased.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_page_the_flash_does_not_have_stops_the_update() {
        let sim = in_use("update/page-gone").await;
        let rom = chip(&sim).rom().clone();
        let erased = rom.erased().len();
        let refused = update(&sim, &image(26), &mut |step, _, _| {
            if step == UpdateStep::Reboot {
                rom.preload(FLASH_START, &[1; 2048]);
            }
        })
        .await
        .unwrap_err();
        assert!(refused.to_string().contains("no boot page"), "{refused}");
        assert_eq!(rom.erased().len(), erased);
    }

    /// An older boot page stays through an update, which tells both versions.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_older_boot_page_is_left_alone() {
        let sim = in_use("update/page-older").await;
        let ours = image(26).page();
        let older = page_as(PageInfo { version: 0, ..ours });
        chip(&sim).rom().preload(FLASH_START, &older);
        let report = update(&sim, &image(26), &mut |_, _, _| {}).await.unwrap();
        assert_eq!(report.boot_page_version, 0);
        assert_eq!(report.image_boot_page_version, ours.version);
        assert!(flashed(&sim, &image(26)));
        assert_eq!(chip(&sim).rom().memory(FLASH_START, 2048), older);
    }

    /// A header that reads back wrong is erased again: the boot page starts nothing.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_header_that_reads_back_wrong_is_erased() {
        let sim = in_use("update/header").await;
        chip(&sim).rom().corrupt_on_write(HEADER_START + 5);
        let failed = update(&sim, &image(26), &mut |_, _, _| {}).await;
        let failed = failed.unwrap_err().to_string();
        assert!(failed.contains(FIRST_FLASH_COMMAND), "{failed}");
        assert_eq!(chip(&sim).rom().memory(HEADER_START, 32), [0xFF; 32]);
        chip(&sim).power_cycle();
        assert_eq!(state(&sim).await, Running::Bootloader);
    }

    /// A firmware that crashes at every start ends in the ROM bootloader, and a first flash gets the board back.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_firmware_that_crashes_ends_in_the_bootloader() {
        let sim = in_use("update/crash").await;
        let crashing = FirmwareImage::from_elf(&crashing_firmware_elf([0, 26, 0])).unwrap();
        let failed = update(&sim, &crashing, &mut |_, _, _| {}).await;
        assert!(failed.is_err(), "{failed:?}");
        assert!(flashed(&sim, &crashing));
        assert_eq!(state(&sim).await, Running::Bootloader);
        flash_image(&sim, &image(27), BootButtonChoice::Set)
            .await
            .unwrap();
        assert_eq!(state(&sim).await, Running::Flash);
        assert!(flashed(&sim, &image(27)));
    }

    /// One flipped bit anywhere in the image, and the boot page starts the ROM bootloader instead.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_damaged_image_does_not_start() {
        let sim = in_use("update/damaged").await;
        let rom = chip(&sim).rom();
        let at = IMAGE_START + 3000;
        rom.preload(at, &[rom.memory(at, 1)[0] ^ 1]);
        chip(&sim).enter_bootloader();
        assert_eq!(state(&sim).await, Running::Bootloader);
        chip(&sim).power_cycle();
        assert_eq!(state(&sim).await, Running::Bootloader);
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
