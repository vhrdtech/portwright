//! `plug.pd` as a sink: refused.

use portwright_api::PdCapsError;
use portwright_board::pd::session::Report;
use ww_si::Second;

use crate::ww::ReplyTo;

pub fn start(_wait: &Second, _reply_to: Option<ReplyTo>) -> Result<(), PdCapsError> {
    Err(PdCapsError::NoCharger)
}

pub fn take_done() -> Option<(Option<ReplyTo>, Report)> {
    None
}
