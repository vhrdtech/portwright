//! `portwright fw` - firmware version and update over USB, no debug probe (CLI-10, FW-12), from the latest release
//! (CLI-60), and the first flash of a board without firmware (CLI-82).

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::builder::{PossibleValuesParser, TypedValueParser};
use clap::{Args, Subcommand};
use clap_complete::engine::ArgValueCompleter;
use indicatif::{ProgressBar, ProgressStyle};
use portwright_core::DeviceEntry;
use portwright_core::any_line::{AnyLine, ApiLine, Line};
use portwright_core::first_flash::{
    self, BootButton, BootButtonChoice, BootButtonReport, FirstFlashReport,
};
use portwright_core::image::PageInfo;
use portwright_core::release::{
    self, Downloaded, FIRST_FLASH_COMMAND, FirmwareRelease, Freshness, ReleaseError,
};
use portwright_core::signature::SignatureError;
use portwright_core::update::{FirmwareImage, FirmwareVersion, UpdateReport, UpdateStep};
use portwright_core::variant::{self, FirmwareVariant, SHIPPED, VariantChange};

use crate::cli::Format;
use crate::completion;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::theme::{self, Theme};

#[derive(Debug, Subcommand)]
pub enum Fw {
    /// Show the running firmware and the latest release's: name, version, git commit, build profile, API version
    ///
    /// The latest release is asked from GitHub. Without network the line says it could not check, and the exit
    /// code stays 0.
    Version,
    /// Write the latest firmware release, or a firmware ELF, over USB and wait for it to start
    ///
    /// Without ELF, takes the latest release from GitHub and checks its SHA-256 and its signature, made with a key
    /// built into pw, before anything is written: on a mismatch, or without a signature, nothing is. A dongle that
    /// already runs the latest release, or a newer version, is left alone unless --force. One whose firmware reports
    /// another board revision than the release is signed for, or none, is refused, also with --force.
    ///
    /// An ELF given as a file is written without a signature check, and a line on stderr says so: only give one you
    /// trust.
    ///
    /// The dongle keeps the firmware variant it runs, standard or lab. --variant switches it: standard has the USB
    /// network interface, lab has CAN in its room. A switch says what is gained and lost and asks first; --yes answers
    /// for a script. The settings stay. An ELF of the other variant is refused without --variant.
    ///
    /// Reboots the dongle into the STM32 ROM bootloader, erases, writes and verifies the image, starts it and prints
    /// the old and the new version. Takes about 45 seconds. The USB hub in the dongle stays
    /// up, so devices behind it are not disturbed until the new firmware starts.
    ///
    /// Interrupted, the board waits in the bootloader and `pw fw first-flash` writes it from there. The boot page, the
    /// small program at the start of the flash that checks the firmware at every start, is never written by an update. A
    /// board that has none yet, or an ELF without one, is refused before anything is written.
    #[command(after_help = "Examples:
  pw fw update                 the latest release on the selected dongle
  pw fw update --all           the latest release on every connected dongle, one after another
  pw fw update --variant lab   switch to the lab firmware, which has CAN and no network interface
  pw fw update portwright.elf  an ELF built here (fw/portwright/target/thumbv6m-none-eabi/release/portwright)")]
    Update(Update),
    /// Flash a board that has no firmware yet, over USB: it waits in the STM32 ROM bootloader
    ///
    /// A blank board shows up on USB as an STM32 bootloader (0483:df11), not as a Portwright. Writes and verifies the
    /// latest release, or ELF, starts it and prints the version that came up. The release's signature is checked as in
    /// `fw update`, an ELF's is not. With several boards in the bootloader,
    /// pick one with --device SERIAL or --device path:PATH; none is guessed.
    ///
    /// Once the image is verified, sets the chip's option that makes the boot button work (nBOOT_SEL = 0) and reads
    /// it back. Keep the board plugged in during that step: losing power inside it can lock the chip for good.
    /// Interrupted anywhere else, the board can be flashed again. The boot page is written too, unless the board has the
    /// same one. The bootloader does not tell the board's revision:
    /// flash revision B boards only.
    ///
    /// Nor does it tell which firmware variant the board had: without --variant the standard one is written, and a line
    /// on stderr says so.
    #[command(after_help = "Examples:
  pw fw first-flash                   the latest release on the only board in the bootloader
  pw --device 2038 fw first-flash     one of several, by the start of its serial
  pw fw first-flash portwright.elf    an ELF built here
  pw fw first-flash --no-boot-button  leave the chip's options as they are")]
    FirstFlash(FirstFlash),
    /// Make the boot button of a running dongle work, when the first flash left it out
    ///
    /// Reboots the dongle into the STM32 ROM bootloader, reads the chip's option bytes and changes nBOOT_SEL to 0
    /// only when it is not 0 yet, reads it back and starts the firmware again. Keep the dongle plugged in: losing
    /// power inside the write can lock the chip for good.
    BootButton,
}

#[derive(Debug, Args)]
pub struct FirstFlash {
    /// Firmware ELF, `-` for stdin [default: the latest release]
    #[arg(value_name = "ELF", add = ArgValueCompleter::new(completion::elf_files))]
    elf: Option<PathBuf>,
    /// Leave the chip's option bytes alone: the boot button does nothing until `pw fw boot-button`
    #[arg(long)]
    no_boot_button: bool,
    /// The firmware variant to write: standard (USB network interface) or lab (CAN) [default: the ELF's, or standard]
    #[arg(long, value_name = "VARIANT", value_parser = variant_parser())]
    variant: Option<FirmwareVariant>,
}

