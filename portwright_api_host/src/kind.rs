//! The categories of the errors a dongle answers with.

use wire_weaver::ww_api::ww_error::CommonErrorOwned;

/// Category of an error a dongle answers with: the `CommonError` variants, or [Specific](DeviceErrorKind::Specific) for an item's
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
    /// A variant of the item's own error type, `DeviceError::typed` of `portwright-core` has it.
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

    /// The category of a common error.
    pub fn of<D>(common: &CommonErrorOwned<D>) -> Self {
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
