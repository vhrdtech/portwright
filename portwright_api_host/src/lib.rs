//! What every host of `portwright_api` shares, with or without `portwright-core`: the texts of its typed errors
//! ([texts]) with their categories ([DeviceErrorKind]), VBUS modes from plain numbers ([vbus]) and the first version
//! of this host's wire line ([line]).

mod kind;
pub mod line;
pub mod texts;
pub mod vbus;

pub use kind::DeviceErrorKind;
pub use texts::action_refusal;