#[derive(Debug, Args)]
pub struct Update {
    /// Firmware ELF, `-` for stdin [default: the latest release]
    #[arg(value_name = "ELF", add = ArgValueCompleter::new(completion::elf_files))]
    elf: Option<PathBuf>,
    /// Update every connected dongle, one after another, a result line each; --device is not used
    #[arg(long)]
    all: bool,
    /// Write the latest release also to a dongle that already runs it, or a newer version
    #[arg(long)]
    force: bool,
    /// Switch to this firmware variant: standard (USB network interface) or lab (CAN) [default: the one that runs]
    #[arg(long, value_name = "VARIANT", value_parser = variant_parser())]
    variant: Option<FirmwareVariant>,
    /// Switch the variant without asking; other updates never ask
    #[arg(short = 'y', long)]
    yes: bool,
}

/// `standard` or `lab`.
fn variant_parser() -> impl TypedValueParser<Value = FirmwareVariant> {
    PossibleValuesParser::new(FirmwareVariant::ALL.map(FirmwareVariant::name)).try_map(|name| {
        FirmwareVariant::from_name(&name).ok_or_else(|| format!("no firmware variant {name}"))
    })
}

pub fn run(ctx: &Context, cmd: Fw) -> anyhow::Result<ExitCode> {
    match cmd {
        Fw::Version => version(ctx),
        Fw::Update(args) => update(ctx, &args),
        Fw::FirstFlash(args) => first_flash(ctx, &args),
        Fw::BootButton => boot_button(ctx),
    }
}

fn first_flash(ctx: &Context, args: &FirstFlash) -> anyhow::Result<ExitCode> {
    let selector = super::selector(ctx)?;
    let runtime = super::runtime()?;
    // the board first: without one nothing is downloaded
    let boards = &ctx.host.rom_boards;
    let board = runtime.block_on(first_flash::find_rom_board(boards, selector.as_ref()))?;
    let mut out = Output::stdout(ctx);
    let (image, release) = match &args.elf {
        Some(path) => {
            let image = local_image(ctx, path)?;
            if let Err(why) = is_the_variant_asked_for(&image, args.variant) {
                return Ok(ctx.fail(ExitCode::BadArgs, why));
            }
            (image, None)
        }
        None => {
            let latest = latest(ctx)?;
            warn_of_an_old_release(ctx, &latest);
            let variant = args.variant.unwrap_or_else(|| {
                ctx.explain(format!(
                    "a board in the bootloader cannot say which firmware it had: writing the {SHIPPED} firmware \
                     (--variant {} for the other)",
                    other(SHIPPED)
                ));
                SHIPPED
            });
            let downloaded = download(ctx, &latest, variant)?;
            if ctx.format == Format::Text {
                out.record(&Checked {
                    release: &latest,
                    variant,
                    signed_by: &downloaded.signed_by,
                })?;
            }
            (downloaded.image, Some(latest))
        }
    };
    let choice = if args.no_boot_button {
        BootButtonChoice::Skip
    } else {
        BootButtonChoice::Set
    };
    let bar = Bar::new(ctx);
    let report = runtime.block_on(first_flash::first_flash(
        boards,
        &board,
        &image,
        choice,
        |step, done, total| {
            warn_before_options(ctx, &bar, step);
            bar.step(step, done, total);
        },
    ));
    bar.finish();
    let report = report?;
    if let Some(release) = &release {
        warn_of_another_version(ctx, release, &report.serial, &report.new);
    }
    out.emit(&FirstFlashed {
        report,
        release: release.map(|r| r.tag),
    })?;
    Ok(ExitCode::Success)
}

fn boot_button(ctx: &Context) -> anyhow::Result<ExitCode> {
    let selector = super::selector(ctx)?;
    let bar = Bar::new(ctx);
    let result = super::runtime()?.block_on(async {
        let dongle = super::open_any_line(ctx, selector.as_ref()).await?;
        let serial = dongle.entry().serial.clone();
        let report =
            first_flash::set_boot_button(&ctx.host.rom_boards, dongle, |step, done, total| {
                warn_before_options(ctx, &bar, step);
                bar.step(step, done, total);
            })
            .await?;
        portwright_core::Result::Ok((serial, report))
    });
    bar.finish();
    let (serial, report) = result?;
    Output::stdout(ctx).emit(&ButtonSet {
        serial: &serial,
        report: &report,
    })?;
    Ok(ExitCode::Success)
}

/// Right before the option bytes are written, also with `-q`: from here on pulling the plug can cost the chip.
fn warn_before_options(ctx: &Context, bar: &Bar, step: UpdateStep) {
    if step != UpdateStep::BootButton {
        return;
    }
    bar.bar.suspend(|| {
        ctx.explain(
            "setting the boot button option: keep the board plugged in, with nothing on its plug, until this command ends",
        );
    });
}

/// `SERIAL: boot button ...`, one line.
fn button_line(
    out: &mut dyn Write,
    th: &Theme,
    serial: &str,
    r: &BootButtonReport,
) -> io::Result<()> {
    let state = match r.boot_button {
        BootButton::Set => th.ok("set"),
        BootButton::AlreadySet => th.ok("already set"),
        BootButton::Skipped => th.warn("not set, `pw fw boot-button` does it later"),
    };
    writeln!(
        out,
        "{}: boot button {state} {}",
        th.key(serial),
        th.dim(format!("(FLASH_OPTR {:#010x})", r.flash_optr))
    )
}

/// What a first flash did, and the release it wrote (`None` for a file).
struct FirstFlashed {
    report: FirstFlashReport,
    release: Option<String>,
}

