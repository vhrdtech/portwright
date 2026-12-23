//! Command-line interface, global settings and built-in command tree.
//!
//! Every node supports `--help`, unknown top-level subcommands are captured for external
//! plugin dispatch (`portwright my-command` → `portwright-my-command` on `PATH`).

use std::ffi::OsString;

use crate::completion;
use crate::host::Host;
use crate::theme;
use clap::{Args, CommandFactory, FromArgMatches, Parser, Subcommand, ValueEnum};
use clap_complete::engine::ArgValueCandidates;

/// `--version`: `0.20.20 (a1b2c3d-dirty, commit 21 Oct 2026 18:20 UTC)`, stamped by `build.rs`.
pub const VERSION: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " (",
    env!("PORTWRIGHT_GIT"),
    ", commit ",
    env!("PORTWRIGHT_COMMIT_TIME"),
    ")"
);

/// Command-line interface for the Portwright USB-C dongle.
#[derive(Debug, Parser)]
#[command(
    name = "portwright",
    bin_name = "portwright",
    version = VERSION,
    about = "Interact with a Portwright USB-dongle",
    subcommand_required = true,
    arg_required_else_help = true,
    allow_external_subcommands = true
)]
pub struct Cli {
    #[command(flatten)]
    pub globals: GlobalSettings,

    #[command(subcommand)]
    pub command: Command,

    /// Which global settings were given on the command line itself (not from an environment variable or a
    /// default): the config layering (CLI-9) treats those as its top layer.
    #[arg(skip)]
    pub explicit: Explicit,
}

/// The global settings that came from the command line itself.
#[derive(Debug, Default, Clone, Copy)]
pub struct Explicit {
    pub device: bool,
    pub format: bool,
    pub color: bool,
}

impl Cli {
    /// Apply the CLI color theme before and parse arguments.
    ///
    /// Parses `args` (the program name first). Help for plugins on PATH is added for the process's own host only.
    ///
    /// As we want to downgrade the color theme depending on the terminal's capabilities,
    /// we manually apply the style rather than using `#[command(styles = ...)]` which
    /// requires a `const` and is applied "statically".
    pub fn try_parse_styled_from(args: &[OsString], host: &Host) -> Result<Self, clap::Error> {
        let mut command = Self::command();
        if host.reads_config && asks_for_help(args.iter().skip(1).cloned()) {
            let plugins = crate::commands::external::help_section(
                &std::env::var_os("PATH").unwrap_or_default(),
            );
            if !plugins.is_empty() {
                command = command.after_help(plugins);
            }
        }
        let matches = command
            .styles(theme::select_style())
            .color(theme::choice_from_args(
                args.iter().map(|a| a.to_string_lossy().into_owned()),
            ))
            .try_get_matches_from(args)?;
        let mut cli = Self::from_arg_matches(&matches)?;
        cli.explicit = Explicit::from_matches(&matches);
        Ok(cli)
    }
}

impl Explicit {
    pub fn from_matches(matches: &clap::ArgMatches) -> Self {
        let given =
            |id: &str| matches.value_source(id) == Some(clap::parser::ValueSource::CommandLine);
        Self {
            device: given("device"),
            format: given("format"),
            color: given("color"),
        }
    }
}

/// `portwright help`, `portwright -h`, `portwright --help`: the cases where the plugin list is worth a scan of `PATH`.
fn asks_for_help(args: impl Iterator<Item = OsString>) -> bool {
    args.take_while(|a| a != "--")
        .any(|a| a == "help" || a == "-h" || a == "--help")
}

