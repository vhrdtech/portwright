//! A DHCP server (RFC 2131) for the one computer at the other end of the cable. It hands out one address and its
//! subnet mask.
//!
//! It never sends a router (option 3), a DNS server (6) or routes (121): the dongle must not take the default route or
//! the name resolution of the computer it is plugged into, which may be reachable over the network only.
//!
//! [`answer`] is stateless: whoever asks gets the same address, so there is no table to fill up.

/// Port of the server, and of the client its answers go to.
pub const SERVER_PORT: u16 = 67;
pub const CLIENT_PORT: u16 = 68;
/// Length of every answer: the least a BOOTP message has (RFC 1542, 2.1), some clients drop shorter ones.
pub const ANSWER_LEN: usize = 300;
/// The longest request read; one that is longer is cut, and its options end there.
pub const REQUEST_MAX: usize = 576;

/// A day. The client asks again after half of it, and whenever the link comes up.
const LEASE_S: u32 = 24 * 60 * 60;
/// Most options looked at in a request.
const OPTIONS_MAX: usize = 64;

const BOOT_REQUEST: u8 = 1;
const BOOT_REPLY: u8 = 2;
const ETHERNET: u8 = 1;
const MAC_LEN: u8 = 6;
const BROADCAST_FLAG: [u8; 2] = [0x80, 0];
const MAGIC: [u8; 4] = [99, 130, 83, 99];

const OP: usize = 0;
const HTYPE: usize = 1;
const HLEN: usize = 2;
const XID: usize = 4;
const FLAGS: usize = 10;
const CIADDR: usize = 12;
const YIADDR: usize = 16;
const SIADDR: usize = 20;
const CHADDR: usize = 28;
const MAGIC_AT: usize = 236;
const OPTIONS: usize = 240;

const OPT_PAD: u8 = 0;
const OPT_SUBNET_MASK: u8 = 1;
const OPT_REQUESTED_ADDRESS: u8 = 50;
const OPT_LEASE_TIME: u8 = 51;
const OPT_MESSAGE_TYPE: u8 = 53;
const OPT_SERVER_ID: u8 = 54;
const OPT_END: u8 = 255;

const DISCOVER: u8 = 1;
const OFFER: u8 = 2;
const REQUEST: u8 = 3;
const ACK: u8 = 5;
const NAK: u8 = 6;
const INFORM: u8 = 8;

/// What the server hands out.
#[derive(Copy, Clone, Debug)]
pub struct Config {
    pub server: [u8; 4],
    pub client: [u8; 4],
    pub prefix_len: u8,
}

/// What of a request's options matters here.
#[derive(Default)]
struct Asked {
    message: Option<u8>,
    address: Option<[u8; 4]>,
    server: Option<[u8; 4]>,
}

/// The answer to `request`, a UDP payload, to be broadcast to [`CLIENT_PORT`]. `None` for what gets none: a message
/// that is malformed, for another server, or needs no answer (release, decline).
pub fn answer(request: &[u8], config: &Config) -> Option<[u8; ANSWER_LEN]> {
    if field(request, OP)? != [BOOT_REQUEST]
        || field(request, HTYPE)? != [ETHERNET]
        || field(request, HLEN)? != [MAC_LEN]
        || field(request, MAGIC_AT)? != MAGIC
    {
        return None;
    }
    let asked = options(request.get(OPTIONS..)?)?;
    if asked.server.is_some_and(|s| s != config.server) {
        // the client took another server's offer
        return None;
    }
    let ciaddr: [u8; 4] = field(request, CIADDR)?;
    let message = match asked.message? {
        DISCOVER => OFFER,
        REQUEST => {
            // in `ciaddr` when it renews, in the option before that
            let wanted = asked.address.unwrap_or(ciaddr);
            if wanted == config.client { ACK } else { NAK }
        }
        INFORM => ACK,
        _ => return None,
    };

    let mut out = Message {
        buf: [0; ANSWER_LEN],
        at: OPTIONS,
    };
    out.set(OP, &[BOOT_REPLY, ETHERNET, MAC_LEN]);
    out.set(XID, &field::<4>(request, XID)?);
    out.set(FLAGS, &BROADCAST_FLAG);
    out.set(CHADDR, &field::<16>(request, CHADDR)?);
    out.set(MAGIC_AT, &MAGIC);
    out.option(OPT_MESSAGE_TYPE, &[message]);
    out.option(OPT_SERVER_ID, &config.server);
    if message != NAK {
        out.set(SIADDR, &config.server);
        out.option(OPT_SUBNET_MASK, &mask(config.prefix_len));
        if asked.message == Some(INFORM) {
            // the client has its address, the answer carries only options (RFC 2131, 4.3.5)
            out.set(CIADDR, &ciaddr);
        } else {
            out.set(YIADDR, &config.client);
            out.option(OPT_LEASE_TIME, &LEASE_S.to_be_bytes());
        }
    }
    let end = out.at;
    out.set(end, &[OPT_END]);
    Some(out.buf)
}

