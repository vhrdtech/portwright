//! Two tools around a Portwright bench.
//!
//! - [bringup]: `pw-bringup`, the checks of a real rev B board that need no jig and no hands.
//! - [bench] (feature `mock`): the test harness, `pw` command lines and shell scripts on mock bench scenes.

#[cfg(feature = "mock")]
pub mod bench;
pub mod bringup;
#[cfg(feature = "mock")]
pub mod cast;
#[cfg(all(unix, feature = "mock"))]
pub mod script;

#[cfg(feature = "mock")]
pub use bench::*;
