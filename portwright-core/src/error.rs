//! Typed error categories for the core library.
//!
//! Users like the CLI tools, mapping these variants onto stable exit codes (see `portwright-cli/src/exit.rs`),
//! so scripts can branch on the failure category.

use std::any::Any;
use std::fmt;

pub use portwright_api_host::DeviceErrorKind;
use portwright_api_host::texts::{self, common_text};
use wire_weaver::ww_api::ww_error::{
    CommonErrorOwned, DetailOwned, RawCommonErrorOwned, RawDetailOwned,
};
use wire_weaver_client::CallError;
use wire_weaver_client::CommonReply;

use crate::mismatch::Mismatch;

/// Convenience alias
pub type Result<T> = std::result::Result<T, Error>;

/// Failure categories reported by the core library.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// No dongle matched the selector, or the selection was ambiguous.
    #[error("no matching device: {0}")]
    NoDevice(String),

    /// The dongle answered with an error of the item (`Refused`, `InUse`, `OverVoltage`, ...).
    #[error("{item}: {error}")]
    Device {
        /// API item, e.g. `Plug::vbus_mode`.
        item: String,
        error: DeviceError,
    },

    /// The dongle's firmware doesn't implement the item (yet): it answered `Unimplemented`, or its API doesn't have
    /// it.
    #[error(
        "{item} is not implemented by the device's firmware{}",
        build_hint(item)
    )]
    Unimplemented { item: String },

    /// An operation did not complete in time.
    #[error("timed out: {0}")]
    Timeout(String),

    /// The firmware connects, and lacks or changed what was asked for.
    #[error("incompatible firmware: {0}")]
    Incompatible(String),

    /// The firmware and this host cannot talk to each other: connecting was refused. [Mismatch] says which side is
    /// older and what to update.
    #[error("{0}")]
    Mismatch(Mismatch),

    /// The link to the dongle failed: USB, disconnect, protocol.
    #[error("link to the device failed: {0}")]
    Link(String),

    /// Another job holds the dongle (CORE-8): see [crate::lock].
    #[error("dongle {serial} is locked{}{}", .holder.as_ref().map(|h| format!(" by {h}")).unwrap_or_else(|| " by running commands".to_owned()), waited_note(.waited))]
    Locked {
        /// The key the dongle is locked under: its serial number.
        serial: String,
        /// The job holding it; `None` when only commands that share it do, or the record is unreadable.
        holder: Option<crate::lock::Holder>,
        /// How long this request waited before it gave up.
        waited: std::time::Duration,
    },

    /// The option bytes of the boot button were written, and what the chip made of it could not be read back
    /// ([crate::first_flash]). The write is never repeated; the next run reads them before anything else.
    #[error("{serial}: the boot button's option was written but not read back: {reason}")]
    BootButtonUnread { serial: String, reason: String },

    /// The firmware's ELF wasn't found or couldn't be read, to decode what the device recorded.
    #[error("firmware ELF: {0}")]
    Elf(String),

    /// Reading the input or writing the output of a console failed (a closed pipe).
    #[error("{0}")]
    Io(#[from] std::io::Error),

    /// The latest firmware release could not be found, fetched or trusted (CLI-60).
    #[error("firmware release")]
    Release(#[from] crate::release::ReleaseError),
}

/// `major.minor.patch` of a crate version from link setup.
pub(crate) fn version_triplet(v: &wire_weaver::ww_version::VersionOwned) -> String {
    format!("{}.{}.{}", v.major.0, v.minor.0, v.patch.0)
}

fn waited_note(waited: &std::time::Duration) -> String {
    if waited.is_zero() {
        String::new()
    } else {
        format!(" (waited {})", crate::lock::elapsed(*waited))
    }
}

/// An error the dongle answered with: its category and the typed error of the API.
pub struct DeviceError {
    /// The category: the `CommonError` the device answered with, or `Specific` for the item's own error.
    pub kind: DeviceErrorKind,
    message: String,
    /// The error the device answered with: the item's own error type (`PowerError`, `ww_i2c::I2cError`, ...) or
    /// `CommonErrorOwned`.
    typed: Box<dyn Any + Send + Sync>,
}

impl DeviceError {
    /// The item's own error type, e.g. `err.typed::<portwright_api::PowerError>()` for `OverVoltage { measured }`.
    pub fn typed<E: 'static>(&self) -> Option<&E> {
        self.typed.downcast_ref()
    }

    /// The same error with `note` at the end of its text.
    pub(crate) fn with_note(mut self, note: &str) -> Self {
        self.message.push_str(note);
        self
    }
}