impl Render for FirstFlashed {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let r = &self.report;
        writeln!(
            out,
            "{}: {}, {} bytes in {:.1} s",
            th.key(&r.serial),
            th.ok(&r.new),
            th.value(r.bytes),
            r.seconds
        )?;
        if r.new_api.line != Line::ThisHost {
            writeln!(
                out,
                "{}: {} {}{}",
                th.key(&r.serial),
                th.key("portwright_api"),
                th.value(&r.new_api.version),
                line_note(&r.new_api, th)
            )?;
        }
        button_line(out, th, &r.serial, &r.button)
    }

    fn json(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(&self.report).unwrap_or_default();
        v["result"] = "flashed".into();
        v["release"] = self.release.as_deref().into();
        v
    }
}

/// What `fw boot-button` did.
struct ButtonSet<'a> {
    serial: &'a str,
    report: &'a BootButtonReport,
}

impl Render for ButtonSet<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        button_line(out, th, self.serial, self.report)
    }

    fn json(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self.report).unwrap_or_default();
        v["serial"] = self.serial.into();
        v
    }
}

/// The latest release on the host's release source.
fn latest(ctx: &Context) -> Result<FirmwareRelease, ReleaseError> {
    ctx.host
        .releases
        .as_deref()
        .ok_or(ReleaseError::NoSource)?
        .latest()
}

/// The latest release may be older than this `pw`: its signature is still valid, and only this tells.
fn warn_of_an_old_release(ctx: &Context, latest: &FirmwareRelease) {
    let pw = &ctx.host.pw_version;
    if latest.is_older_than(pw) {
        ctx.warn(format!(
            "the latest release {} is older than this pw ({pw}): this pw is a development build, or an old release is \
             offered as the latest",
            latest.tag
        ));
    }
}

/// After `release` was written to the dongle `serial`: `new`, the firmware that came up, says another version.
fn warn_of_another_version(
    ctx: &Context,
    release: &FirmwareRelease,
    serial: &str,
    new: &FirmwareVersion,
) {
    if !release.is_version_of(new) {
        ctx.warn(format!(
            "{serial}: release {} was written, but the firmware that came up says it is {}",
            release.tag, new.version
        ));
    }
}

/// Through the dynamic client: a firmware on another wire line tells its version too, with what to do about it.
fn version(ctx: &Context) -> anyhow::Result<ExitCode> {
    let selector = super::selector(ctx)?;
    let (api, fw, boot_page) = super::runtime()?.block_on(async {
        let dongle = super::open_any_line(ctx, selector.as_ref()).await?;
        let fw = dongle.firmware_version().await;
        let boot_page = dongle.boot_page().await;
        let api = dongle.api().clone();
        dongle.close().await?;
        portwright_core::Result::Ok((api, fw?, boot_page?))
    })?;
    let latest = latest(ctx);
    let refused = match (&latest, ctx.host.releases.as_deref()) {
        (Ok(r), Some(source)) => {
            release::signature_asset(source, r, fw.variant.unwrap_or(SHIPPED)).err()
        }
        _ => None,
    };
    Output::stdout(ctx).emit(&Version {
        api: &api,
        fw: &fw,
        boot_page,
        latest: &latest,
        refused: refused.as_ref(),
    })?;
    Ok(ExitCode::Success)
}

/// An error with its causes on one line, `a: b: c`.
fn chain(e: &dyn std::error::Error) -> String {
    let mut text = e.to_string();
    let mut cause = e.source();
    while let Some(c) = cause {
        text.push_str(": ");
        text.push_str(&c.to_string());
        cause = c.source();
    }
    text
}

/// The running firmware, the API version it answers with, the boot page and the latest release.
struct Version<'a> {
    api: &'a ApiLine,
    fw: &'a FirmwareVersion,
    boot_page: Option<PageInfo>,
    latest: &'a Result<FirmwareRelease, ReleaseError>,
    /// Why `fw update` would not take the latest release: it has no signature, or this `pw` has no key. The signature
    /// itself is checked on the download.
    refused: Option<&'a SignatureError>,
}

impl Render for Version<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(out, "{}", th.value(self.fw))?;
        writeln!(
            out,
            "{} {}{}",
            th.key("portwright_api"),
            th.value(&self.api.version),
            line_note(self.api, th)
        )?;
        let page = th.key("boot page");
        match self.boot_page {
            Some(p) => writeln!(out, "{page} {}", th.value(p.version))?,
            None => writeln!(
                out,
                "{page} {}, hold the boot button while plugging the board in, then `{FIRST_FLASH_COMMAND}`",
                th.warn("none")
            )?,
        }
        match self.latest {
            Ok(r) => {
                let freshness = Freshness::of(self.fw, r);
                let state = match freshness {
                    Freshness::UpToDate => th.ok(freshness.to_string()),
                    // without a boot page the way to it is the line above
                    Freshness::UpdateAvailable
                        if self.boot_page.is_some() && self.refused.is_none() =>
                    {
                        th.warn(format!("{freshness}: pw fw update"))
                    }
                    _ => th.dim(freshness.to_string()),
                };
                writeln!(
                    out,
                    "{} {} {}, {state}",
                    th.key("latest"),
                    th.value(&r.version),
                    th.dim(format!("({})", r.tag))
                )?;
                match self.refused {
                    Some(e) => writeln!(out, "{} {e}", th.warn("not trusted:")),
                    None => Ok(()),
                }
            }
            Err(e) => writeln!(
                out,
                "{} {}",
                th.key("latest"),
                th.dim(format!("could not check: {}", chain(e)))
            ),
        }
    }

    fn json(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self.fw).unwrap_or_default();
        v["api_version"] = self.api.version.as_str().into();
        v["api_wire"] = self.api.wire.as_deref().into();
        v["api_line"] = self.api.line.as_str().into();
        v["boot_page"] = self.boot_page.map_or(
            serde_json::Value::Null,
            |p| serde_json::json!({ "layout": p.layout, "version": p.version }),
        );
        match self.latest {
            Ok(r) => {
                v["latest"] = serde_json::json!({
                    "version": r.version.to_string(),
                    "tag": r.tag,
                    "freshness": Freshness::of(self.fw, r),
                    "refused": self.refused.map(ToString::to_string),
                });
            }
            Err(e) => {
                v["latest"] = serde_json::Value::Null;
                v["latest_error"] = chain(e).into();
            }
        }
        v
    }
}

