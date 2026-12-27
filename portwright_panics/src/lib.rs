//! Holds the places of the firmware that can panic to a list with a reason for each (FW-133).
//!
//! [`elf`] reads a linked image, [`thumb`] follows its instructions back, [`places`] finds the checks in the source,
//! [`list`] compares them with the list.

pub mod elf;
pub mod list;
pub mod places;
pub mod thumb;
