//! First flash of a board without firmware, over USB and without a probe (CLI-82).
//!
//! A blank STM32G0B1CE starts its ROM bootloader (`0483:df11`) behind the board's hub. [first_flash] picks one such
//! board, writes and verifies a firmware image, makes the BOOT0 button work and connects to the firmware that came up.
//! [set_boot_button] does the button part later, on a dongle that runs a firmware. The rules of the chip, the order of
//! the writes and the refusals are `ww_boot_rom::stm32g0`'s.
//!
//! It is also what writes the boot page (FW-104). A board that has the image's boot page already keeps it and gets the
//! rest as from an update; any other board gets the whole image.
//!
//! The option bytes are written at most once per run, after the image is verified and only when the bit is not right
//! yet. Losing power in those milliseconds can lock the chip for good (RM0444 3.4.2, ES0548 2.2.9): the caller hears
//! [UpdateStep::BootButton] right before and tells the person to leave the board plugged in.

use std::fmt;
use std::time::{Duration, Instant};

use portwright_board::boot::image::FLASH_START;
use serde::Serialize;
use wire_weaver_client::follow::{Bus, Follow, UsbBus, is_wire_weaver};
use ww_boot_rom::stm32g0::{self, Boot0Pin, OptionBytes};
use ww_boot_rom::ww_stm32_dfu::{self, DfuIo, Dfuse, Progress, Stage};
use ww_boot_rom::{Timeouts, back_in_stm32_dfu, is_stm32_dfu, open_retrying};

use crate::any_line::{AnyLine, ApiLine};
use crate::device::{DeviceEntry, Selector, usb_path};
use crate::image::{FirmwareImage, read_page};
use crate::release::UPDATE_COMMAND;
use crate::update::{FirmwareVersion, UpdateStep, answered, came_back};
use crate::{Error, Result};

/// How long the bootloader may stay on USB after the option bytes were written: a chip that loads them resets at
/// once, one that does not reset is read where it is.
const RESET_WITHIN: Duration = Duration::from_secs(2);

/// Where boards are looked for.
#[derive(Clone, Debug)]
pub enum Boards {
    Usb,
    /// None, for a host that must not reach the PC's USB.
    None,
    #[cfg(feature = "mock")]
    Sim(crate::mock::blank::SimBoards),
}

impl Boards {
    /// The dongles among simulated boards that run a firmware now; none on USB, where [crate::device::list] has them.
    pub async fn sim_dongles(&self) -> Vec<DeviceEntry> {
        match self {
            Boards::Usb | Boards::None => vec![],
            #[cfg(feature = "mock")]
            Boards::Sim(sim) => sim.dongles().await,
        }
    }
}

/// A bus with STM32 ROM bootloaders and dongles on it.
pub(crate) trait Site: Bus {
    type Io: DfuIo;
    /// Opens the flash setting of the ROM bootloader with `serial`.
    async fn open(&self, serial: &str) -> std::result::Result<Self::Io, ww_stm32_dfu::Error>;
    /// The dongle with `serial`, running a firmware.
    async fn dongle(&self, serial: &str) -> Result<DeviceEntry>;
}

impl Site for UsbBus {
    type Io = ww_stm32_dfu::usb::NusbIo;

    async fn open(&self, serial: &str) -> std::result::Result<Self::Io, ww_stm32_dfu::Error> {
        ww_stm32_dfu::usb::NusbIo::open_by_serial(serial, 0).await
    }

    async fn dongle(&self, serial: &str) -> Result<DeviceEntry> {
        let entries = crate::device::list().await?;
        let selector = Selector::Serial(serial.to_owned());
        Ok(crate::device::select(&entries, Some(&selector))?.clone())
    }
}

/// An STM32 waiting in its ROM bootloader. Its USB ids are the same for every STM32: whether it is a Portwright's
/// chip is only known once it is opened.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct RomBoard {
    pub serial: String,
    /// USB path, `5-1.2`.
    pub path: String,
}

impl fmt::Display for RomBoard {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {}", self.serial, self.path)
    }
}