/// Settings accepted at every level of the command tree.
#[derive(Debug, Args)]
pub struct GlobalSettings {
    /// Select the target dongle (serial number, index, USB path or label)
    #[arg(
        short,
        long,
        global = true,
        env = "PORTWRIGHT_DEVICE",
        value_name = "SELECTOR",
        add = ArgValueCandidates::new(completion::devices)
    )]
    pub device: Option<String>,

    /// Output format
    #[arg(
        short,
        long,
        global = true,
        env = "PORTWRIGHT_OUTPUT",
        value_enum,
        default_value_t = Format::Text
    )]
    pub format: Format,

    /// When to colourise output
    #[arg(long, global = true, value_enum, default_value_t = ColorMode::Auto, value_name = "WHEN")]
    pub color: ColorMode,

    /// Wait up to DURATION for a dongle another job holds (`device lock`) instead of failing at once
    #[arg(
        long,
        global = true,
        env = "PORTWRIGHT_LOCK_WAIT",
        value_name = "DURATION",
        default_value = "0s",
        value_parser = humantime::parse_duration
    )]
    pub lock_wait: std::time::Duration,

    /// Increase diagnostic detail on stderr (repeatable)
    #[arg(short, long, global = true, action = clap::ArgAction::Count)]
    pub verbosity: u8,

    /// Suppress non-essential stderr output
    #[arg(short, long, global = true, conflicts_with = "verbosity")]
    pub quiet: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Format {
    /// Human-readable, aligned, colourised on a TTY
    Text,
    /// One JSON value
    Json,
    /// Newline-delimited JSON (e.g. for streaming commands)
    Jsonl,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum ColorMode {
    /// Colourise only when stderr/stdout is a TTY that supports it
    Auto,
    /// Always emit colour escape sequences
    Always,
    /// Never emit colour escape sequences
    Never,
}

/// Top-level command tree.
#[derive(Debug, Subcommand)]
pub enum Command {
    /// Provides general information about the available dongles and the environment
    Info,

    /// Enumerate and inspect dongles
    #[command(subcommand)]
    Device(crate::commands::device::Device),

    /// Run one command on every dongle whose label matches, in parallel: `each 'bench-*' -- led blink`
    #[command(display_order = 5)]
    Each(crate::commands::each::Each),

    /// USB data to the device under test (plug data switch)
    #[command(subcommand)]
    Usb(crate::commands::usb::Usb),

    /// Plug VBUS, the power meter and the header's switched VBUS and relay
    #[command(subcommand, display_order = 10)]
    Power(crate::commands::power::Power),

    /// USB PD source on the plug: offer 5 V to the DUT and show the contract
    #[command(subcommand, display_order = 10)]
    Pd(crate::commands::pd::Pd),

    /// Header J701: switched VBUS and the relay
    #[command(subcommand, display_order = 11)]
    Header(crate::commands::header::Header),

    /// The USB hub: its state and a manual recovery
    #[command(subcommand, display_order = 12)]
    Hub(crate::commands::hub::Hub),

    /// The push button and the slide switch: their state, and each edge as it happens
    #[command(subcommand, display_order = 13)]
    Input(crate::commands::input::Input),

    /// Read and drive general-purpose I/O pins
    #[command(subcommand)]
    Gpio(crate::commands::gpio::Gpio),

    /// Scan an I2C bus, read and write devices: the plug SBU lines or the header
    #[command(subcommand)]
    I2c(crate::commands::i2c::I2c),

    /// Read the analog channels by name: VBUS, current, supply, temperature, header pins
    #[command(subcommand)]
    Adc(crate::commands::adc::Adc),

    /// The plug SBU lines: who owns them (SWD, UART, ...), V_SBU, pull-ups, and the release to Hi-Z
    #[command(subcommand)]
    Sbu(crate::commands::sbu::Sbu),

    /// VIO, the signal level of the plug SBU lines and header H1..H3: show it, set it (1.2 to 3.3 V)
    #[command(subcommand)]
    Vio(crate::commands::vio::Vio),

    /// SWD for a debugger, on the plug SBU lines or header J701: port, orientation, link check, release
    #[command(subcommand)]
    Swd(crate::commands::swd::Swd),

    /// The power and status LEDs: mode, brightness, and a blink to find this dongle
    #[command(subcommand)]
    Led(crate::commands::led::Led),

    /// Serial ports: a terminal on the plug (SBU) or header UART, the SBU monitor, break, line settings
    #[command(subcommand)]
    Uart(crate::commands::uart::Uart),

    /// CAN and CAN FD on the plug (SBU) or the header: open a port, print and send frames in candump format
    #[command(subcommand)]
    Can(crate::commands::can::Can),

    /// The console and the meter on one time axis: record a trace, see the current of each console line
    #[command(subcommand)]
    Trace(crate::commands::trace::TraceCmd),

    /// Device settings kept in flash: plug VBUS at boot, button action, meter window/deadband, plug UART defaults
    #[command(subcommand, display_order = 65)]
    Settings(crate::commands::settings::Settings),

    /// Bring-up and production test: MCU pins by net name, boot pins, hub SMBus, UCPD, peripheral registers
    #[command(subcommand, display_order = 60)]
    Debug(crate::commands::debug::Debug),

    /// Firmware version, and update over USB without a debug probe
    #[command(subcommand, display_order = 66)]
    Fw(crate::commands::fw::Fw),

    /// Manage the Linux udev rules granting access to a dongle
    #[command(subcommand, display_order = 70)]
    Udev(crate::commands::udev::Udev),

    /// Generate a default config, and inspect/evaluate the effective one
    #[command(subcommand, display_order = 80)]
    Config(crate::commands::config::Config),

    /// Shell completions with live values (device serials, ELF files): print the script or `--install` it
    #[command(display_order = 90)]
    Completions(crate::commands::completions::Completions),

    /// External plugin: `portwright my-command ...` runs `portwright-my-command ...` from PATH
    #[command(external_subcommand)]
    External(Vec<OsString>),
}
