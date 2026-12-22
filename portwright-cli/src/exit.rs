use portwright_core::release::UPDATE_COMMAND;

/// The exit status of `portwright`: a public contract, documented in `design/cli/index.md` ("Exit codes") and
/// `docs/basic/output_and_exit_codes.md`. Never renumber one; a new category takes the next free number.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExitCode {
    /// The canonical ExitCode for successful termination on this platform.
    Success,
    /// The canonical ExitCode for successful termination on this platform.
    Failure,
    /// Wrong or invalid argument or argument vector.
    BadArgs,
    /// No Device could be found.
    NoDevice,
    /// The Device reported/raised an error.
    DeviceError,
    /// Operation timed out.
    Timeout,
    /// Another job holds the dongle (CORE-8).
    Locked,
    /// The exit code of a command `pw` ran for the user (`power measure -- CMD`), passed through as it is.
    Command(u8),
}

impl ExitCode {
    pub const BAD_ARGS: u8 = 2;
    pub const NO_DEVICE: u8 = 3;
    pub const DEVICE_ERROR: u8 = 4;
    pub const TIMEOUT: u8 = 5;
    pub const LOCKED: u8 = 6;

    /// The number the process exits with.
    pub const fn code(self) -> u8 {
        match self {
            ExitCode::Success => 0,
            ExitCode::Failure => 1,
            ExitCode::BadArgs => Self::BAD_ARGS,
            ExitCode::NoDevice => Self::NO_DEVICE,
            ExitCode::DeviceError => Self::DEVICE_ERROR,
            ExitCode::Timeout => Self::TIMEOUT,
            ExitCode::Locked => Self::LOCKED,
            ExitCode::Command(code) => code,
        }
    }

    /// Every category in number order: the book's exit code table is written from this list.
    pub const ALL: [ExitCode; 7] = [
        ExitCode::Success,
        ExitCode::Failure,
        ExitCode::BadArgs,
        ExitCode::NoDevice,
        ExitCode::DeviceError,
        ExitCode::Timeout,
        ExitCode::Locked,
    ];

    /// What the category means, for the book's exit code table.
    pub const fn meaning(self) -> &'static str {
        match self {
            ExitCode::Success => "The command did what was asked.",
            ExitCode::Failure => {
                "No more specific category applies: the link to the dongle broke, a file could not be read, or the command ran but the result is not what was asked (VBUS tripped instead of turning on, a memory test found a mismatch)."
            }
            ExitCode::BadArgs => {
                "The command line is wrong: an unknown command or option, a missing or invalid value."
            }
            ExitCode::NoDevice => {
                "No dongle matched the selector, or the selector matched more than one dongle."
            }
            ExitCode::DeviceError => {
                "The dongle answered with an error, its firmware does not implement the item asked for, or it speaks an API this version of `pw` cannot talk to."
            }
            ExitCode::Timeout => {
                "The dongle did not answer in time, or what a command waits for (`usb cycle --wait`) did not happen in time."
            }
            ExitCode::Locked => {
                "Another job holds the dongle (`device lock`) and did not let go within `--lock-wait`; the message names the holder."
            }
            ExitCode::Command(_) => "The exit code of the command `power measure` ran, as it is.",
        }
    }

    /// The stable name of the category, as `--format json` errors carry it (`"exit": "no_device"`).
    pub const fn name(self) -> &'static str {
        match self {
            ExitCode::Success => "success",
            ExitCode::Failure => "failure",
            ExitCode::BadArgs => "bad_args",
            ExitCode::NoDevice => "no_device",
            ExitCode::DeviceError => "device_error",
            ExitCode::Timeout => "timeout",
            ExitCode::Locked => "locked",
            ExitCode::Command(_) => "command",
        }
    }
}

impl From<&ExitCode> for std::process::ExitCode {
    fn from(value: &ExitCode) -> Self {
        std::process::ExitCode::from(value.code())
    }
}

impl From<ExitCode> for std::process::ExitCode {
    fn from(value: ExitCode) -> Self {
        std::process::ExitCode::from(&value)
    }
}

impl From<&anyhow::Error> for ExitCode {
    fn from(value: &anyhow::Error) -> Self {
        match value.downcast_ref::<portwright_core::Error>() {
            Some(portwright_core::Error::NoDevice(_)) => ExitCode::NoDevice,
            // the device answered, but not with what was asked: its error, an item its firmware lacks, an API
            // this CLI can't talk to
            Some(
                portwright_core::Error::Device { .. }
                | portwright_core::Error::Unimplemented { .. }
                | portwright_core::Error::Incompatible(_)
                | portwright_core::Error::WireLine(_),
            ) => ExitCode::DeviceError,
            Some(
                portwright_core::Error::Timeout(_)
                | portwright_core::Error::BootButtonUnread { .. },
            ) => ExitCode::Timeout,
            Some(portwright_core::Error::Locked { .. }) => ExitCode::Locked,
            _ => ExitCode::Failure,
        }
    }
}

/// A firmware on another wire line of `portwright_api` (CLI-66): what fixes it, from this CLI's side.
fn wire_line(line: &portwright_core::error::WireLine) -> String {
    let wire = line
        .device_wire
        .map_or_else(|| "no wire version".to_owned(), |w| format!("wire {w}"));
    let device = format!("portwright_api {} ({wire})", line.device_version);
    if line.is_older() {
        format!(
            "the dongle's firmware speaks {device}, an older line than this pw (wire {}): update it with `{UPDATE_COMMAND}`, which works on any line",
            line.host_wire
        )
    } else {
        format!(
            "the dongle's firmware speaks {device}, a newer line than this pw (wire {}): update pw",
            line.host_wire
        )
    }
}

