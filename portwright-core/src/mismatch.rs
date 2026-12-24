//! Why a dongle's firmware and this host cannot talk to each other, found while they connect: which side is older,
//! and what to update.
//!
//! [Mismatch::text] words it for the program that the person runs ([HostProgram]); `Display` is the text for a program
//! on this library.

use std::fmt;

use wire_weaver::ww_version::WireVersion;

use crate::error::version_triplet;
use crate::release::{FIRST_FLASH_COMMAND, UPDATE_COMMAND};

/// The program that connected, as its messages name it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostProgram {
    /// The `pw` command line tool.
    Pw,
    /// The Python package `portwright`.
    PythonPackage,
    /// A program built with this library.
    Library,
}

impl HostProgram {
    fn name(self) -> &'static str {
        match self {
            HostProgram::Pw => "this pw",
            HostProgram::PythonPackage => "this portwright package",
            HostProgram::Library => "this program",
        }
    }

    fn update(self) -> &'static str {
        match self {
            HostProgram::Pw => "update pw",
            HostProgram::PythonPackage => "update the Python package portwright",
            HostProgram::Library => "update the program",
        }
    }
}

/// What the firmware and this host do not share.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Mismatch {
    /// The firmware's `portwright_api` is on another wire line. The dynamic client still reaches it, so a firmware
    /// update works ([crate::any_line]).
    WireLine(WireLine),
    /// The two speak other versions of WireWeaver's own protocol. No client of this host reaches the firmware, so
    /// only the ROM bootloader can update it ([crate::first_flash]).
    Protocol(ProtocolVersions),
    /// The firmware answered in a format this host cannot read, so neither side is known to be older.
    Unreadable {
        /// The link message kind of the answer.
        kind: u8,
        /// Its length in bytes.
        len: usize,
    },
    /// The device serves another API than `portwright_api`: it is no Portwright.
    OtherApi {
        /// The crate name of its API.
        name: String,
    },
}

/// The `portwright_api` of a firmware on another wire line than this host's (WireWeaver EVO-25).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WireLine {
    /// The firmware's `portwright_api` version, e.g. `0.9.0`.
    pub device_version: String,
    /// The firmware's wire version; `None` from a firmware built before wire versions, as old as an older line.
    pub device_wire: Option<WireVersion>,
    /// This host's wire version, [portwright_api::PORTWRIGHT_API_WIRE_VERSION].
    pub host_wire: WireVersion,
}

impl WireLine {
    /// The firmware is on an older line than this host: a firmware update brings it to this host's line.
    pub fn is_older(&self) -> bool {
        self.device_wire
            .is_none_or(|w| w.line.0 < self.host_wire.line.0)
    }
}

/// The versions of WireWeaver's own protocol on the two sides.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProtocolVersions {
    /// The firmware's, e.g. `link generation 1`.
    pub device: String,
    /// This host's, in the same form.
    pub host: String,
    /// The firmware is the older side.
    pub is_older: bool,
}

impl Mismatch {
    /// From the client's error of a refused connect; any other error comes back as it is.
    pub(crate) fn from_client(
        e: wire_weaver_client::Error,
    ) -> Result<Mismatch, wire_weaver_client::Error> {
        use wire_weaver_client::Error as E;
        Ok(match e {
            E::IncompatibleDeviceProtocol {
                device,
                device_wire,
                host,
                host_wire,
                ..
            } => {
                if device.crate_id == host.crate_id {
                    Mismatch::WireLine(WireLine {
                        device_version: version_triplet(&device.version),
                        device_wire,
                        host_wire,
                    })
                } else {
                    Mismatch::OtherApi {
                        name: device.crate_id.to_string(),
                    }
                }
            }
            E::IncompatibleGeneration {
                layer,
                device,
                host,
            } => Mismatch::Protocol(ProtocolVersions {
                device: format!("{layer} generation {device}"),
                host: format!("{layer} generation {host}"),
                is_older: device < host,
            }),
            // only a firmware from before the hello is refused by its link version
            E::IncompatibleLinkVersion { device, host } => Mismatch::Protocol(ProtocolVersions {
                device: format!("link {device}"),
                host: format!("link {host}"),
                is_older: true,
            }),
            E::UnknownPeerFormat { kind, bytes } => Mismatch::Unreadable {
                kind,
                len: bytes.len(),
            },
            e => return Err(e),
        })
    }

    /// Which side is older and what to update, for the person who runs `program`.
    pub fn text(&self, program: HostProgram) -> String {
        let (name, update) = (program.name(), program.update());
        match self {
            Mismatch::WireLine(line) => {
                let wire = line
                    .device_wire
                    .map_or_else(|| "no wire version".to_owned(), |w| format!("wire {w}"));
                let (age, fix) = if line.is_older() {
                    let fix = format!("update it with `{UPDATE_COMMAND}`, which works on any line");
                    ("an older", fix)
                } else {
                    ("a newer", update.to_owned())
                };
                format!(
                    "the dongle's firmware speaks portwright_api {} ({wire}), {age} line than {name} (wire {}): {fix}",
                    line.device_version, line.host_wire
                )
            }
            Mismatch::Protocol(v) if v.is_older => format!(
                "the dongle's firmware is too old for {name}: it speaks {}, {name} {}. {}",
                v.device,
                v.host,
                by_boot_button()
            ),
            Mismatch::Protocol(v) => format!(
                "the dongle's firmware is newer than {name}: it speaks {}, {name} {}: {update}",
                v.device, v.host
            ),
            Mismatch::Unreadable { kind, len } => format!(
                "{name} cannot read the dongle's answer (message kind {kind}, {len} bytes), so it cannot tell which side is older: {update} first. If the newest one cannot read it either, the firmware is the older side. {}",
                by_boot_button()
            ),
            Mismatch::OtherApi { name: api } => {
                format!("the device is not a Portwright: it speaks {api}, not portwright_api")
            }
        }
    }
}

/// The way to a firmware no client can talk to. The bootloader cannot tell the board's revision, so the text does.
fn by_boot_button() -> String {
    format!(
        "Update a revision B board from its bootloader: hold the button while you connect it, and run `{FIRST_FLASH_COMMAND}`. A revision A board stays on release v0.38.0"
    )
}

impl fmt::Display for Mismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(HostProgram::Library))
    }
}
