//! The wire line of the `portwright_api` this host is built with.

use wire_weaver::ww_version::Version;

/// The first `portwright_api` version of this host's wire line: a firmware that says an older version in its USB
/// descriptors is on an older line, before anything connects.
pub const HOST_LINE_SINCE: Version<'static> = Version::new(0, 11, 0);

/// `0.9.0`: a crate version as the USB descriptors carry it.
pub fn triplet(v: Version<'_>) -> String {
    format!("{}.{}.{}", v.major.0, v.minor.0, v.patch.0)
}
