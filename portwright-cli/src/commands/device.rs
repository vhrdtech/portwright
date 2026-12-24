//! `portwright device` - enumerate and inspect dongles.

use std::io::{self, Write};
use std::path::PathBuf;

use crate::cli::Format;
use crate::completion;
use crate::context::Context;
use crate::exit::ExitCode;
use crate::output::{Output, Render};
use crate::project_config;
use crate::theme::{Painted, Theme};
use clap::Subcommand;
use clap_complete::engine::ArgValueCandidates;
use portwright_core::any_line::Line;
use portwright_core::device::TreeNode;
use portwright_core::levels::DeviceSummary;
use portwright_core::release::UPDATE_COMMAND;
use portwright_core::{DeviceEntry, Dongle, FirmwareVariant, Selector};

mod counters;
mod label;
mod lock;
mod log;
mod reset_cause;

pub use counters::Counters;
pub use label::Label;
pub use lock::Lock;
pub use log::Log;
pub use reset_cause::ResetCause;

#[derive(Debug, Subcommand)]
pub enum Device {
    /// List connected dongles
    #[command(alias = "ls")]
    List {
        /// Show the dongles by USB bus, hub and port instead of a table
        #[arg(long)]
        tree: bool,
    },
    /// Show identity, serial and firmware version
    Info,
    /// Persist a default device for this project
    ///
    /// Resolves SELECTOR against the connected dongles and writes its serial number to the `device` key of
    /// `./portwright.toml`, so later commands in this directory (and below it) pick it without `--device`.
    Select {
        /// Device selector (serial number, index, USB path or label)
        #[arg(add = ArgValueCandidates::new(completion::devices))]
        selector: String,
    },
    /// Show or set the user label (`UserInfo`): a name and free-text notes
    Label(Label),
    /// Run a command while this dongle is locked: other `pw` runs wait or are refused (CORE-8)
    ///
    /// For jobs that must have the dongle to themselves, e.g. a CI job on a shared runner. `pw` and Python scripts
    /// the command starts know they run under the lock. Another user of the dongle fails with exit code 6 and the
    /// name of the holder, or waits with `--lock-wait`.
    Lock(Lock),
    /// Stored defmt log, decoded with the firmware's ELF (API-10)
    Log(Log),
    /// `cnt` counters, decoded with the firmware's ELF (API-9)
    Counters(Counters),
    /// Cause of the last reset, and the crash record if there is one (API-9)
    ResetCause(ResetCause),
}

pub fn run(ctx: &Context, command: Device) -> anyhow::Result<ExitCode> {
    match command {
        Device::List { tree } => {
            let entries = runtime()?.block_on(super::list(ctx))?;
            if tree {
                Output::stdout(ctx).emit(&Tree(portwright_core::device::tree(&entries)))?;
            } else {
                Output::stdout(ctx).emit(&List(&entries))?;
            }
            // the JSON says both: an empty array, `api_line`
            if ctx.format == Format::Text {
                if entries.is_empty() {
                    ctx.note("no Portwright connected");
                }
                for e in entries.iter().filter(|e| older_line(e)) {
                    ctx.note(older_line_note(e));
                }
            }
            Ok(ExitCode::Success)
        }
        Device::Info => {
            let selector = selector(ctx)?;
            let (entry, summary) = runtime()?.block_on(async {
                let dongle = super::open(ctx, selector.as_ref()).await?;
                let summary = dongle.device().summary().await?;
                let entry = dongle.entry().clone();
                dongle.close().await?;
                Ok::<_, portwright_core::Error>((entry, summary))
            })?;
            Output::stdout(ctx).emit(&Info::new(&entry, &summary))?;
            Ok(ExitCode::Success)
        }
        Device::Select { selector } => {
            let parsed: Selector = selector.parse()?;
            let entries = runtime()?.block_on(super::list(ctx))?;
            let entry = portwright_core::device::select(&entries, Some(&parsed))?;
            let pin = Selector::Serial(entry.serial.clone());
            let path = project_config::set_device_selector(&pin.to_string())?;
            Output::stdout(ctx).emit(&Selected { pin, path })?;
            Ok(ExitCode::Success)
        }
        Device::Label(cmd) => label::run(ctx, cmd),
        Device::Lock(cmd) => lock::run(ctx, cmd),
        Device::Log(cmd) => log::run(ctx, cmd),
        Device::Counters(cmd) => counters::run(ctx, cmd),
        Device::ResetCause(cmd) => reset_cause::run(ctx, cmd),
    }
}

