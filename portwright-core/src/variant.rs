//! The two firmwares of a release (API-85): `standard`, with the USB network interface, which every board is shipped
//! with, and `lab`, with CAN and holds (API-88) in its room. A board runs either; an update keeps the one it has ([VariantChange]).

pub use portwright_board::boot::image::FirmwareVariant;

use crate::{Error, Result};

/// The variant a board is shipped with, and the one for a board that cannot tell its own.
pub const SHIPPED: FirmwareVariant = FirmwareVariant::Standard;

/// What only `variant` has: a switch to it gains that, a switch away from it loses it.
pub fn only_in(variant: FirmwareVariant) -> &'static str {
    match variant {
        FirmwareVariant::Standard => {
            "the USB network interface: the start page in a browser, and the API over WebSocket and UDP"
        }
        FirmwareVariant::Lab => {
            "CAN and CAN FD: `pw can`, and `pw.can` in Python; and holds: the plug, VIO and the relay go off when the \
             program that holds them is gone"
        }
    }
}

/// The command that switches a dongle to `variant`.
pub fn switch_command(variant: FirmwareVariant) -> String {
    format!("{} --variant {variant}", crate::release::UPDATE_COMMAND)
}

/// Whether an update may write the other variant than the board runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VariantChange {
    /// Such an image is refused before the board reboots.
    Refuse,
    /// The person asked for the switch.
    Allow,
}

/// The variant the API names.
pub(crate) fn of_api(variant: portwright_api::FirmwareVariant) -> Result<FirmwareVariant> {
    match variant {
        portwright_api::FirmwareVariant::Standard => Ok(FirmwareVariant::Standard),
        portwright_api::FirmwareVariant::Lab => Ok(FirmwareVariant::Lab),
        _ => Err(unknown()),
    }
}

/// The error for a board that names a variant of a later release.
pub(crate) fn unknown() -> Error {
    Error::Incompatible(
        "the firmware on this board is a variant this version does not know; install the latest pw"
            .to_owned(),
    )
}

/// Refuses an image of `image`'s variant on a board that runs `board`'s, unless `change` allows the switch. A board that
/// does not tell its variant takes either.
pub(crate) fn check(
    board: Option<FirmwareVariant>,
    image: Option<FirmwareVariant>,
    change: VariantChange,
) -> Result<()> {
    let Some(runs) = board else {
        return Ok(());
    };
    let is_same = image == board;
    if is_same || change == VariantChange::Allow {
        return Ok(());
    }
    let why = match image {
        Some(other) => format!(
            "the board runs the {runs} firmware, and the image is the {other} firmware; nothing was written; \
             `--variant {other}` switches"
        ),
        None => format!(
            "the board runs the {runs} firmware, and the image does not say whether it is standard or lab; nothing \
             was written"
        ),
    };
    Err(Error::Incompatible(why))
}
