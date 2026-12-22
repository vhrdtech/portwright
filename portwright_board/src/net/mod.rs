//! The USB network interface (API-21), the parts that need no hardware: the addresses of a unit, the DHCP server's
//! answers ([`dhcp`]), who may load the page and open the WebSocket ([`http`]), the start page ([`page`]).
//!
//! Everything these modules read came from the network: lengths are checked, buffers have fixed sizes, nothing panics.

pub mod dhcp;
pub mod http;
pub mod page;

/// Port of the start page and of the WebSocket upgrade at [`http::WS_PATH`].
pub const HTTP_PORT: u16 = 80;
/// Port of WireWeaver over UDP.
pub const UDP_PORT: u16 = 9000;
/// The interface's subnet has two hosts: the dongle and the computer it is plugged into.
pub const PREFIX_LEN: u8 = 30;

/// Second address byte: 128 to 227. Home and office networks, VPNs, containers and virtual machines mostly take low
/// numbers, and flannel (Kubernetes) takes 244.
const SECOND_MIN: u8 = 128;
const SECOND_COUNT: u8 = 100;
/// Third address byte: 2 to 254. 10.x.0.1 and 10.x.1.1 are the usual addresses of a router.
const THIRD_MIN: u8 = 2;
const THIRD_COUNT: u8 = 253;

/// Addresses of one unit, made from its chip UID: the same after every reset, and different for two units on one
/// computer (1 in 25300 pairs shares a subnet).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Addresses {
    /// The dongle: 10.x.y.1
    pub device: [u8; 4],
    /// The computer: 10.x.y.2, the one address DHCP hands out
    pub host: [u8; 4],
    /// MAC of the dongle's end, locally administered
    pub device_mac: [u8; 6],
    /// MAC the computer's interface gets, locally administered
    pub host_mac: [u8; 6],
}

impl Addresses {
    pub fn from_uid(uid: &[u8; 12]) -> Self {
        let hash = uid_hash(uid);
        let [a, b, c, d] = hash.to_be_bytes();
        // the remainders are below SECOND_COUNT and THIRD_COUNT, the sums below 255
        let second = SECOND_MIN + (hash % u32::from(SECOND_COUNT)) as u8;
        let third = THIRD_MIN + (hash / u32::from(SECOND_COUNT) % u32::from(THIRD_COUNT)) as u8;
        Addresses {
            device: [10, second, third, 1],
            host: [10, second, third, 2],
            device_mac: [0x02, 0x00, a, b, c, d],
            host_mac: [0x02, 0x01, a, b, c, d],
        }
    }
}

/// FNV-1a over the UID: chips of one wafer differ in few of its bits.
pub fn uid_hash(uid: &[u8; 12]) -> u32 {
    uid.iter().fold(0x811c_9dc5, |h, b| {
        (h ^ u32::from(*b)).wrapping_mul(0x0100_0193)
    })
}

/// Text of at most `N` bytes.
#[derive(Copy, Clone, Debug)]
pub(crate) struct Text<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> Text<N> {
    pub(crate) const fn new() -> Self {
        Text {
            buf: [0; N],
            len: 0,
        }
    }

    pub(crate) fn as_bytes(&self) -> &[u8] {
        self.buf.get(..self.len).unwrap_or(&[])
    }

    /// Adds `bytes`; `false`, and nothing added, when they don't fit.
    #[must_use]
    pub(crate) fn push(&mut self, bytes: &[u8]) -> bool {
        let end = self.len.saturating_add(bytes.len());
        let Some(to) = self.buf.get_mut(self.len..end) else {
            return false;
        };
        to.copy_from_slice(bytes);
        self.len = end;
        true
    }

    pub(crate) fn clear(&mut self) {
        self.len = 0;
    }
}

/// `addr` in dotted form.
pub(crate) fn dotted(addr: [u8; 4]) -> Text<15> {
    let mut text = Text::new();
    for (i, byte) in addr.into_iter().enumerate() {
        let mut fits = i == 0 || text.push(b".");
        for (unit, always) in [(100, false), (10, false), (1, true)] {
            if always || byte >= unit {
                fits &= text.push(&[b'0' + byte / unit % 10]);
            }
        }
        // four bytes of three digits and three dots are the 15 there is room for
        debug_assert!(fits);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_stay_in_their_ranges() {
        for i in 0..5000u32 {
            let mut uid = *b"\x11\x00\x2a\x00\x12\x50\x4b\x56\x35\x39\x35\x20";
            uid[..4].copy_from_slice(&i.to_le_bytes());
            let a = Addresses::from_uid(&uid);
            let [ten, x, y, one] = a.device;
            assert_eq!((ten, one), (10, 1));
            assert!((128..=227).contains(&x) && (2..=254).contains(&y), "{a:?}");
            assert_eq!(a.host, [10, x, y, 2]);
            assert_ne!(a.device_mac, a.host_mac);
            for mac in [a.device_mac, a.host_mac] {
                assert_eq!(mac[0] & 0b11, 0b10, "locally administered unicast");
            }
        }
    }

    #[test]
    fn units_of_one_wafer_differ() {
        let subnet = |x: u8| Addresses::from_uid(&[x, 0, 42, 0, 1, 2, 3, 4, 5, 6, 7, 8]).device;
        assert_ne!(subnet(1), subnet(2));
    }

    #[test]
    fn dotted_addresses() {
        assert_eq!(dotted([10, 203, 7, 1]).as_bytes(), b"10.203.7.1");
        assert_eq!(dotted([255, 100, 0, 255]).as_bytes(), b"255.100.0.255");
    }

    #[test]
    fn text_refuses_what_does_not_fit() {
        let mut t = Text::<4>::new();
        assert!(t.push(b"abc"));
        assert!(!t.push(b"de"));
        assert_eq!(t.as_bytes(), b"abc");
    }
}