/// `device select`: the selector written and the file it went to.
struct Selected {
    pin: Selector,
    path: PathBuf,
}

impl Render for Selected {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        writeln!(
            out,
            "pinned {} in {}",
            th.value(&self.pin),
            th.value(self.path.display())
        )
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({ "device": self.pin.to_string(), "path": self.path })
    }
}

/// The device selector from `--device` / `PORTWRIGHT_DEVICE` / `./portwright.toml`, parsed; `None` auto-selects the only
/// connected dongle.
pub(crate) fn selector(ctx: &Context) -> anyhow::Result<Option<Selector>> {
    Ok(ctx
        .device
        .as_deref()
        .map(str::parse::<Selector>)
        .transpose()?)
}

/// Opens the selected dongle, for the subcommands that need one call and then close it.
pub(crate) async fn open(ctx: &Context) -> anyhow::Result<Dongle> {
    let selector = selector(ctx)?;
    Ok(super::open(ctx, selector.as_ref()).await?)
}

/// The async runtime of one command: the WireWeaver client runs its event loop on it.
pub(crate) fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

fn entry_json(e: &DeviceEntry) -> serde_json::Value {
    let line = e.api_line().map(Line::as_str);
    serde_json::json!({
        "index": e.index,
        "serial": e.serial,
        "path": e.path,
        "api_version": e.api_version,
        "api_line": line,
        "board": e.board,
        "label": e.label,
    })
}

/// The dongle reports a `portwright_api` of an older wire line than this pw's (CLI-66): only `fw` commands reach it.
fn older_line(e: &DeviceEntry) -> bool {
    e.api_line() == Some(Line::Older)
}

/// The stderr line after `device list` for a dongle on an older line.
fn older_line_note(e: &DeviceEntry) -> String {
    format!(
        "{} runs portwright_api {}, an older wire line than this pw's: `{UPDATE_COMMAND}` brings it to this line",
        e.serial,
        e.api_version.as_deref().unwrap_or("?")
    )
}

/// The API column: an older line than this pw's in the warning colour.
fn api_cell<'a>(e: &'a DeviceEntry, th: &Theme) -> Painted<&'a str> {
    match e.api_version.as_deref() {
        Some(api) if older_line(e) => th.warn(api),
        Some(api) => th.value(api),
        None => th.warn("?"),
    }
}

/// The BOARD column: `-` for a firmware that names no board.
fn board_cell<'a>(e: &'a DeviceEntry, th: &Theme) -> Painted<&'a str> {
    match e.board.as_deref() {
        Some(board) => th.value(board),
        None => th.dim("-"),
    }
}

/// `device list`: a table in text (nothing at all when no dongle is connected), an array in json, a line per
/// dongle in jsonl.
struct List<'a>(&'a [DeviceEntry]);

