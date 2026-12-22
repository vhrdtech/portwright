//! Three tools around a Portwright bench.
//!
//! - [bringup]: `pw-bringup`, the checks of a real rev B board that need no jig and no hands.
//! - [hwtest]: `pw-hwtest`, the production test of one board after another on the test jig.
//! - [bench] (feature `mock`): the test harness, `pw` command lines and shell scripts on mock bench scenes.

#[cfg(feature = "mock")]
pub mod bench;
pub mod bringup;
#[cfg(feature = "mock")]
pub mod cast;
pub mod hwtest;
#[cfg(all(unix, feature = "mock"))]
pub mod script;

#[cfg(feature = "mock")]
pub use bench::*;
