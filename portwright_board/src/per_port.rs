//! What the board has once for the plug and once for the header, by the [`Port`] and never by a number.
//!
//! `can[]`, `uart[]` and `i2c[]` all have the plug at index 0 and the header at index 1. A handler turns the index of a
//! request into a [`Port`] once, with [`Port::from_index`]; from there on nothing can be out of range.

use core::ops::{Index, IndexMut};

/// A side of the board with a port of its own.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Port {
    /// The USB-C plug: index 0.
    Plug,
    /// The pin header: index 1.
    Header,
}

impl Port {
    /// Both, in the order of their index.
    pub const ALL: [Port; 2] = [Port::Plug, Port::Header];

    /// The port at `index` of the API's array.
    pub const fn from_index(index: u32) -> Option<Port> {
        match index {
            0 => Some(Port::Plug),
            1 => Some(Port::Header),
            _ => None,
        }
    }

    /// Its index in the API's array.
    pub const fn index(self) -> u32 {
        match self {
            Port::Plug => 0,
            Port::Header => 1,
        }
    }

    /// The other one.
    pub const fn other(self) -> Port {
        match self {
            Port::Plug => Port::Header,
            Port::Header => Port::Plug,
        }
    }
}

/// A [`PerPort`] with the same value for both, for a `T` that can't be copied, such as a mutex in a static.
#[macro_export]
macro_rules! per_port {
    ($value:expr) => {
        $crate::per_port::PerPort::new($value, $value)
    };
}

/// One `T` for each [`Port`]. The index comes from a `match` of the port, so the compiler sees that it is 0 or 1 and
/// leaves no check behind (`just fw-panics` would list it).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PerPort<T>([T; 2]);

impl<T> PerPort<T> {
    /// The plug's and the header's.
    pub const fn new(plug: T, header: T) -> Self {
        PerPort([plug, header])
    }

    /// Both, the plug's first.
    pub fn iter(&self) -> core::slice::Iter<'_, T> {
        self.0.iter()
    }

    /// Both to change, the plug's first.
    pub fn iter_mut(&mut self) -> core::slice::IterMut<'_, T> {
        self.0.iter_mut()
    }
}

impl<'a, T> IntoIterator for &'a PerPort<T> {
    type Item = &'a T;
    type IntoIter = core::slice::Iter<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, T> IntoIterator for &'a mut PerPort<T> {
    type Item = &'a mut T;
    type IntoIter = core::slice::IterMut<'a, T>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter_mut()
    }
}

impl<T> Index<Port> for PerPort<T> {
    type Output = T;

    #[inline(always)]
    fn index(&self, port: Port) -> &T {
        &self.0[port.index() as usize]
    }
}

impl<T> IndexMut<Port> for PerPort<T> {
    #[inline(always)]
    fn index_mut(&mut self, port: Port) -> &mut T {
        &mut self.0[port.index() as usize]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_index_is_a_port_or_none() {
        for (index, port) in (0..).zip(Port::ALL) {
            assert_eq!(Port::from_index(index), Some(port));
            assert_eq!(port.index(), index);
            assert_ne!(port.other(), port);
        }
        assert_eq!(Port::from_index(2), None);
        assert_eq!(Port::from_index(u32::MAX), None);
    }

    #[test]
    fn the_macro_makes_two_of_them() {
        static COUNTS: PerPort<core::sync::atomic::AtomicU8> =
            per_port!(core::sync::atomic::AtomicU8::new(7));
        COUNTS[Port::Plug].store(1, core::sync::atomic::Ordering::Relaxed);
        let read = |port| COUNTS[port].load(core::sync::atomic::Ordering::Relaxed);
        assert_eq!((read(Port::Plug), read(Port::Header)), (1, 7));
    }

    #[test]
    fn each_port_has_its_own() {
        let mut p = PerPort::new('p', 'h');
        assert_eq!((p[Port::Plug], p[Port::Header]), ('p', 'h'));
        p[Port::Header] = 'x';
        assert_eq!(p, PerPort::new('p', 'x'));
        for (value, port) in p.iter_mut().zip(Port::ALL) {
            *value = if port == Port::Plug { '0' } else { '1' };
        }
        assert!(p.iter().eq(&['0', '1']));
    }
}