fn mask(prefix_len: u8) -> [u8; 4] {
    let host_bits = 32u32.saturating_sub(u32::from(prefix_len));
    u32::MAX.checked_shl(host_bits).unwrap_or(0).to_be_bytes()
}

fn field<const N: usize>(message: &[u8], at: usize) -> Option<[u8; N]> {
    message.get(at..)?.first_chunk().copied()
}

/// `None` when an option runs past the end or has a wrong length.
fn options(mut rest: &[u8]) -> Option<Asked> {
    let mut asked = Asked::default();
    for _ in 0..OPTIONS_MAX {
        let (&code, after) = match rest.split_first() {
            None | Some((&OPT_END, _)) => return Some(asked),
            Some(split) => split,
        };
        if code == OPT_PAD {
            rest = after;
            continue;
        }
        let (&len, after) = after.split_first()?;
        let (value, after) = after.split_at_checked(usize::from(len))?;
        match code {
            OPT_MESSAGE_TYPE => asked.message = Some(*value.first()?),
            OPT_REQUESTED_ADDRESS => asked.address = Some(value.try_into().ok()?),
            OPT_SERVER_ID => asked.server = Some(value.try_into().ok()?),
            _ => {}
        }
        rest = after;
    }
    Some(asked)
}

struct Message {
    buf: [u8; ANSWER_LEN],
    /// Where the next option goes
    at: usize,
}

impl Message {
    fn set(&mut self, at: usize, bytes: &[u8]) {
        let to = self
            .buf
            .get_mut(at..)
            .and_then(|b| b.get_mut(..bytes.len()));
        // the offsets are constants and the options 25 bytes at most
        debug_assert!(to.is_some());
        if let Some(to) = to {
            to.copy_from_slice(bytes);
        }
    }