impl fmt::Display for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl fmt::Debug for DeviceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceError")
            .field("kind", &self.kind)
            .field("message", &self.message)
            .finish()
    }
}

/// What a lean firmware build leaves out (FW-78): the `debug` level is a feature off in the default build, and a
/// build can leave out the `adc` group too, so their items answer `Unimplemented` on a firmware that is up to date. `can[]`
/// is in the lab firmware only ([crate::variant]).
/// Empty for any other item.
pub fn build_hint(item: &str) -> &'static str {
    if item.starts_with("Adc::") {
        " (this firmware is built without the ADC channels; the default build has them, feature `adc-api`)"
    } else if item.starts_with("Can::") {
        " (the standard firmware has no CAN; `pw fw update --variant lab` switches to the lab firmware)"
    } else if item.starts_with("Bringup::") {
        " (the debug level is left out of the default firmware build; it needs a build with the feature `debug-api`)"
    } else {
        ""
    }
}

impl Error {
    /// The firmware has no implementation of the item.
    pub fn is_unimplemented(&self) -> bool {
        matches!(self, Error::Unimplemented { .. })
    }

    /// A plain-language note for a `CommonError::Fault` from the settings store (API-19): the firmware's `code`
    /// says why the write (or `settings.reset`) didn't stick. `None` for any other error, or a code this host
    /// doesn't know the meaning of (still shown via the error's own `Display`, "Hardware fault {code:#x}").
    pub fn fault_note(&self) -> Option<&'static str> {
        let Error::Device { error, .. } = self else {
            return None;
        };
        let CommonErrorOwned::Fault { code } = error.typed::<RawCommonErrorOwned>()? else {
            return None;
        };
        Some(match *code {
            1 => "the flash write failed; the value was not saved",
            2 => {
                "a newer firmware's settings record is stored in flash; `settings reset` overwrites it"
            }
            3 => "the settings record is too big for the flash store",
            _ => return None,
        })
    }

    /// The device refused because VIO, the supply of the plug's SBU lines, is off: it is off after boot unless
    /// the setting `vio_at_boot` gives a level, and `vio.level` switches it on. False for an error of `vio` itself,
    /// where VIO failed to come up.
    pub fn is_vio_off(&self) -> bool {
        let Error::Device { item, error } = self else {
            return false;
        };
        !item.starts_with("Vio::")
            && error.typed::<RawCommonErrorOwned>().is_some_and(|raw| {
                matches!(
                    raw.typed::<portwright_api::Cause>(),
                    Ok(CommonErrorOwned::NoPower {
                        rail: DetailOwned::Typed(portwright_api::Cause::Vio),
                    })
                )
            })
    }

    /// The device's error category, if the device answered with an error.
    pub fn device_kind(&self) -> Option<DeviceErrorKind> {
        match self {
            Error::Device { error, .. } => Some(error.kind),
            _ => None,
        }
    }

    /// A stable snake_case name of what the dongle answered: the [DeviceErrorKind] of a device error,
    /// `unimplemented` or `incompatible`; `None` for an error that isn't the dongle's answer (no device, timeout,
    /// link). Scripts see it as `kind` in the CLI's json errors.
    pub fn kind_name(&self) -> Option<&'static str> {
        match self {
            Error::Device { error, .. } => Some(error.kind.name()),
            Error::Unimplemented { .. } => Some("unimplemented"),
            Error::Incompatible(_) | Error::Mismatch(_) => Some("incompatible"),
            _ => None,
        }
    }

    /// From an error of the client for `item`, an item without an error type: a common error the device answered
    /// with is [Error::Device].
    pub(crate) fn client(item: &str, e: wire_weaver_client::Error) -> Self {
        use wire_weaver_client::Error as E;
        // `OlderProtocol`: an item newer than the firmware's API, which the client refuses without asking
        if e.is_unimplemented() || matches!(e, E::OlderProtocol { .. }) {
            return Error::Unimplemented { item: item.into() };
        }
        if let Some(common) = e.common() {
            return Error::common_raw(item, common.clone());
        }
        match e {
            E::Timeout | E::LinkSetupTimeout | E::NoPingFromDevice => {
                Error::Timeout(format!("{item}: {e}"))
            }
            E::DeviceNotFound { .. } | E::AmbiguousDeviceChoice(_) => {
                Error::NoDevice(e.to_string())
            }
            E::IncompatibleResource { .. } => Error::Incompatible(e.to_string()),
            e => match Mismatch::from_client(e) {
                Ok(mismatch) => Error::Mismatch(mismatch),
                Err(e) => Error::Link(format!("{item}: {e}")),
            },
        }
    }

    /// From a failed connect to the device at `location`.
    pub(crate) fn connect(location: &str, e: anyhow::Error) -> Self {
        match e.downcast::<wire_weaver_client::Error>() {
            Ok(e) => Error::client(&format!("connecting to {location}"), e),
            Err(e) => Error::Link(format!("connecting to {location}: {e:#}")),
        }
    }

    /// From a common error the device answered `item` with, its typed detail printed in English.
    pub(crate) fn common(item: &str, reply: CommonReply) -> Self {
        Error::common_raw(item, reply.common().clone())
    }

    /// [Error::common] from the error as the protocol carries it: a detail of the API's own [Cause] is read here,
    /// whatever the client knew of the type, one this host can't read stays as its bytes.
    pub(crate) fn common_raw(item: &str, common: RawCommonErrorOwned) -> Self {
        let message = match common.typed::<portwright_api::Cause>() {
            Ok(CommonErrorOwned::Refused {
                reason: DetailOwned::Typed(cause),
            }) => texts::refused_by(cause),
            Ok(typed) => common_text(&typed),
            Err(_) => common_text(&common),
        };
        Error::Device {
            item: item.into(),
            error: DeviceError {
                kind: DeviceErrorKind::of(&common),
                message,
                typed: Box::new(common),
            },
        }
    }

    /// The answer the device gives on `item` while VIO is off, for a function whose own answer cannot say it.
    pub(crate) fn vio_off(item: &str) -> Self {
        let rail = match RawDetailOwned::encode(&portwright_api::Cause::Vio) {
            Ok(cause) => DetailOwned::Typed(cause),
            Err(_) => DetailOwned::text("VIO"),
        };
        Error::common_raw(item, CommonErrorOwned::NoPower { rail })
    }

    /// From a [CallError] of `item`, an item with an error type.
    pub(crate) fn call<E>(item: &str, e: CallError<E>) -> Self
    where
        E: fmt::Display + Send + Sync + 'static,
    {
        match e {
            CallError::Device(e) => {
                let (kind, message) = texts::describe(item, &e)
                    .unwrap_or_else(|| (DeviceErrorKind::Specific, e.to_string()));
                Error::Device {
                    item: item.into(),
                    error: DeviceError {
                        kind,
                        message,
                        typed: Box::new(e),
                    },
                }
            }
            CallError::Common(common) => Error::common(item, common),
            CallError::Unimplemented { .. } => Error::Unimplemented { item: item.into() },
            CallError::Client(e) => Error::client(item, e),
        }
    }
}