impl Render for List<'_> {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let entries = self.0;
        if entries.is_empty() {
            return Ok(());
        }
        let path_w = entries
            .iter()
            .map(|e| e.path.len())
            .max()
            .unwrap_or(0)
            .max(4);
        let serial_w = entries
            .iter()
            .map(|e| e.serial.len())
            .max()
            .unwrap_or(0)
            .max(6);
        let board_w = entries
            .iter()
            .filter_map(|e| e.board.as_deref())
            .map(str::len)
            .max()
            .unwrap_or(0)
            .max(5);
        writeln!(
            out,
            "{:<5} {:<serial_w$} {:<path_w$} {:<7} {:<board_w$} {}",
            th.heading("INDEX"),
            th.heading("SERIAL"),
            th.heading("PATH"),
            th.heading("API"),
            th.heading("BOARD"),
            th.heading("LABEL")
        )?;
        for e in entries {
            let api = api_cell(e, th);
            let board = board_cell(e, th);
            // no trailing spaces: an empty label ends the line after the BOARD column
            if e.label.is_empty() {
                writeln!(
                    out,
                    "{:<5} {:<serial_w$} {:<path_w$} {api:<7} {board}",
                    th.dim(e.index),
                    th.value(&e.serial),
                    th.value(&e.path)
                )?;
            } else {
                writeln!(
                    out,
                    "{:<5} {:<serial_w$} {:<path_w$} {api:<7} {board:<board_w$} {}",
                    th.dim(e.index),
                    th.value(&e.serial),
                    th.value(&e.path),
                    th.key(&e.label)
                )?;
            }
        }
        Ok(())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::Value::Array(self.0.iter().map(entry_json).collect())
    }

    fn jsonl(&self) -> Vec<serde_json::Value> {
        self.0.iter().map(entry_json).collect()
    }
}

/// `device list --tree`: the dongles by bus, hub and port (CLI-36). Json nests the nodes, jsonl has a record per
/// dongle with the path of the hub it sits behind.
struct Tree(Vec<TreeNode>);

fn tree_json(node: &TreeNode) -> serde_json::Value {
    serde_json::json!({
        "path": node.path,
        "dongle": node.dongle.as_ref().map(entry_json),
        "children": node.children.iter().map(tree_json).collect::<Vec<_>>(),
    })
}

fn tree_records(nodes: &[TreeNode], hub: Option<&str>, out: &mut Vec<serde_json::Value>) {
    for node in nodes {
        if let Some(dongle) = &node.dongle {
            let mut record = entry_json(dongle);
            record["hub"] = serde_json::json!(hub);
            out.push(record);
        }
        tree_records(&node.children, Some(&node.path), out);
    }
}

fn tree_lines(
    out: &mut dyn Write,
    th: &Theme,
    nodes: &[TreeNode],
    prefix: &str,
    path_w: usize,
) -> io::Result<()> {
    for (i, node) in nodes.iter().enumerate() {
        let last = i + 1 == nodes.len();
        let branch = if last { "└─ " } else { "├─ " };
        let what = match &node.dongle {
            Some(e) => {
                let api = api_cell(e, th);
                format!("{}  {}  {api}", th.key(&e.label), th.value(&e.serial))
            }
            None if node.path.contains('-') => th.dim("hub").to_string(),
            None => th.dim("bus").to_string(),
        };
        let name = th.value(&node.path);
        writeln!(
            out,
            "{}{name:<path_w$}  {what}",
            th.dim(format!("{prefix}{branch}"))
        )?;
        let next = format!("{prefix}{}", if last { "   " } else { "│  " });
        tree_lines(out, th, &node.children, &next, path_w)?;
    }
    Ok(())
}

fn longest_path(nodes: &[TreeNode]) -> usize {
    nodes
        .iter()
        .map(|n| n.path.len().max(longest_path(&n.children)))
        .max()
        .unwrap_or(0)
}

impl Render for Tree {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let width = longest_path(&self.0);
        tree_lines(out, th, &self.0, "", width)
    }

    fn json(&self) -> serde_json::Value {
        serde_json::Value::Array(self.0.iter().map(tree_json).collect())
    }

    fn jsonl(&self) -> Vec<serde_json::Value> {
        let mut out = Vec::new();
        tree_records(&self.0, None, &mut out);
        out
    }
}

/// Shared by `pw info` and `pw device info`: the device contract in one read (firmware, board/variant, uid,
/// label, last reset; CLI-7).
pub(crate) struct Info {
    path: String,
    serial: String,
    api_version: Option<String>,
    variant: String,
    board: Option<String>,
    firmware: Option<String>,
    firmware_variant: Option<FirmwareVariant>,
    uid: Option<String>,
    label: Option<String>,
    last_reset: Option<String>,
}

