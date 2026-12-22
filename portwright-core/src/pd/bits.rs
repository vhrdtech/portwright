//! Bit fields of the 32-bit objects of USB PD, enums of coded fields, and the text of a decoded object.

use std::fmt;

/// A 32-bit data object as on the wire.
#[derive(Clone, Copy)]
pub(super) struct Bits(pub(super) u32);

impl Bits {
    /// Bit `bit` is set.
    pub(super) const fn flag(self, bit: u32) -> bool {
        (self.0 >> bit) & 1 == 1
    }

    /// Bits `high` to `low`, both included.
    pub(super) const fn field(self, high: u32, low: u32) -> u32 {
        (self.0 >> low) & (u32::MAX >> (31 - (high - low)))
    }

    /// The low 8 bits of the field: all of it when the field is at most 8 bits wide.
    pub(super) const fn small(self, high: u32, low: u32) -> u8 {
        self.field(high, low) as u8
    }

    /// The low 16 bits of the field: all of it when the field is at most 16 bits wide.
    pub(super) const fn half(self, high: u32, low: u32) -> u16 {
        self.field(high, low) as u16
    }
}

/// An enum of a coded field: each value with its code, its name in JSON and its text. A code that the specification
/// reserves is kept as `Reserved`, never taken for a known one.
macro_rules! coded {
    ($(#[$doc:meta])* $name:ident {
        $($variant:ident = $code:literal, $id:literal, $text:literal;)+
    }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum $name {
            $(#[doc = $text] $variant,)+
            /// A code that the specification reserves.
            Reserved(u8),
        }

        impl $name {
            pub(super) fn from_code(code: u8) -> Self {
                match code {
                    $($code => Self::$variant,)+
                    other => Self::Reserved(other),
                }
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                match self {
                    $(Self::$variant => f.write_str($text),)+
                    Self::Reserved(code) => write!(f, "reserved code {code}"),
                }
            }
        }

        impl serde::Serialize for $name {
            fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
                match self {
                    $(Self::$variant => s.serialize_str($id),)+
                    Self::Reserved(code) => s.collect_str(&format_args!("reserved_{code}")),
                }
            }
        }
    };
}
pub(super) use coded;

/// Bits that the specification reserves and a message sets: a newer revision may give them a meaning.
#[derive(Default)]
pub(super) struct Notes(pub(super) Vec<String>);

impl Notes {
    /// Notes the bits of `raw` in `mask`, the reserved ones of `what`, when any is set.
    pub(super) fn reserved(&mut self, what: impl fmt::Display, raw: u32, mask: u32) {
        let set = raw & mask;
        if set != 0 {
            self.0
                .push(format!("{what}: reserved bits {set:#010x} are set"));
        }
    }
}

/// The parts of a decoded object's text, joined with commas.
#[derive(Default)]
pub(super) struct Parts(Vec<String>);

impl Parts {
    pub(super) fn add(&mut self, part: impl Into<String>) {
        self.0.push(part.into());
    }

    /// Adds `part` when `set`.
    pub(super) fn flag(&mut self, set: bool, part: &str) {
        if set {
            self.add(part);
        }
    }
}

impl fmt::Display for Parts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.join(", "))
    }
}

/// A count of milli-units with its unit: 3250 mV is `3.25 V`.
pub(super) struct Milli(pub(super) u32, pub(super) &'static str);

impl fmt::Display for Milli {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Milli(value, unit) = self;
        write!(f, "{}", value / 1000)?;
        if value % 1000 != 0 {
            let decimals = format!("{:03}", value % 1000);
            write!(f, ".{}", decimals.trim_end_matches('0'))?;
        }
        write!(f, " {unit}")
    }
}

/// An id of 16 bits (vendor, product), as hex in text and in JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Id(pub u16);

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#06x}", self.0)
    }
}

impl serde::Serialize for Id {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// A 32-bit data object that is not decoded, as hex in text and in JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RawObject(pub u32);

impl fmt::Display for RawObject {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#010x}", self.0)
    }
}

impl serde::Serialize for RawObject {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

/// Bytes as lowercase hex without separators, in text and in JSON.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HexBytes(pub Vec<u8>);

impl fmt::Display for HexBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|b| write!(f, "{b:02x}"))
    }
}

impl serde::Serialize for HexBytes {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_include_both_ends() {
        let b = Bits(0x8001_00F0);
        assert_eq!(b.field(31, 0), 0x8001_00F0);
        assert_eq!(b.field(31, 31), 1);
        assert_eq!(b.field(7, 4), 0xF);
        assert_eq!(b.field(16, 8), 0x100);
        assert!(b.flag(16));
        assert!(!b.flag(0));
    }

    #[test]
    fn milli_drops_trailing_zeros_only() {
        assert_eq!(Milli(5000, "V").to_string(), "5 V");
        assert_eq!(Milli(3300, "V").to_string(), "3.3 V");
        assert_eq!(Milli(50, "A").to_string(), "0.05 A");
        assert_eq!(Milli(100_000, "W").to_string(), "100 W");
    }
}
