//! No PD source and no PD sink.

use portwright_api::PdSource;
use portwright_board::pd::safety::Unsafe;
use portwright_board::pd::{OfferError, Phase, Record};
use portwright_board::pins::Holder;

pub mod caps;
pub mod phy;

#[expect(dead_code, reason = "the release's src/ww/plug.rs matches on it")]
pub enum SetError {
    Invalid(OfferError),
    InUse(Holder),
    PdSink,
    Unsafe(Unsafe),
    NoMeasurement,
    Unsupported,
}

pub fn set(source: &PdSource) -> Result<(), SetError> {
    match source {
        PdSource::Off => Ok(()),
        _ => Err(SetError::Unsupported),
    }
}

pub fn setting() -> PdSource {
    PdSource::Off
}

pub fn phase() -> Phase {
    Phase::Off
}

pub fn holds_vbus() -> bool {
    false
}

pub fn take_record() -> Option<(Record, u32)> {
    None
}