/// After an API version on another wire line than this pw's: what fixes it. Empty on this pw's line.
fn line_note(api: &ApiLine, th: &Theme) -> String {
    let wire = api
        .wire
        .as_deref()
        .map_or_else(|| "no wire version".to_owned(), |w| format!("wire {w}"));
    match api.line {
        Line::ThisHost => String::new(),
        Line::Older => format!(
            " ({wire}), {}",
            th.warn("an older line than this pw's: a firmware update brings it to this line")
        ),
        Line::Newer => format!(
            " ({wire}), {}",
            th.warn("a newer line than this pw's: only `pw fw` commands work, update pw")
        ),
    }
}

/// Where the image comes from.
enum Source {
    File(FirmwareImage),
    /// The latest release, downloaded once a dongle needs it.
    Release(Box<FirmwareRelease>),
}

fn update(ctx: &Context, args: &Update) -> anyhow::Result<ExitCode> {
    let source = match &args.elf {
        Some(path) => {
            let image = local_image(ctx, path)?;
            if let Err(why) = is_the_variant_asked_for(&image, args.variant) {
                return Ok(ctx.fail(ExitCode::BadArgs, why));
            }
            Source::File(image)
        }
        None => {
            let latest = latest(ctx)?;
            warn_of_an_old_release(ctx, &latest);
            Source::Release(Box::new(latest))
        }
    };
    let runtime = super::runtime()?;
    let entries = runtime.block_on(targets(ctx, args.all))?;
    let planned: Vec<Planned> = entries
        .iter()
        .map(|entry| plan(ctx, &runtime, entry, &source, args))
        .collect();
    if let Some(to) = args.variant
        && let Err(exit) = agree_to_switch(ctx, &entries, &planned, to, args.yes)
    {
        return Ok(exit);
    }

    let mut out = Output::stdout(ctx);
    let mut downloaded = BTreeMap::new();
    if let Source::Release(release) = &source {
        for planned in &planned {
            let Planned::Write { variant, .. } = *planned else {
                continue;
            };
            if let Entry::Vacant(slot) = downloaded.entry(variant) {
                let files = slot.insert(download(ctx, release, variant)?);
                if ctx.format == Format::Text {
                    out.record(&Checked {
                        release,
                        variant,
                        signed_by: &files.signed_by,
                    })?;
                }
            }
        }
    }

    let change = match args.variant {
        Some(_) => VariantChange::Allow,
        None => VariantChange::Refuse,
    };
    let mut outcomes = entries.iter().zip(planned).map(|(entry, planned)| {
        let variant = match planned {
            Planned::Leave(outcome) => return *outcome,
            Planned::Write { variant, .. } => variant,
        };
        let (image, release) = match &source {
            Source::File(image) => (image, None),
            Source::Release(release) => (&downloaded[&variant].image, Some(release.as_ref())),
        };
        write(ctx, &runtime, entry, (image, change), release)
    });
    if args.all {
        report_all(ctx.format, &mut out, outcomes)
    } else {
        let outcome = outcomes
            .next()
            .expect("one dongle is selected without --all");
        if let Err(Skip::Failed(e)) = outcome.result {
            return Err(e);
        }
        out.emit(&outcome)?;
        Ok(ExitCode::Success)
    }
}

/// The dongles to update: every listed one with `--all`, else the one `--device` selects.
async fn targets(ctx: &Context, all: bool) -> anyhow::Result<Vec<DeviceEntry>> {
    let listed = super::list(ctx).await?;
    if !all {
        let selector = super::selector(ctx)?;
        return match portwright_core::device::select(&listed, selector.as_ref()) {
            Ok(one) => Ok(vec![one.clone()]),
            // several dongles and none picked: the ones in the bootloader are not what is missing
            Err(e) if selector.is_none() && !listed.is_empty() => Err(e.into()),
            Err(e) => Err(or_in_bootloader(ctx, e).await.into()),
        };
    }
    if listed.is_empty() {
        let none = portwright_core::Error::NoDevice("no Portwright is connected".to_owned());
        return Err(or_in_bootloader(ctx, none).await.into());
    }
    Ok(listed)
}

/// `missing`, that no dongle is there to update, with the boards that wait in the ROM bootloader: an interrupted
/// update leaves one there (FW-100).
async fn or_in_bootloader(
    ctx: &Context,
    missing: portwright_core::Error,
) -> portwright_core::Error {
    let portwright_core::Error::NoDevice(why) = missing else {
        return missing;
    };
    // the missing dongle is the error to tell, also when this listing fails
    let boards = first_flash::rom_boards(&ctx.host.rom_boards)
        .await
        .unwrap_or_default();
    if boards.is_empty() {
        return portwright_core::Error::NoDevice(why);
    }
    let list: String = boards.iter().map(|b| format!("\n  {b}")).collect();
    portwright_core::Error::NoDevice(format!(
        "{why}\nin the ROM bootloader, as an interrupted update leaves a board; `{FIRST_FLASH_COMMAND}` writes it:{list}"
    ))
}

/// What an update does with one dongle, before anything is written.
enum Planned {
    /// Nothing is written, for this reason.
    Leave(Box<Outcome>),
    /// It gets the image of `variant`.
    Write {
        variant: FirmwareVariant,
        /// It runs the other variant now.
        is_switch: bool,
    },
}

