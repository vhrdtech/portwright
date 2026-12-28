//! The answers of the portwright firmware that never change while it runs, as the bytes the ordinary encoder makes of
//! them (WireWeaver SRV-121): the firmware links neither the values nor the encoders of their types.
//!
//! `build.rs` makes them from the values in `portwright_board`. An answer that depends on the state of the board, as
//! the I/O levels of `uart[]`, `i2c[]` and a GPIO bank do, is not here.
#![no_std]

mod can_queues;

pub use can_queues::{CAN_RX_FRAMES, CAN_TX_FRAMES};

include!(concat!(env!("OUT_DIR"), "/answers.rs"));
