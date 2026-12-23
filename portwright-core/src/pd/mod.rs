//! USB Power Delivery: `plug.pd` settings from plain numbers (API-30), as [`crate::vbus`] does for the VBUS modes:
//! integer milliamps and milliseconds, never floats, as the firmware reads them. And the decoder of PD messages
//! (CORE-14): [`LogReader`] reads the records of the root `pd_log` stream, [`Decoder`] the bytes of one port's messages.
//!
//! The decoder follows the USB Power Delivery Specification R3.2 V1.1 (October 2024); the tables named in this module
//! are its tables. What the specification reserves is never guessed at: a message that can't be decoded comes with its
//! reason ([`Undecoded`]), one with reserved bits set is decoded with a note.

mod bits;
mod charger;
mod data;
mod decoder;
mod extended;
mod header;
mod identity;
mod log;
mod modes;
mod power;
#[cfg(test)]
mod tests;
mod vdm;

pub use bits::{HexBytes, Id, RawObject};
pub use charger::{Charger, ChargerOffer};
pub use data::*;
pub use decoder::{Body, Decoder, Direction, Message, Packet, Undecoded};
pub use extended::*;
pub use header::*;
pub use identity::*;
pub use log::{
    LOG_SOURCE_HOST, LOG_SOURCE_PLUG, LogEntry, LogItem, LogReader, Outcome, PortEvent, log_source,
};
pub use modes::*;
pub use power::*;
pub use vdm::*;

use portwright_api::PdSource;

use crate::vbus::{milliamps, milliseconds};

/// The PD source offering 5 V at `max_current_a`, with the spec's SenderResponseTimer unless `sender_response_ms`
/// stretches it (an out-of-spec test knob, 24 to 1000 ms).
pub fn source(max_current_a: f64, sender_response_ms: Option<u32>) -> PdSource {
    PdSource::Source {
        max_current: milliamps(max_current_a),
        sender_response: sender_response_ms.map(|ms| milliseconds(f64::from(ms) / 1e3)),
    }
}