/// The line `portwright: error:` prints for `err`: the error with its causes, and for an item the firmware doesn't
/// implement yet (`Unimplemented`, exit code 4) a plain "firmware does not support this yet" instead of the API item.
pub fn message(err: &anyhow::Error) -> String {
    match err.downcast_ref::<portwright_core::Error>() {
        Some(portwright_core::Error::WireLine(line)) => wire_line(line),
        Some(portwright_core::Error::Unimplemented { item }) => {
            let hint = portwright_core::error::build_hint(item);
            if hint.is_empty() {
                format!(
                    "the device's firmware does not support this yet ({item} is not implemented); update the firmware (`{UPDATE_COMMAND}`) once a release has it"
                )
            } else {
                // a release has it already, behind a cargo feature: a firmware update alone doesn't bring it
                format!(
                    "the device's firmware does not support this ({item} is not implemented){hint}"
                )
            }
        }
        Some(portwright_core::Error::Locked { waited, .. }) if waited.is_zero() => {
            format!("{err:#}; wait for it with --lock-wait DURATION (e.g. --lock-wait 10m)")
        }
        Some(portwright_core::Error::BootButtonUnread { .. }) => format!(
            "{err:#}; nothing is written again by itself: unplug the board, plug it in and run `pw fw boot-button`, which reads the option first"
        ),
        // a cycle of a port that is off: the firmware's wording names its state, not what to do
        Some(portwright_core::Error::Device { item, error })
            if item == "Plug::vbus_cycle"
                && error.typed::<portwright_core::api::PowerError>()
                    == Some(&portwright_core::api::PowerError::ForceOff) =>
        {
            "plug VBUS is off, so there is nothing to cycle: switch it on first with `pw power on`"
                .to_owned()
        }
        Some(e) if e.is_vio_off() => {
            "VIO is off, so the SBU lines have no supply: set it to the target's level first, e.g. `pw vio set 3.3`"
                .to_owned()
        }
        _ => format!("{err:#}"),
    }
}

/// The error is a write to a closed pipe, `pw ... | head`.
pub fn is_broken_pipe(err: &anyhow::Error) -> bool {
    err.chain()
        .filter_map(|e| e.downcast_ref::<std::io::Error>())
        .any(|e| e.kind() == std::io::ErrorKind::BrokenPipe)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers and names are what scripts branch on: this test is the contract, change it only with a CHANGELOG
    /// entry.
    #[test]
    fn codes_and_names_are_stable() {
        let all = [
            (ExitCode::Success, 0, "success"),
            (ExitCode::Failure, 1, "failure"),
            (ExitCode::BadArgs, 2, "bad_args"),
            (ExitCode::NoDevice, 3, "no_device"),
            (ExitCode::DeviceError, 4, "device_error"),
            (ExitCode::Timeout, 5, "timeout"),
            (ExitCode::Locked, 6, "locked"),
        ];
        for (code, n, name) in all {
            assert_eq!((code.code(), code.name()), (n, name));
        }
    }

    #[test]
    fn unimplemented_is_said_plainly_with_the_device_error_code() {
        let err = anyhow::Error::new(portwright_core::Error::Unimplemented {
            item: "Sbu::release".into(),
        });
        assert!(message(&err).starts_with("the device's firmware does not support this yet"));
        assert!(message(&err).contains("Sbu::release"));
        assert!(matches!(ExitCode::from(&err), ExitCode::DeviceError));
        assert_eq!(message(&anyhow::anyhow!("other")), "other");
    }

    #[test]
    fn lean_build_items_name_their_feature() {
        let adc = anyhow::Error::new(portwright_core::Error::Unimplemented {
            item: "Adc::capabilities".into(),
        });
        assert!(message(&adc).contains("`adc-api`"), "{}", message(&adc));
        let debug = anyhow::Error::new(portwright_core::Error::Unimplemented {
            item: "Bringup::pins".into(),
        });
        assert!(message(&debug).contains("`debug-api`"));
        // a feature left out of the build: an update to the next release doesn't bring it
        for err in [&adc, &debug] {
            assert!(!message(err).contains("fw update"), "{}", message(err));
        }
        assert!(portwright_core::error::build_hint("Sbu::release").is_empty());
    }

    #[test]
    fn another_wire_line_says_what_to_update() {
        use portwright_core::error::WireLine;
        use wire_weaver::ww_version::WireVersion;
        let line = |device_wire| {
            anyhow::Error::new(portwright_core::Error::WireLine(WireLine {
                device_version: "0.9.0".into(),
                device_wire,
                host_wire: WireVersion::new(3, 0),
            }))
        };
        let older = line(Some(WireVersion::new(2, 2)));
        assert_eq!(ExitCode::from(&older), ExitCode::DeviceError);
        assert_eq!(
            message(&older),
            format!(
                "the dongle's firmware speaks portwright_api 0.9.0 (wire w2.2), an older line than this pw (wire w3.0): update it with `{UPDATE_COMMAND}`, which works on any line"
            )
        );
        assert!(message(&line(None)).contains("(no wire version), an older line"));
        let newer = line(Some(WireVersion::new(4, 0)));
        assert!(
            message(&newer).ends_with("a newer line than this pw (wire w3.0): update pw"),
            "{}",
            message(&newer)
        );
    }

    #[test]
    fn broken_pipe_is_found_under_context() {
        let io = std::io::Error::from(std::io::ErrorKind::BrokenPipe);
        let err = anyhow::Error::new(io).context("writing the table");
        assert!(is_broken_pipe(&err));
        assert!(!is_broken_pipe(&anyhow::anyhow!("other")));
    }
}