/// The STM32s in their ROM bootloader on `bus`, by USB path.
async fn listed_on(bus: &mut impl Bus) -> Result<Vec<RomBoard>> {
    let listed = bus
        .list()
        .await
        .map_err(|e| Error::Link(format!("listing USB devices: {e:#}")))?;
    let mut boards: Vec<RomBoard> = listed
        .iter()
        .filter(|info| is_stm32_dfu(info))
        .filter_map(|info| {
            let path = info.usb.as_ref()?.path.as_ref()?;
            Some(RomBoard {
                serial: info.serials.first().cloned().unwrap_or_default(),
                path: usb_path(path),
            })
        })
        .collect();
    boards.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(boards)
}

/// The one board `selector` picks; without a selector the only one. Several are never guessed between.
fn select<'b>(boards: &'b [RomBoard], selector: Option<&Selector>) -> Result<&'b RomBoard> {
    let refuse = |what: String| {
        let list: String = boards.iter().map(|b| format!("\n  {b}")).collect();
        Err(Error::NoDevice(format!("{what}{list}")))
    };
    if boards.is_empty() {
        return refuse(format!(
            "no board is in the ROM bootloader (0483:df11); a dongle that runs a firmware takes `{UPDATE_COMMAND}`"
        ));
    }
    let Some(selector) = selector else {
        return match boards {
            [one] => Ok(one),
            many => refuse(format!(
                "{} boards are in the ROM bootloader, pick one with --device SERIAL:",
                many.len()
            )),
        };
    };
    let found: Vec<&RomBoard> = match selector {
        Selector::Serial(s) => {
            let wanted = s.to_ascii_uppercase();
            boards
                .iter()
                .filter(|b| {
                    !wanted.is_empty() && b.serial.to_ascii_uppercase().starts_with(&wanted)
                })
                .collect()
        }
        Selector::Path(p) => {
            let wanted = crate::device::normalize_path(p);
            boards.iter().filter(|b| b.path == wanted).collect()
        }
        Selector::Index(_) | Selector::Label(_) => {
            return refuse(format!(
                "{selector}: a board in the ROM bootloader is picked by its serial or USB path:"
            ));
        }
    };
    match found.as_slice() {
        [one] => Ok(one),
        [] => refuse(format!(
            "{selector} matches no board in the ROM bootloader:"
        )),
        _ => refuse(format!(
            "{selector} matches several boards in the ROM bootloader, give more of the serial:"
        )),
    }
}

/// The option that makes the BOOT0 button start the ROM bootloader (`nBOOT_SEL` = 0).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BootButton {
    /// Written now and read back.
    Set,
    /// It was right already, nothing was written.
    AlreadySet,
    /// Left as it was, as asked: the button does nothing.
    Skipped,
}

/// The boot button's option after a run, with the option register it was read from.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
pub struct BootButtonReport {
    pub boot_button: BootButton,
    /// `FLASH_OPTR` as last read from the chip.
    pub flash_optr: u32,
}

/// How a first flash went.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FirstFlashReport {
    /// USB serial number, the same in the ROM bootloader and in the firmware.
    pub serial: String,
    pub new: FirmwareVersion,
    pub new_api: ApiLine,
    /// Bytes written.
    pub bytes: usize,
    /// Version of the boot page the board has now.
    pub boot_page_version: u16,
    #[serde(flatten)]
    pub button: BootButtonReport,
    pub seconds: f64,
}

/// What a first flash does about the boot button.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum BootButtonChoice {
    Set,
    Skip,
}

/// The STM32s in their ROM bootloader, by USB path: boards without firmware, and those an interrupted update left.
pub async fn rom_boards(boards: &Boards) -> Result<Vec<RomBoard>> {
    match boards {
        // a run on a mock dongle must not reach the boards of the PC
        #[cfg(feature = "mock")]
        Boards::Usb if std::env::var_os("PORTWRIGHT_MOCK").is_some_and(|v| !v.is_empty()) => {
            Ok(vec![])
        }
        Boards::None => Ok(vec![]),
        Boards::Usb => listed_on(&mut UsbBus).await,
        #[cfg(feature = "mock")]
        Boards::Sim(sim) => listed_on(&mut sim.clone()).await,
    }
}

/// The board in the ROM bootloader a first flash would write, see [first_flash].
pub async fn find_rom_board(boards: &Boards, selector: Option<&Selector>) -> Result<RomBoard> {
    select(&rom_boards(boards).await?, selector).cloned()
}