/// What happens to the dongle `entry`. It keeps the variant it runs, unless `--variant` names one. With a release and
/// without `--force`, a dongle already on it or on a newer version is left alone, a switch to the other variant of the
/// same version excepted.
fn plan(
    ctx: &Context,
    runtime: &tokio::runtime::Runtime,
    entry: &DeviceEntry,
    source: &Source,
    args: &Update,
) -> Planned {
    let leave = |skip| {
        Planned::Leave(Box::new(Outcome {
            serial: entry.serial.clone(),
            result: Err(skip),
            release: None,
        }))
    };
    let runs = match runtime.block_on(running_version(entry)) {
        Ok(fw) => Some(fw),
        // a file, or --force, is also for a firmware that cannot say what it is; a switch is not
        Err(_) if args.variant.is_none() && (args.force || matches!(source, Source::File(_))) => {
            None
        }
        Err(e) => return leave(Skip::Failed(e.into())),
    };
    let old = runs.as_ref().and_then(|fw| fw.variant);
    let is_switch = args.variant.is_some() && old.is_some() && args.variant != old;
    let latest = match source {
        Source::File(image) => {
            return Planned::Write {
                // only to tell a switch: the image is there, and the update refuses the other variant itself
                variant: image.variant().unwrap_or(SHIPPED),
                is_switch,
            };
        }
        Source::Release(latest) => latest,
    };
    if let Some(fw) = runs
        && !args.force
    {
        match Freshness::of(&fw, latest) {
            Freshness::Newer => {
                return leave(Skip::Newer {
                    runs: fw,
                    latest: latest.tag.clone(),
                });
            }
            f if is_current(f, old, args.variant) => return leave(Skip::UpToDate(fw)),
            _ => {}
        }
    }
    let variant = args.variant.or(old).unwrap_or_else(|| {
        ctx.explain(format!(
            "{}: its firmware does not say which variant it is: writing the {SHIPPED} firmware (--variant {} for the \
             other)",
            entry.serial,
            other(SHIPPED)
        ));
        SHIPPED
    });
    Planned::Write { variant, is_switch }
}

/// Nothing to write: the latest release runs, as the variant `asked` for. A firmware that does not say its variant is not
/// known to be that one.
fn is_current(
    freshness: Freshness,
    runs: Option<FirmwareVariant>,
    asked: Option<FirmwareVariant>,
) -> bool {
    !freshness.wants_update() && asked.is_none_or(|asked| runs == Some(asked))
}

/// The variant that is not `variant`.
fn other(variant: FirmwareVariant) -> FirmwareVariant {
    match variant {
        FirmwareVariant::Standard => FirmwareVariant::Lab,
        FirmwareVariant::Lab => FirmwareVariant::Standard,
    }
}

/// Tells what the switch to `to` changes, for all dongles that switch at once, and asks for it unless `is_agreed`
/// (`--yes`). The exit code when it is not to be.
fn agree_to_switch(
    ctx: &Context,
    entries: &[DeviceEntry],
    planned: &[Planned],
    to: FirmwareVariant,
    is_agreed: bool,
) -> Result<(), ExitCode> {
    let switching: Vec<&str> = entries
        .iter()
        .zip(planned)
        .filter(|(_, p)| {
            matches!(
                p,
                Planned::Write {
                    is_switch: true,
                    ..
                }
            )
        })
        .map(|(entry, _)| entry.serial.as_str())
        .collect();
    if switching.is_empty() {
        return Ok(());
    }
    let from = other(to);
    let boards = switching.join(", ");
    ctx.explain(format!("{boards}: from the {from} to the {to} firmware"));
    ctx.explain(format!("gained: {}", variant::only_in(to)));
    ctx.explain(format!("lost: {}", variant::only_in(from)));
    ctx.explain("the settings stay");
    if is_agreed {
        return Ok(());
    }
    if !ctx.can_ask() {
        return Err(ctx.fail(
            ExitCode::BadArgs,
            "a switch of the variant needs --yes where nobody can be asked; nothing was written",
        ));
    }
    if ctx.confirm(format!("write the {to} firmware to {boards}?")) {
        Ok(())
    } else {
        Err(ctx.fail(ExitCode::Failure, "nothing was written"))
    }
}

/// Refuses a file that is not the variant `--variant` names, with the reason.
fn is_the_variant_asked_for(
    image: &FirmwareImage,
    asked: Option<FirmwareVariant>,
) -> Result<(), String> {
    let Some(asked) = asked else {
        return Ok(());
    };
    match image.variant() {
        Some(is) if is == asked => Ok(()),
        Some(is) => Err(format!(
            "the ELF is the {is} firmware, not the {asked} one; nothing was written"
        )),
        None => Err(format!(
            "the ELF does not say that it is the {asked} firmware; nothing was written"
        )),
    }
}

/// Writes `image` to the listed dongle `entry`, with a progress bar on stderr.
fn write(
    ctx: &Context,
    runtime: &tokio::runtime::Runtime,
    entry: &DeviceEntry,
    (image, change): (&FirmwareImage, VariantChange),
    release: Option<&FirmwareRelease>,
) -> Outcome {
    let bar = Bar::new(ctx);
    let report = runtime.block_on(async {
        let dongle = AnyLine::open_entry(entry.clone()).await?;
        dongle
            .update_firmware(&ctx.host.rom_boards, image, change, |step, done, total| {
                bar.step(step, done, total)
            })
            .await
    });
    bar.finish();
    if let (Some(release), Ok(report)) = (release, &report) {
        warn_of_another_version(ctx, release, &report.serial, &report.new);
    }
    Outcome {
        serial: entry.serial.clone(),
        result: report.map_err(|e| Skip::Failed(e.into())),
        release: release.map(|r| r.tag.clone()),
    }
}