impl Info {
    pub(crate) fn new(entry: &DeviceEntry, s: &DeviceSummary) -> Self {
        Info {
            path: entry.path.clone(),
            serial: entry.serial.clone(),
            api_version: entry.api_version.clone(),
            variant: format!("{:?}", s.variant),
            board: s
                .board
                .as_ref()
                .map(|b| format!("{} rev {}", b.name.as_str(), b.revision.as_str())),
            firmware: s.firmware.as_ref().map(|f| {
                let v = &f.version;
                format!("{} {}.{}.{}", f.name.as_str(), v.major, v.minor, v.patch)
            }),
            firmware_variant: s.firmware_variant,
            uid: s.uid.as_ref().map(ToString::to_string),
            label: s.label.as_ref().map(ToString::to_string),
            last_reset: s.last_reset.as_ref().map(|r| format!("{:?}", r.cause)),
        }
    }
}

impl Render for Info {
    fn text(&self, out: &mut dyn Write, th: &Theme) -> io::Result<()> {
        let row = |out: &mut dyn Write, key: &str, value: Option<&str>| match value {
            // an empty value ends the line after the key: no trailing spaces
            Some("") => writeln!(out, "{}", th.key(key)),
            Some(v) => writeln!(out, "{:<12}{}", th.key(key), th.value(v)),
            None => writeln!(
                out,
                "{:<12}{}",
                th.key(key),
                th.dim("(not in this firmware)")
            ),
        };
        row(out, "path", Some(&self.path))?;
        row(out, "serial", Some(&self.serial))?;
        row(out, "variant", Some(&self.variant))?;
        row(out, "board", self.board.as_deref())?;
        let firmware = match (&self.firmware, self.firmware_variant) {
            (Some(firmware), Some(variant)) => Some(format!("{firmware} {variant}")),
            (firmware, _) => firmware.clone(),
        };
        row(out, "firmware", firmware.as_deref())?;
        writeln!(
            out,
            "{:<12}{}",
            th.key("api"),
            th.value(self.api_version.as_deref().unwrap_or("?"))
        )?;
        row(out, "uid", self.uid.as_deref())?;
        row(out, "label", self.label.as_deref())?;
        row(out, "last reset", self.last_reset.as_deref())
    }

    fn json(&self) -> serde_json::Value {
        serde_json::json!({
            "path": self.path,
            "serial": self.serial,
            "variant": self.variant,
            "board": self.board,
            "firmware": self.firmware,
            "firmware_variant": self.firmware_variant.map(FirmwareVariant::name),
            "api_version": self.api_version,
            "uid": self.uid,
            "label": self.label,
            "last_reset_cause": self.last_reset,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::output::render;
    use portwright_core::mock::{MockDevice, MockDeviceExt as _};

    #[test]
    fn info_from_the_mock() {
        let mock = MockDevice::start("cli/device_info");
        let rt = runtime().unwrap();
        let (entry, summary) = rt.block_on(async {
            let dongle = mock.open().await.unwrap();
            dongle.device().set_label("bench").await.unwrap();
            (
                dongle.entry().clone(),
                dongle.device().summary().await.unwrap(),
            )
        });
        let info = Info::new(&entry, &summary);
        insta::assert_snapshot!(render(Format::Text, &info));
        insta::assert_snapshot!(render(Format::Json, &info));
    }

    #[test]
    fn list_shows_the_board() {
        let mock = MockDevice::start("cli/device_list_board");
        let mut entry = runtime().unwrap().block_on(mock.bench_entry());
        let list = render(Format::Text, &List(std::slice::from_ref(&entry)));
        assert!(list.lines().nth(1).unwrap().ends_with(" b153b"), "{list}");
        assert_eq!(entry_json(&entry)["board"], "b153b");
        entry.board = None;
        let list = render(Format::Text, &List(std::slice::from_ref(&entry)));
        assert!(list.lines().nth(1).unwrap().ends_with(" -"), "{list}");
    }

    #[test]
    fn empty_list_prints_nothing_on_stdout() {
        assert_eq!(render(Format::Text, &List(&[])), "");
        assert_eq!(render(Format::Json, &List(&[])), "[]\n");
        assert_eq!(render(Format::Jsonl, &List(&[])), "");
    }
}