/// Writes `image` to `board`, a board in the ROM bootloader ([find_rom_board]), makes its BOOT0 button work unless
/// `button` says to skip that, starts the firmware and connects to it.
///
/// Interrupted before the option bytes, the board can be flashed again after a power cycle. The ROM does not know the
/// board's revision, so nothing here refuses a board of another revision, as the update does: the image is for rev B.
pub async fn first_flash(
    boards: &Boards,
    board: &RomBoard,
    image: &FirmwareImage,
    button: BootButtonChoice,
    mut on_step: impl FnMut(UpdateStep, u64, u64),
) -> Result<FirstFlashReport> {
    match boards {
        Boards::None => Err(no_boards()),
        Boards::Usb => {
            flash_with(
                &mut UsbBus,
                board,
                image,
                button,
                &Timeouts::default(),
                &mut on_step,
            )
            .await
        }
        #[cfg(feature = "mock")]
        Boards::Sim(sim) => {
            let mut report = flash_with(
                &mut sim.clone(),
                board,
                image,
                button,
                &Timeouts::default(),
                &mut on_step,
            )
            .await?;
            report.seconds = crate::mock::rom::rom_seconds(report.bytes);
            Ok(report)
        }
    }
}

/// Makes the BOOT0 button of a running `dongle` work: into the ROM bootloader, the same checks and the same single
/// write as in [first_flash], and back into the firmware.
pub async fn set_boot_button(
    boards: &Boards,
    dongle: AnyLine,
    mut on_step: impl FnMut(UpdateStep, u64, u64),
) -> Result<BootButtonReport> {
    let timeouts = Timeouts::default();
    match boards {
        #[cfg(feature = "mock")]
        Boards::Usb
            if matches!(
                dongle.entry().connect,
                crate::device::ConnectTo::InProcess(_)
            ) =>
        {
            Err(Error::Unimplemented {
                item: "the mock dongle's option bytes".to_owned(),
            })
        }
        Boards::None => Err(no_boards()),
        Boards::Usb => set_button_with(&mut UsbBus, dongle, &timeouts, &mut on_step).await,
        #[cfg(feature = "mock")]
        Boards::Sim(sim) => {
            set_button_with(&mut sim.clone(), dongle, &timeouts, &mut on_step).await
        }
    }
}

pub(crate) fn no_boards() -> Error {
    Error::NoDevice("this host looks for no boards in the ROM bootloader".to_owned())
}