/// The outcomes of `--all`: text and jsonl a line per dongle as it is done, json one array at the end. The exit
/// code is the first failure's, after every dongle had its turn.
fn report_all(
    format: Format,
    out: &mut Output<Box<dyn Write + Send>>,
    outcomes: impl Iterator<Item = Outcome>,
) -> anyhow::Result<ExitCode> {
    let mut code = ExitCode::Success;
    let mut done = Vec::new();
    for outcome in outcomes {
        if let Err(Skip::Failed(e)) = &outcome.result
            && code == ExitCode::Success
        {
            code = ExitCode::from(e);
        }
        if format == Format::Json {
            done.push(outcome);
        } else {
            out.record(&outcome)?;
        }
    }
    if format == Format::Json {
        out.emit(&Outcomes(&done))?;
    }
    Ok(code)
}

/// The firmware a listed dongle runs, on whatever wire line.
async fn running_version(entry: &DeviceEntry) -> portwright_core::Result<FirmwareVersion> {
    let dongle = AnyLine::open_entry(entry.clone()).await?;
    let fw = dongle.firmware_version().await;
    dongle.close().await?;
    fw
}

/// The release's image, its SHA-256 and its signature checked.
fn download(
    ctx: &Context,
    r: &FirmwareRelease,
    variant: FirmwareVariant,
) -> anyhow::Result<Downloaded> {
    let source = ctx.host.releases.as_deref().ok_or(ReleaseError::NoSource)?;
    let bar = Bar::new(ctx);
    let downloaded = release::download(source, r, variant, &mut |done, total| {
        bar.download(&r.files(variant).elf.name, done, total);
    });
    bar.finish();
    Ok(downloaded.map_err(portwright_core::Error::from)?)
}

/// A downloaded release that passed its checks: the first line of `--format text`, before any dongle's.
struct Checked<'a> {
    release: &'a FirmwareRelease,
    variant: FirmwareVariant,
    /// The key that signed it.
    signed_by: &'a str,
}

impl Render for Checked<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(
            out,
            "{} {}: {}, SHA-256 {}, {} {}",
            th.key("release"),
            th.value(&self.release.tag),
            self.release.files(self.variant).elf.name,
            th.ok("matches"),
            th.ok("signed"),
            th.dim(format!("(key {})", self.signed_by))
        )
    }

    fn json(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self.release).unwrap_or_default();
        v["signed_by"] = self.signed_by.into();
        v
    }
}

/// The firmware ELF the person named, `-` for stdin. Nothing says who made it, so stderr does.
fn local_image(ctx: &Context, elf: &Path) -> anyhow::Result<FirmwareImage> {
    let image = read_image(elf)?;
    let name = if elf.as_os_str() == "-" {
        "the firmware from stdin".to_owned()
    } else {
        elf.display().to_string()
    };
    ctx.warn(format!(
        "{name} is not a signed release: no signature is checked"
    ));
    Ok(image)
}

fn read_image(elf: &Path) -> anyhow::Result<FirmwareImage> {
    if elf.as_os_str() == "-" {
        let mut bytes = Vec::new();
        std::io::stdin()
            .take(release::ELF_SIZE_MAX_BYTES)
            .read_to_end(&mut bytes)?;
        return Ok(FirmwareImage::from_elf(&bytes)?);
    }
    Ok(FirmwareImage::from_elf_file(elf)?)
}

/// Why a dongle got no new firmware.
enum Skip {
    /// It runs the latest release already.
    UpToDate(FirmwareVersion),
    /// It runs a version newer than the latest release, whose tag is `latest`.
    Newer {
        runs: FirmwareVersion,
        latest: String,
    },
    Failed(anyhow::Error),
}

/// What happened to one dongle.
struct Outcome {
    serial: String,
    result: Result<UpdateReport, Skip>,
    /// The tag of the release written, `None` for a file.
    release: Option<String>,
}

/// The outcomes of `--all`, one JSON array.
struct Outcomes<'a>(&'a [Outcome]);

impl Render for Outcomes<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        self.0.iter().try_for_each(|o| o.text(out, th))
    }

    fn json(&self) -> serde_json::Value {
        self.0.iter().map(Render::json).collect()
    }
}

impl Render for Outcome {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        match &self.result {
            Ok(r) => Report(r).text(out, th),
            Err(Skip::UpToDate(fw)) => writeln!(
                out,
                "{}: {}, {}",
                th.key(&self.serial),
                th.ok("up to date"),
                th.value(fw)
            ),
            Err(Skip::Newer { runs, latest }) => writeln!(
                out,
                "{}: {} than the latest release {latest}, left alone (--force writes {latest}): {}",
                th.key(&self.serial),
                th.warn("newer"),
                th.value(runs)
            ),
            Err(Skip::Failed(e)) => writeln!(
                out,
                "{}: {} {}",
                th.key(&self.serial),
                th.bad("failed:"),
                crate::exit::message(e)
            ),
        }
    }

    fn json(&self) -> serde_json::Value {
        match &self.result {
            Ok(r) => {
                let mut v = Report(r).json();
                v["release"] = self.release.as_deref().into();
                v
            }
            Err(Skip::UpToDate(fw)) => serde_json::json!({
                "serial": self.serial,
                "result": "up_to_date",
                "old": fw,
                "new": fw,
            }),
            Err(Skip::Newer { runs, latest }) => serde_json::json!({
                "serial": self.serial,
                "result": "newer",
                "latest": latest,
                "old": runs,
                "new": runs,
            }),
            Err(Skip::Failed(e)) => serde_json::json!({
                "serial": self.serial,
                "result": "failed",
                "error": crate::exit::message(e),
                "exit": ExitCode::from(e).name(),
            }),
        }
    }
}

/// What an update did: the old and the new firmware.
struct Report<'a>(&'a UpdateReport);