#[cfg(test)]
mod tests {
    use wire_weaver::ww_version::{FullVersion, Version, WireVersion};

    use super::*;

    /// The link is closed, as after an unplug: the same error, with what the device did in its text.
    #[test]
    fn a_device_that_floods_the_host_is_a_link_error() {
        let what = wire_weaver_client::Overrun::Loopback { limit: 4 };
        let e = Error::client("uart rx", wire_weaver_client::Error::DeviceOverrun(what));
        assert!(matches!(e, Error::Link(_)), "{e:?}");
        let text = e.to_string();
        assert!(
            text.contains("uart rx: The device sent more than 4"),
            "{text}"
        );
    }

    /// `pw power on` and `pw power status` leave such an item out and go on.
    #[test]
    fn an_item_newer_than_the_firmware_is_unimplemented() {
        let older = wire_weaver_client::Error::OlderProtocol {
            device: Box::new(
                FullVersion::new("portwright_api", Version::new(0, 12, 3)).make_owned(),
            ),
            crate_id: "portwright_api".to_owned(),
            device_wire: WireVersion::new(4, 3),
            required: WireVersion::new(4, 7),
        };
        let e = Error::client("plug.vbus_off_after", older);
        assert!(e.is_unimplemented(), "{e:?}");
    }

    /// As a `pw` from before `Cause::UartAcm` reads that cause.
    #[test]
    fn a_cause_of_a_newer_firmware_reads_as_text() {
        let newer = RawDetailOwned::encode(&portwright_api::Cause::Unknown(1_000)).unwrap();
        let by = DetailOwned::Typed(newer);
        let e = Error::common_raw("uart[0].configure", CommonErrorOwned::InUse { by });
        assert_eq!(e.device_kind(), Some(DeviceErrorKind::InUse));
        let text = e.to_string();
        assert!(text.starts_with("uart[0].configure: In use by "), "{text}");
    }
}