async fn flash_with(
    site: &mut impl Site,
    board: &RomBoard,
    image: &FirmwareImage,
    button: BootButtonChoice,
    timeouts: &Timeouts,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<FirstFlashReport> {
    let started = Instant::now();
    let serial = board.serial.as_str();
    let mut dfu = open_rom(site, serial, timeouts).await?;
    let options = stm32g0::check_chip(&mut dfu)
        .await
        .map_err(|e| rom_error(serial, e))?;
    let bytes = write_image(&mut dfu, image, on_step).await.map_err(|e| {
        Error::Link(format!(
            "first flash of {serial}: {e}; flash it again, after a power cycle if it is no longer listed"
        ))
    })?;
    let (button, (new, new_api)) = if button == BootButtonChoice::Skip {
        let boot_button = if options.boot0_from_pin() {
            BootButton::AlreadySet
        } else {
            BootButton::Skipped
        };
        let report = report(boot_button, &options);
        (report, start(site, dfu, serial, timeouts, on_step).await?)
    } else {
        button_and_start(site, dfu, serial, timeouts, on_step).await?
    };
    Ok(FirstFlashReport {
        serial: serial.to_owned(),
        new,
        new_api,
        bytes,
        boot_page_version: image.page().version,
        button,
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// Erases, writes and verifies `image`, and its boot page unless the chip has that one. Until the last doubleword is in
/// place the chip starts its ROM bootloader at power-on. Returns the bytes written.
async fn write_image<I: DfuIo>(
    dfu: &mut Dfuse<I>,
    image: &FirmwareImage,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> std::result::Result<usize, stm32g0::Error> {
    let page = read_page(dfu).await?;
    let mut progress = dfu_progress(on_step);
    if image.has_page(&page) {
        image.write_behind_page(dfu, &mut progress).await
    } else {
        image.write_whole(dfu, &mut progress).await
    }
}

/// The stages of a write as steps for `on_step`.
pub(crate) fn dfu_progress(on_step: &mut impl FnMut(UpdateStep, u64, u64)) -> impl Progress {
    |stage: Stage, done: u64, total: u64| {
        let step = match stage {
            Stage::Erase => UpdateStep::Erase,
            Stage::Write => UpdateStep::Write,
            Stage::Verify => UpdateStep::Verify,
        };
        on_step(step, done, total);
    }
}

async fn set_button_with(
    site: &mut impl Site,
    dongle: AnyLine,
    timeouts: &Timeouts,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<BootButtonReport> {
    // rev A's slide switch puts BOOT0 near its threshold: with the option set it could start the ROM
    crate::update::check_revision(&dongle, None).await?;
    let uid = dongle.uid().await.ok();
    let serial = crate::update::rom_serial(dongle.entry(), uid.as_deref());
    let dfu = reboot_to_rom(site, dongle, &serial, timeouts, on_step).await?;
    let (button, _firmware) = button_and_start(site, dfu, &serial, timeouts, on_step).await?;
    Ok(button)
}

/// With a verified image in the flash: sets the option when it is not right yet, reads it back after the reset, and
/// starts the firmware.
async fn button_and_start<S: Site>(
    site: &mut S,
    mut dfu: Dfuse<S::Io>,
    serial: &str,
    timeouts: &Timeouts,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<(BootButtonReport, (FirmwareVersion, ApiLine))> {
    let before = stm32g0::check_chip(&mut dfu)
        .await
        .map_err(|e| rom_error(serial, e))?;
    if before.boot0_from_pin() {
        let firmware = start(site, dfu, serial, timeouts, on_step).await?;
        return Ok((report(BootButton::AlreadySet, &before), firmware));
    }
    on_step(UpdateStep::BootButton, 0, 1);
    let wrote = stm32g0::use_boot0_pin(&mut dfu)
        .await
        .map_err(|e| rom_error(serial, e))?;
    debug_assert_eq!(wrote, Boot0Pin::Written, "the bit was read as wrong above");
    drop(dfu);

    // from here on the write went out: whatever fails is told as such, and nothing is written again
    let unread = |e: String| Error::BootButtonUnread {
        serial: serial.to_owned(),
        reason: e,
    };
    let mut dfu = back_in_rom(site, serial, timeouts, on_step)
        .await
        .map_err(|e| unread(e.to_string()))?;
    let after = stm32g0::read_option_bytes(&mut dfu)
        .await
        .map_err(|e| unread(e.to_string()))?;
    if !after.boot0_from_pin() {
        return Err(Error::Link(format!(
            "{serial}: the chip kept its boot option, FLASH_OPTR reads {:#010x} after the write; the firmware is in place, the boot button does nothing",
            after.optr()
        )));
    }
    let firmware = start(site, dfu, serial, timeouts, on_step).await?;
    Ok((report(BootButton::Set, &after), firmware))
}

fn report(boot_button: BootButton, options: &OptionBytes) -> BootButtonReport {
    BootButtonReport {
        boot_button,
        flash_optr: options.optr(),
    }
}

/// After the option write: the ROM bootloader again, where the option bytes are read. The chip resets into the
/// firmware (which is then asked back into the ROM), or stays where it is.
async fn back_in_rom<S: Site>(
    site: &mut S,
    serial: &str,
    timeouts: &Timeouts,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<Dfuse<S::Io>> {
    let follow = Follow::new(serial);
    follow
        .left(site, RESET_WITHIN, is_stm32_dfu)
        .await
        .map_err(|e| Error::Link(e.to_string()))?;
    let back = follow
        .back(
            site,
            timeouts.to_app,
            "the board did not come back",
            |info| is_stm32_dfu(info) || is_wire_weaver(info),
        )
        .await
        .map_err(|e| Error::Timeout(e.to_string()))?;
    if is_stm32_dfu(&back) {
        return open_rom(site, serial, timeouts).await;
    }
    // it answers a moment after it is listed
    let dongle = answered(timeouts.to_app, async || {
        AnyLine::open_entry(site.dongle(serial).await?).await
    })
    .await?;
    reboot_to_rom(site, dongle, serial, timeouts, on_step).await
}

/// Asks the firmware into the ROM bootloader and opens that.
pub(crate) async fn reboot_to_rom<S: Site>(
    site: &mut S,
    dongle: AnyLine,
    serial: &str,
    timeouts: &Timeouts,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<Dfuse<S::Io>> {
    on_step(UpdateStep::Reboot, 0, 1);
    dongle.reboot(ww_dfu::BootTarget::Updater).await?;
    // the firmware resets right away: the link is gone, closing it can fail
    let _gone = dongle.close().await;
    on_step(UpdateStep::WaitBootloader, 0, 1);
    back_in_stm32_dfu(&Follow::new(serial), site, timeouts.to_bootsel)
        .await
        .map_err(|e| Error::Timeout(e.to_string()))?;
    open_rom(site, serial, timeouts).await
}

async fn open_rom<S: Site>(site: &S, serial: &str, timeouts: &Timeouts) -> Result<Dfuse<S::Io>> {
    let io = open_retrying(async || site.open(serial).await, timeouts.open)
        .await
        .map_err(|e| rom_error(serial, e.into()))?;
    Dfuse::new(io).map_err(|e| rom_error(serial, e.into()))
}

/// Leaves the ROM bootloader into the flash and reads the version of the firmware that came up.
pub(crate) async fn start<S: Site>(
    site: &mut S,
    mut dfu: Dfuse<S::Io>,
    serial: &str,
    timeouts: &Timeouts,
    on_step: &mut impl FnMut(UpdateStep, u64, u64),
) -> Result<(FirmwareVersion, ApiLine)> {
    on_step(UpdateStep::WaitFirmware, 0, 1);
    dfu.leave(FLASH_START)
        .await
        .map_err(|e| rom_error(serial, e.into()))?;
    drop(dfu);
    Follow::new(serial)
        .back_in_wire_weaver(site, timeouts.to_app)
        .await
        .map_err(|e| Error::Timeout(format!("the firmware is written and verified, but {e}")))?;
    came_back(
        async |s: &str| site.dongle(s).await,
        serial,
        timeouts.to_app,
    )
    .await
}

fn rom_error(serial: &str, e: stm32g0::Error) -> Error {
    match e {
        stm32g0::Error::OtherChip(_) => {
            Error::NoDevice(format!("{serial} is not a Portwright: {e}"))
        }
        e => Error::Link(format!("ROM bootloader of {serial}: {e}")),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use ww_boot_rom::sim::{FACTORY_OPTR, Fault, Running, SimG0Board};

    use super::*;
    use crate::mock::MockState;
    use portwright_board::boot::image::PageInfo;

    use crate::mock::blank::SimBoards;
    use crate::mock::boot_page::page_as;
    use crate::mock::release::mock_firmware_elf;

    /// `FLASH_OPTR` with `nBOOT_SEL` = 0, every other bit as from the factory.
    pub(crate) const BUTTON_OPTR: u32 = FACTORY_OPTR & !(1 << 24);

    /// Short waits: a simulated board answers at once or never.
    pub(crate) const QUICK: Timeouts = Timeouts {
        to_bootsel: Duration::from_millis(100),
        to_app: Duration::from_millis(100),
        open: Duration::ZERO,
    };

    pub(crate) fn blank(names: &[&str]) -> SimBoards {
        let path = |name: &&str| (format!("core/first-flash/{name}"), MockState::default());
        SimBoards::blank(names.iter().map(path))
    }

    fn image() -> FirmwareImage {
        FirmwareImage::from_elf(&mock_firmware_elf([0, 25, 0])).unwrap()
    }

    pub(crate) async fn flash(
        sim: &SimBoards,
        button: BootButtonChoice,
    ) -> Result<FirstFlashReport> {
        flash_image(sim, &image(), button).await
    }

    pub(crate) async fn flash_image(
        sim: &SimBoards,
        image: &FirmwareImage,
        button: BootButtonChoice,
    ) -> Result<FirstFlashReport> {
        let board = find_rom_board(&Boards::Sim(sim.clone()), None).await?;
        let mut site = sim.clone();
        flash_with(&mut site, &board, image, button, &QUICK, &mut |_, _, _| {}).await
    }

    async fn set_button(sim: &SimBoards) -> Result<BootButtonReport> {
        let dongle = AnyLine::open_entry(sim.dongles().await.remove(0)).await?;
        set_button_with(&mut sim.clone(), dongle, &QUICK, &mut |_, _, _| {}).await
    }

    pub(crate) fn chip(sim: &SimBoards) -> &SimG0Board {
        sim.chip(0).unwrap()
    }

    /// What the board does now, its boot page asked.
    pub(crate) async fn state(sim: &SimBoards) -> Running {
        sim.running(0).await.unwrap()
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_blank_board_ends_in_the_firmware_with_a_working_button() {
        let sim = blank(&["blank"]);
        let boards = Boards::Sim(sim.clone());
        assert!(sim.dongles().await.is_empty());
        let board = find_rom_board(&boards, None).await.unwrap();
        assert_eq!(board.path, "3-2.1");
        let mut steps = vec![];
        let set = BootButtonChoice::Set;
        let report = first_flash(&boards, &board, &image(), set, |step, _, _| {
            if steps.last() != Some(&step) {
                steps.push(step);
            }
        })
        .await
        .unwrap();
        assert_eq!(report.serial, board.serial);
        assert_eq!(
            report.new.to_string(),
            "portwright-mock 0.25.0 standard (release)"
        );
        // page 0, the header and the firmware
        assert_eq!(report.bytes, 2048 + image().update_bytes());
        let button = BootButtonReport {
            boot_button: BootButton::Set,
            flash_optr: BUTTON_OPTR,
        };
        assert_eq!(report.button, button);
        assert_eq!(
            steps,
            [
                UpdateStep::Erase,
                UpdateStep::Write,
                UpdateStep::Verify,
                UpdateStep::BootButton,
                UpdateStep::Reboot,
                UpdateStep::WaitBootloader,
                UpdateStep::WaitFirmware
            ]
        );
        assert_eq!(
            (state(&sim).await, chip(&sim).option_writes()),
            (Running::Flash, 1)
        );
        // the button held at power-on starts the bootloader, released the firmware
        chip(&sim).press_boot0(true);
        chip(&sim).power_cycle();
        assert_eq!(state(&sim).await, Running::Bootloader);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn several_boards_are_never_guessed_between() {
        let sim = blank(&["two/a", "two/b"]);
        let boards = Boards::Sim(sim.clone());
        let serial = sim.chip(1).unwrap().rom().serial();
        let refused = find_rom_board(&boards, None).await.unwrap_err();
        assert!(matches!(refused, Error::NoDevice(_)), "{refused:?}");
        assert!(refused.to_string().contains(&serial), "{refused}");
        for selector in [serial.as_str(), "path:3-2.2", "003-2.2"] {
            let board = find_rom_board(&boards, Some(&selector.parse().unwrap())).await;
            assert_eq!(board.unwrap().serial, serial, "{selector}");
        }
        for selector in ["index:0", "label:x", "serial:", "FFFF"] {
            let board = find_rom_board(&boards, Some(&selector.parse().unwrap())).await;
            assert!(matches!(board, Err(Error::NoDevice(_))), "{selector}");
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_skipped_button_is_set_later_by_the_same_write() {
        let sim = blank(&["skip"]);
        let report = flash(&sim, BootButtonChoice::Skip).await.unwrap();
        assert_eq!(report.button.boot_button, BootButton::Skipped);
        assert_eq!(report.button.flash_optr, FACTORY_OPTR);
        assert_eq!(chip(&sim).option_writes(), 0);
        for expected in [BootButton::Set, BootButton::AlreadySet] {
            let button = set_button(&sim).await.unwrap();
            assert_eq!(button.boot_button, expected);
            assert_eq!(button.flash_optr, BUTTON_OPTR);
            assert_eq!(chip(&sim).option_writes(), 1);
            assert_eq!(state(&sim).await, Running::Flash);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_button_of_a_rev_a_board_is_left_alone() {
        let rev_a = MockState {
            revision: "A".to_owned(),
            ..MockState::default()
        };
        let sim = SimBoards::blank([("core/first-flash/rev-a".to_owned(), rev_a)]);
        flash(&sim, BootButtonChoice::Skip).await.unwrap();
        let refused = set_button(&sim).await.unwrap_err();
        assert!(matches!(refused, Error::Incompatible(_)), "{refused:?}");
        assert_eq!(chip(&sim).option_writes(), 0);
        assert_eq!(state(&sim).await, Running::Flash);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_protected_chip_is_left_alone() {
        let sim = blank(&["protected"]);
        chip(&sim).set_optr(FACTORY_OPTR & !0xFF | 0xBB);
        let refused = flash(&sim, BootButtonChoice::Set).await.unwrap_err();
        assert!(
            refused.to_string().contains("readout protected"),
            "{refused}"
        );
        assert_eq!(chip(&sim).option_writes(), 0);
    }

    /// A chip locked by a power cut inside the option write is told as unread, not as done and not as untouched.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_unreadable_option_is_told_and_not_written_again() {
        let sim = blank(&["locked"]);
        chip(&sim).lose_power_in_option_write();
        let failed = flash(&sim, BootButtonChoice::Set).await.unwrap_err();
        assert!(
            matches!(failed, Error::BootButtonUnread { .. }),
            "{failed:?}"
        );
        assert_eq!(chip(&sim).option_writes(), 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_bootloader_that_stays_after_the_write_is_read_there() {
        let sim = blank(&["stays"]);
        chip(&sim).stay_after_option_write();
        let report = flash(&sim, BootButtonChoice::Set).await.unwrap();
        assert_eq!(report.button.boot_button, BootButton::Set);
        assert_eq!(chip(&sim).option_writes(), 1);
    }

    /// Power cut or link lost at a request of a run, before, around and after the option write: after a power cycle a
    /// second run, or the button's own command on a running firmware, ends in the same board, with one option write
    /// in all. Every request from the verified image to the option write is cut, and one in `STRIDE` of the others:
    /// `ww_boot_rom` cuts each request of the image, the ones after the write only read, and a case costs a second.
    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn interruptions_are_recovered_by_running_again() {
        const STRIDE: usize = 12;
        let sim = blank(&["count"]);
        let board = find_rom_board(&Boards::Sim(sim.clone()), None)
            .await
            .unwrap();
        let start = chip(&sim).requests();
        let (mut verified, mut written) = (None, None);
        let set = BootButtonChoice::Set;
        flash_with(
            &mut sim.clone(),
            &board,
            &image(),
            set,
            &QUICK,
            &mut |step, _, _| {
                let now = chip(&sim).requests() - start;
                match step {
                    UpdateStep::BootButton => verified = Some(now),
                    UpdateStep::Reboot => written = Some(now),
                    _ => {}
                }
            },
        )
        .await
        .unwrap();
        let (verified, written) = (verified.unwrap(), written.unwrap());
        let requests = chip(&sim).requests() - start;
        let cases: Vec<(usize, Fault)> = (0..verified)
            .step_by(STRIDE)
            .chain(verified..=written)
            .chain((written + 1..requests).step_by(STRIDE))
            .flat_map(|at| [(at, Fault::PowerCut), (at, Fault::LinkLost)])
            .collect();
        on_threads(&cases, async |cases| {
            for &(at, fault) in cases {
                interrupted_at(format!("{fault:?}/{at}"), at, fault).await;
            }
        });
    }

    /// What is in the flash before a first flash.
    #[derive(Clone, Copy, Debug)]
    enum Before {
        Blank,
        /// The same boot page with an older firmware: page 0 is not written.
        SamePage,
        /// Another version of the boot page with an older firmware.
        OlderPage,
        /// A firmware of the flash layout without a boot page.
        NoPage,
    }

    /// A board with `before` in its flash, in its bootloader by the boot button.
    async fn board_with(before: Before, name: &str) -> SimBoards {
        let sim = blank(&[name]);
        chip(&sim).set_optr(BUTTON_OPTR);
        let old = image_of(24);
        match before {
            Before::Blank => return sim,
            Before::SamePage => {}
            Before::OlderPage => {
                let page = page_as(PageInfo {
                    version: 0,
                    ..old.page()
                });
                flash_image(&sim, &old, BootButtonChoice::Skip)
                    .await
                    .unwrap();
                chip(&sim).rom().preload(FLASH_START, &page);
            }
            Before::NoPage => chip(&sim).rom().preload(FLASH_START, &[1; 8192]),
        }
        if matches!(before, Before::SamePage) {
            flash_image(&sim, &old, BootButtonChoice::Skip)
                .await
                .unwrap();
        }
        chip(&sim).press_boot0(true);
        chip(&sim).power_cycle();
        chip(&sim).press_boot0(false);
        sim
    }

    fn image_of(minor: u32) -> FirmwareImage {
        FirmwareImage::from_elf(&mock_firmware_elf([0, minor, 0])).unwrap()
    }

    /// The start of the flash that holds something in these tests.
    pub(crate) fn content(sim: &SimBoards) -> Vec<u8> {
        chip(sim).rom().memory(FLASH_START, 16 * 1024)
    }

    /// Power cut or link lost at every request of a first flash over `before` (FW-104): after a power cycle the board is
    /// in its bootloader, or runs the whole image or what it held, never a part of one.
    async fn cut_a_first_flash_over(before: Before) {
        let sim = board_with(before, &format!("cut/{before:?}")).await;
        let start = chip(&sim).requests();
        flash(&sim, BootButtonChoice::Skip).await.unwrap();
        let requests = chip(&sim).requests() - start;
        assert!(requests > 20, "{requests} requests are no whole run");
        let cases: Vec<(usize, Fault)> = (0..requests)
            .flat_map(|at| [(at, Fault::PowerCut), (at, Fault::LinkLost)])
            .collect();
        on_threads(&cases, async |cases| {
            for &(at, fault) in cases {
                let name = format!("cut/{before:?}/{fault:?}/{at}");
                let sim = board_with(before, &name).await;
                let held = content(&sim);
                chip(&sim).fail_at(at, fault);
                let cut = flash(&sim, BootButtonChoice::Skip).await;
                assert!(cut.is_err(), "{name}");
                chip(&sim).power_cycle();
                let holds = content(&sim);
                match state(&sim).await {
                    Running::Bootloader => {}
                    Running::Flash => {
                        assert!(holds == held || image().is_in(&holds), "{name}: {cut:?}");
                    }
                    other => panic!("{name}: {other:?} after {cut:?}"),
                }
            }
        });
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_first_flash_cut_over_a_blank_chip() {
        cut_a_first_flash_over(Before::Blank).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_first_flash_cut_over_the_same_boot_page() {
        cut_a_first_flash_over(Before::SamePage).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_first_flash_cut_over_an_older_boot_page() {
        cut_a_first_flash_over(Before::OlderPage).await;
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 1)]
    async fn a_first_flash_cut_over_the_layout_without_one() {
        cut_a_first_flash_over(Before::NoPage).await;
    }

    /// Runs `run` on `cases` in a few parts at once, each on a thread and a runtime of its own.
    pub(crate) fn on_threads<C: Sync>(cases: &[C], run: impl AsyncFn(&[C]) + Sync) {
        const THREADS: usize = 4;
        std::thread::scope(|scope| {
            for part in cases.chunks(cases.len().div_ceil(THREADS)) {
                let run = &run;
                scope.spawn(move || {
                    let runtime = tokio::runtime::Builder::new_multi_thread()
                        .worker_threads(1)
                        .enable_all()
                        .build()
                        .unwrap();
                    runtime.block_on(run(part));
                });
            }
        });
    }

    async fn interrupted_at(name: String, at: usize, fault: Fault) {
        let sim = blank(&[&name]);
        chip(&sim).fail_at(at, fault);
        let first = flash(&sim, BootButtonChoice::Set).await;
        chip(&sim).power_cycle();
        match state(&sim).await {
            Running::Bootloader => {
                flash(&sim, BootButtonChoice::Set)
                    .await
                    .unwrap_or_else(|e| panic!("{name}: again after {first:?}: {e}"));
            }
            Running::Flash => {
                set_button(&sim)
                    .await
                    .unwrap_or_else(|e| panic!("{name}: the button after {first:?}: {e}"));
            }
            other => panic!("{name}: {other:?} after {first:?}"),
        }
        assert_eq!(chip(&sim).optr(), BUTTON_OPTR, "{name}");
        assert_eq!(chip(&sim).option_writes(), 1, "{name}");
        assert_eq!(state(&sim).await, Running::Flash, "{name}");
        assert_eq!(sim.dongles().await.len(), 1, "{name}");
    }
}