impl Render for Report<'_> {
    /// One line: `SERIAL: old -> new, N bytes in S s`.
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let r = self.0;
        let old = r
            .old
            .as_ref()
            .map_or("(unknown)".to_owned(), ToString::to_string);
        writeln!(
            out,
            "{}: {} -> {}, {} bytes in {:.1} s",
            th.key(&r.serial),
            th.dim(old),
            th.ok(&r.new),
            th.value(r.bytes),
            r.seconds
        )?;
        if r.new_api.line != Line::ThisHost {
            writeln!(
                out,
                "{}: {} {}{}",
                th.key(&r.serial),
                th.key("portwright_api"),
                th.value(&r.new_api.version),
                line_note(&r.new_api, th)
            )?;
        }
        if r.boot_page_version != r.image_boot_page_version {
            writeln!(
                out,
                "{}: {} {} stays, the image has {}: `{FIRST_FLASH_COMMAND}` writes it, an update does not",
                th.key(&r.serial),
                th.key("boot page"),
                th.value(r.boot_page_version),
                th.value(r.image_boot_page_version)
            )?;
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        let mut v = serde_json::to_value(self.0).unwrap_or_default();
        v["result"] = "updated".into();
        v
    }
}

/// The progress bar on stderr: hidden when stderr is not a terminal or with `-q`; plain without colour.
struct Bar {
    bar: ProgressBar,
}

impl Bar {
    fn new(ctx: &Context) -> Self {
        let colour = theme::colour_enabled(ctx.color, std::io::stderr().is_terminal());
        if ctx.quiet || !std::io::stderr().is_terminal() {
            return Bar {
                bar: ProgressBar::hidden(),
            };
        }
        let bar = ProgressBar::new(1);
        let bar_style = if colour {
            "{bar:30.cyan/blue}"
        } else {
            "{bar:30}"
        };
        bar.set_style(
            ProgressStyle::with_template(&format!(
                "{{msg:<28}} {bar_style} {{bytes}}/{{total_bytes}} {{elapsed}}"
            ))
            .expect("valid template"),
        );
        bar.enable_steady_tick(Duration::from_millis(120));
        Bar { bar }
    }

    fn step(&self, step: UpdateStep, done: u64, total: u64) {
        self.bar.set_message(step.to_string());
        match step {
            UpdateStep::Erase | UpdateStep::Write | UpdateStep::Verify => {
                self.bar.set_length(total);
                self.bar.set_position(done);
            }
            _ => {
                self.bar.set_length(1);
                self.bar.set_position(0);
            }
        }
    }

    /// The download of `name`: `done` of `total` bytes, `total` 0 when unknown.
    fn download(&self, name: &str, done: u64, total: u64) {
        self.bar.set_message(format!("download {name}"));
        self.bar.set_length(total.max(done));
        self.bar.set_position(done);
    }

