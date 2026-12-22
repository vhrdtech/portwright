//! Typed error categories for the core library.
//!
//! Users like the CLI tools, mapping these variants onto stable exit codes (see `portwright-cli/src/exit.rs`),
//! so scripts can branch on the failure category.

use std::any::Any;
use std::fmt;

use crate::texts;
use wire_weaver::ww_api::ww_error::{
    CommonErrorOwned, DetailOwned, RawCommonErrorOwned, RawDetailOwned,
};
use wire_weaver::ww_version::WireVersion;
use wire_weaver_client::CallError;
use wire_weaver_client::CommonReply;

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

    /// The firmware speaks an API this host can't talk to (`portwright_api` major.minor differ).
    #[error("incompatible firmware: {0}")]
    Incompatible(String),

    /// The firmware's `portwright_api` is on another wire line than this host's: an older line is updated with a
    /// firmware update, which works on every line ([crate::any_line]); a newer one needs a newer host.
    #[error("{0}")]
    WireLine(WireLine),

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

impl fmt::Display for WireLine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let wire = self
            .device_wire
            .map_or_else(|| "no wire version".to_owned(), |w| format!("wire {w}"));
        let (age, fix) = if self.is_older() {
            (
                "an older",
                "a firmware update brings it to this host's line",
            )
        } else {
            ("a newer", "it needs a newer host")
        };
        write!(
            f,
            "the firmware speaks portwright_api {} ({wire}), {age} wire line than this host's (wire {}): {fix}",
            self.device_version, self.host_wire
        )
    }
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

/// The text of a common error. An invalid argument keeps its reason, which says what is wrong, and drops
/// WireWeaver's argument number, which names nothing the user typed.
pub(crate) fn common_text<D>(common: &CommonErrorOwned<D>) -> String
where
    D: fmt::Display,
    CommonErrorOwned<D>: fmt::Display,
{
    match common {
        CommonErrorOwned::InvalidArgument { reason, .. } => {
            format!("Invalid argument: {reason}")
        }
        other => other.to_string(),
    }
}

/// Category of a [DeviceError]: the `CommonError` variants, or [Specific](DeviceErrorKind::Specific) for an item's
/// own variant (`PowerError::OverVoltage`, `DebugError::Nack`).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DeviceErrorKind {
    Unsupported,
    InvalidArgument,
    InUse,
    Busy,
    WrongState,
    NoPower,
    Refused,
    Timeout,
    Fault,
    /// A variant of the item's own error type, see [DeviceError::typed].
    Specific,
    /// A common error from a newer firmware this host doesn't know.
    Other,
}

impl DeviceErrorKind {
    /// Stable snake_case name, e.g. `in_use`, `refused`.
    pub const fn name(self) -> &'static str {
        match self {
            DeviceErrorKind::Unsupported => "unsupported",
            DeviceErrorKind::InvalidArgument => "invalid_argument",
            DeviceErrorKind::InUse => "in_use",
            DeviceErrorKind::Busy => "busy",
            DeviceErrorKind::WrongState => "wrong_state",
            DeviceErrorKind::NoPower => "no_power",
            DeviceErrorKind::Refused => "refused",
            DeviceErrorKind::Timeout => "timeout",
            DeviceErrorKind::Fault => "fault",
            DeviceErrorKind::Specific => "specific",
            DeviceErrorKind::Other => "other",
        }
    }

    fn of<D>(common: &CommonErrorOwned<D>) -> Self {
        match common {
            CommonErrorOwned::Unsupported => DeviceErrorKind::Unsupported,
            CommonErrorOwned::InvalidArgument { .. } => DeviceErrorKind::InvalidArgument,
            CommonErrorOwned::InUse { .. } => DeviceErrorKind::InUse,
            CommonErrorOwned::Busy => DeviceErrorKind::Busy,
            CommonErrorOwned::WrongState { .. } => DeviceErrorKind::WrongState,
            CommonErrorOwned::NoPower { .. } => DeviceErrorKind::NoPower,
            CommonErrorOwned::Refused { .. } => DeviceErrorKind::Refused,
            CommonErrorOwned::Timeout => DeviceErrorKind::Timeout,
            CommonErrorOwned::Fault { .. } => DeviceErrorKind::Fault,
            #[allow(unreachable_patterns)] // future variants of CommonError
            _ => DeviceErrorKind::Other,
        }
    }
}

/// What a lean firmware build leaves out (FW-78): the `debug` level is a feature off in the default build, and a
/// build can leave out the `adc` group too, so their items answer `Unimplemented` on a firmware that is up to date.
/// Empty for any other item.
pub fn build_hint(item: &str) -> &'static str {
    if item.starts_with("Adc::") {
        " (this firmware is built without the ADC channels; the default build has them, feature `adc-api`)"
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
            Error::Incompatible(_) | Error::WireLine(_) => Some("incompatible"),
            _ => None,
        }
    }

    /// From an error of the client for `item`, an item without an error type: a common error the device answered
    /// with is [Error::Device].
    pub(crate) fn client(item: &str, e: wire_weaver_client::Error) -> Self {
        use wire_weaver_client::Error as E;
        if e.is_unimplemented() {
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
            E::IncompatibleDeviceProtocol {
                device,
                device_wire,
                host,
                host_wire,
                ..
            } if device.crate_id == host.crate_id => Error::WireLine(WireLine {
                device_version: version_triplet(&device.version),
                device_wire,
                host_wire,
            }),
            E::IncompatibleDeviceProtocol { .. }
            | E::OlderProtocol { .. }
            | E::IncompatibleResource { .. } => Error::Incompatible(e.to_string()),
            e => Error::Link(format!("{item}: {e}")),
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
            }) => crate::texts::refused_by(cause),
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
    use super::*;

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