    fn option(&mut self, code: u8, value: &[u8]) {
        self.set(self.at, &[code, value.len() as u8]);
        self.set(self.at + 2, value);
        self.at += 2 + value.len();
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::vec::Vec;

    const CONFIG: Config = Config {
        server: [10, 200, 7, 1],
        client: [10, 200, 7, 2],
        prefix_len: 30,
    };

    fn request(options: &[u8]) -> Vec<u8> {
        let mut m = std::vec![0u8; OPTIONS];
        m[..3].copy_from_slice(&[1, 1, 6]);
        m[XID..XID + 4].copy_from_slice(&[1, 2, 3, 4]);
        m[CHADDR..CHADDR + 6].copy_from_slice(&[2, 1, 9, 8, 7, 6]);
        m[MAGIC_AT..OPTIONS].copy_from_slice(&MAGIC);
        m.extend_from_slice(options);
        m
    }

    /// The options of an answer, in order.
    fn answered(answer: &[u8]) -> Vec<(u8, Vec<u8>)> {
        let mut rest = &answer[OPTIONS..];
        let mut out = Vec::new();
        while rest[0] != OPT_END {
            let len = usize::from(rest[1]);
            out.push((rest[0], rest[2..2 + len].to_vec()));
            rest = &rest[2 + len..];
        }
        out
    }

    #[test]
    fn discover_gets_the_address_and_neither_router_nor_dns() {
        // asks for a mask, a router, DNS servers and classless routes
        let r = request(&[53, 1, DISCOVER, 55, 4, 1, 3, 6, 121, 255]);
        let a = answer(&r, &CONFIG).unwrap();
        assert_eq!(a[..3], [2, 1, 6]);
        assert_eq!(a[XID..XID + 4], [1, 2, 3, 4]);
        assert_eq!(a[YIADDR..YIADDR + 4], CONFIG.client);
        assert_eq!(a[CHADDR..CHADDR + 6], [2, 1, 9, 8, 7, 6]);
        assert_eq!(
            answered(&a),
            [
                (53, std::vec![OFFER]),
                (54, CONFIG.server.to_vec()),
                (1, std::vec![255, 255, 255, 252]),
                (51, LEASE_S.to_be_bytes().to_vec()),
            ]
        );
    }

    #[test]
    fn request_is_acknowledged_for_its_address_only() {
        let kind = |options: &[u8]| answered(&answer(&request(options), &CONFIG).unwrap())[0].1[0];
        assert_eq!(
            kind(&[53, 1, REQUEST, 50, 4, 10, 200, 7, 2, 54, 4, 10, 200, 7, 1]),
            ACK
        );
        // an address from another network, the client starts over
        assert_eq!(kind(&[53, 1, REQUEST, 50, 4, 192, 168, 1, 5]), NAK);
        // a renewal has it in ciaddr
        let mut renew = request(&[53, 1, REQUEST, 255]);
        renew[CIADDR..CIADDR + 4].copy_from_slice(&CONFIG.client);
        assert_eq!(answered(&answer(&renew, &CONFIG).unwrap())[0].1[0], ACK);
    }

    #[test]
    fn nak_has_no_address() {
        let r = request(&[53, 1, REQUEST, 50, 4, 192, 168, 1, 5]);
        let a = answer(&r, &CONFIG).unwrap();
        assert_eq!(a[YIADDR..YIADDR + 4], [0; 4]);
        assert_eq!(answered(&a).len(), 2);
    }

    #[test]
    fn inform_gets_options_without_a_lease() {
        let mut r = request(&[53, 1, INFORM]);
        r[CIADDR..CIADDR + 4].copy_from_slice(&[10, 200, 7, 2]);
        let a = answer(&r, &CONFIG).unwrap();
        assert_eq!(a[CIADDR..CIADDR + 4], [10, 200, 7, 2]);
        assert_eq!(a[YIADDR..YIADDR + 4], [0; 4]);
        assert!(answered(&a).iter().all(|(code, _)| *code != OPT_LEASE_TIME));
    }

    #[test]
    fn no_answer_to_other_servers_requests_and_releases() {
        let other = [53, 1, REQUEST, 54, 4, 192, 168, 1, 1];
        assert!(answer(&request(&other), &CONFIG).is_none());
        assert!(answer(&request(&[53, 1, 7]), &CONFIG).is_none());
        assert!(answer(&request(&[255]), &CONFIG).is_none(), "BOOTP");
    }

    #[test]
    fn malformed_requests_are_dropped() {
        let good = request(&[53, 1, DISCOVER, 50, 4, 10, 200, 7, 2, 255]);
        for len in 0..OPTIONS {
            assert!(answer(&good[..len], &CONFIG).is_none(), "{len} bytes");
        }
        for options in [
            &[53][..],
            &[53, 0],
            &[53, 2, 1],
            &[53, 1, 1, 50, 3, 1, 2, 3],
        ] {
            assert!(answer(&request(options), &CONFIG).is_none(), "{options:?}");
        }
        for (at, wrong) in [(OP, 2), (HTYPE, 6), (HLEN, 16), (MAGIC_AT, 0)] {
            let mut bad = good.clone();
            bad[at] = wrong;
            assert!(answer(&bad, &CONFIG).is_none(), "byte {at}");
        }
    }

    #[test]
    fn any_bytes_are_handled() {
        // xorshift: options of any content after a good head
        let mut x = 0x2545_f491_u32;
        for len in (0..300).cycle().take(20_000) {
            let mut options = std::vec![0u8; len];
            for b in &mut options {
                x ^= x << 13;
                x ^= x >> 17;
                x ^= x << 5;
                *b = x as u8;
            }
            let _ = answer(&request(&options), &CONFIG);
        }
    }

    #[test]
    fn masks() {
        assert_eq!(mask(30), [255, 255, 255, 252]);
        assert_eq!(mask(0), [0; 4]);
        assert_eq!(mask(40), [255; 4]);
    }
}