    fn finish(&self) {
        self.bar.finish_and_clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::render;

    fn fw() -> FirmwareVersion {
        FirmwareVersion {
            name: "portwright".into(),
            version: "0.20.18".into(),
            git: Some("841ef1f".into()),
            dirty: true,
            profile: "release".into(),
            variant: Some(FirmwareVariant::Lab),
        }
    }

    #[test]
    fn the_latest_version_is_current_only_as_the_variant_asked_for() {
        use FirmwareVariant::{Lab, Standard};
        let up_to_date = |runs, asked| is_current(Freshness::UpToDate, runs, asked);
        assert!(up_to_date(Some(Standard), None));
        assert!(up_to_date(None, None));
        assert!(up_to_date(Some(Lab), Some(Lab)));
        assert!(!up_to_date(Some(Standard), Some(Lab)));
        assert!(!up_to_date(None, Some(Lab)), "it does not say what it is");
        assert!(!is_current(
            Freshness::UpdateAvailable,
            Some(Lab),
            Some(Lab)
        ));
    }

    fn release(version: &str) -> FirmwareRelease {
        let asset = |name: String| release::Asset {
            url: format!(
                "https://github.com/vhrdtech/portwright/releases/download/v{version}/{name}"
            ),
            name,
            size_bytes: 1,
        };
        let files = |variant| {
            let (elf, checksum) = release::asset_names(variant, &version.parse().unwrap());
            release::FirmwareFiles {
                signature: Some(asset(format!("{elf}.minisig"))),
                elf: asset(elf),
                checksum: asset(checksum),
            }
        };
        FirmwareRelease {
            tag: format!("v{version}"),
            version: version.parse().unwrap(),
            standard: files(FirmwareVariant::Standard),
            lab: files(FirmwareVariant::Lab),
        }
    }

    fn api(version: &str, wire: &str, line: Line) -> ApiLine {
        ApiLine {
            version: version.into(),
            wire: Some(wire.into()),
            line,
        }
    }

    #[test]
    fn version_text_and_json() {
        let fw = fw();
        let latest = Ok(release("0.20.19"));
        let api = api("0.5.1", "w3.0", Line::ThisHost);
        let v = Version {
            api: &api,
            fw: &fw,
            boot_page: Some(PageInfo {
                layout: 1,
                version: 1,
            }),
            latest: &latest,
            refused: None,
        };
        assert_eq!(
            render(Format::Text, &v),
            "portwright 0.20.18 lab (841ef1f-dirty, release)\nportwright_api 0.5.1\nboot page 1\nlatest 0.20.19 (v0.20.19), update available: pw fw update\n"
        );
        let v: serde_json::Value = serde_json::from_str(&render(Format::Json, &v)).unwrap();
        assert_eq!(v["version"], "0.20.18");
        assert_eq!(v["git"], "841ef1f");
        assert_eq!(v["variant"], "lab");
        assert_eq!(v["api_version"], "0.5.1");
        assert_eq!(v["api_line"], "this_host");
        assert_eq!(v["boot_page"]["version"], 1);
        assert_eq!(v["latest"]["version"], "0.20.19");
        assert_eq!(v["latest"]["freshness"], "update_available");
        assert_eq!(v["latest"]["refused"], serde_json::Value::Null);
    }

    #[test]
    fn version_says_when_the_latest_release_is_not_trusted() {
        let fw = fw();
        let latest = Ok(release("0.20.19"));
        let api = api("0.5.1", "w3.0", Line::ThisHost);
        let v = Version {
            api: &api,
            fw: &fw,
            boot_page: Some(PageInfo {
                layout: 1,
                version: 1,
            }),
            latest: &latest,
            refused: Some(&SignatureError::NoKeys),
        };
        let text = render(Format::Text, &v);
        assert!(
            text.contains(
                "\nlatest 0.20.19 (v0.20.19), update available\nnot trusted: this build has no release key"
            ),
            "{text}"
        );
        let v: serde_json::Value = serde_json::from_str(&render(Format::Json, &v)).unwrap();
        assert!(v["latest"]["refused"].is_string(), "{v}");
    }

    #[test]
    fn version_without_the_latest_release_says_why() {
        let fw = fw();
        let latest = Err(ReleaseError::NoSource);
        let api = api("0.10.0", "w3.0", Line::ThisHost);
        let v = Version {
            api: &api,
            fw: &fw,
            boot_page: None,
            latest: &latest,
            refused: None,
        };
        let text = render(Format::Text, &v);
        assert!(
            text.contains(&format!(
                "\nboot page none, hold the boot button while plugging the board in, then `{FIRST_FLASH_COMMAND}`\n"
            )),
            "{text}"
        );
        assert!(
            text.ends_with("latest could not check: this host has no release source\n"),
            "{text}"
        );
        let v: serde_json::Value = serde_json::from_str(&render(Format::Json, &v)).unwrap();
        assert_eq!(v["boot_page"], serde_json::Value::Null);
        assert_eq!(v["latest"], serde_json::Value::Null);
        assert!(v["latest_error"].is_string(), "{v}");
    }

    #[test]
    fn version_on_an_older_line_names_the_update() {
        let fw = fw();
        let latest = Err(ReleaseError::NoSource);
        let api = api("0.9.0", "w2.2", Line::Older);
        let v = Version {
            api: &api,
            fw: &fw,
            boot_page: Some(PageInfo {
                layout: 1,
                version: 1,
            }),
            latest: &latest,
            refused: None,
        };
        let text = render(Format::Text, &v);
        assert!(
            text.contains("portwright_api 0.9.0 (wire w2.2), an older line than this pw's: a firmware update brings it to this line\n"),
            "{text}"
        );
        let v: serde_json::Value = serde_json::from_str(&render(Format::Json, &v)).unwrap();
        assert_eq!(v["api_line"], "older");
        assert_eq!(v["api_wire"], "w2.2");
    }

    #[test]
    fn a_failed_dongle_is_one_line_with_its_exit_code() {
        let o = Outcome {
            serial: "204B319B5431".into(),
            result: Err(Skip::Failed(
                portwright_core::Error::Timeout("the ROM bootloader".into()).into(),
            )),
            release: None,
        };
        let text = render(Format::Text, &o);
        assert!(text.starts_with("204B319B5431: failed: "), "{text}");
        assert_eq!(text.lines().count(), 1, "{text}");
        let v: serde_json::Value = serde_json::from_str(&render(Format::Json, &o)).unwrap();
        assert_eq!(v["result"], "failed");
        assert_eq!(v["exit"], "timeout");
    }

    #[test]
    fn report_prints_old_and_new() {
        let r = UpdateReport {
            serial: "204B319B5431".into(),
            old: Some(fw()),
            old_api: api("0.9.0", "w2.2", Line::Older),
            new: FirmwareVersion {
                version: "0.20.19".into(),
                dirty: false,
                ..fw()
            },
            new_api: api("0.10.0", "w3.0", Line::ThisHost),
            bytes: 415_000,
            boot_page_version: 1,
            image_boot_page_version: 1,
            seconds: 43.21,
        };
        assert_eq!(
            render(Format::Text, &Report(&r)),
            "204B319B5431: portwright 0.20.18 lab (841ef1f-dirty, release) -> portwright 0.20.19 lab (841ef1f, release), 415000 bytes in 43.2 s\n"
        );
        let v: serde_json::Value =
            serde_json::from_str(&render(Format::Json, &Report(&r))).unwrap();
        assert_eq!(v["new"]["version"], "0.20.19");
        assert_eq!(v["serial"], "204B319B5431");
        assert_eq!(v["result"], "updated");
        assert_eq!(v["old_api"]["line"], "older");
        assert_eq!(v["new_api"]["line"], "this_host");

        // another boot page than the image's is no error
        let older_page = UpdateReport {
            boot_page_version: 0,
            ..r
        };
        let text = render(Format::Text, &Report(&older_page));
        assert!(
            text.ends_with(&format!("\n204B319B5431: boot page 0 stays, the image has 1: `{FIRST_FLASH_COMMAND}` writes it, an update does not\n")),
            "{text}"
        );

        // an image of another line is written all the same: the second line says so
        let other = UpdateReport {
            new_api: api("0.9.0", "w2.2", Line::Older),
            boot_page_version: 1,
            ..older_page
        };
        let text = render(Format::Text, &Report(&other));
        assert!(
            text.ends_with("\n204B319B5431: portwright_api 0.9.0 (wire w2.2), an older line than this pw's: a firmware update brings it to this line\n"),
            "{text}"
        );
    }
}
