//! Requests on port 80: the start page and the WebSocket upgrade, and who may have them.
//!
//! The API drives power and data lines, so a web page the user happens to visit must not reach it. Browsers let any
//! page open a WebSocket to any address; what they don't let a page do is choose the `Origin` and `Host` headers.
//! [`Request::decide`] goes by these two:
//!
//! - **Host** is the dongle's own address, or `localhost`, `127.0.0.1` or `[::1]` with any port (an SSH port forward).
//!   A page of a name whose DNS answer was switched to the dongle's address (DNS rebinding) sends that name and is
//!   refused, for the page too.
//! - **Origin** of an upgrade is the page this dongle served (`http://` and exactly the `Host` sent), or the app at
//!   [`APP_ORIGIN`]. So through a port forward only the forwarded page itself gets in, and a page on another port of
//!   localhost doesn't. `null` (sandboxed frames, files) is refused.
//! - No Origin: not a browser, which always sends one with an upgrade. Allowed, such a program could as well open a
//!   USB device or a UDP socket.
//!
//! [`Head`] reads the request as it arrives and keeps only what the decision needs, so long cookies, which every
//! server on localhost shares, take no buffer.

use super::{Text, dotted};

/// The app's web origin, `https://scopewright.vhrd.tech` in every release (`build.rs`).
pub const APP_ORIGIN: &str = env!("PORTWRIGHT_APP_SITE");
/// Path of the WebSocket.
pub const WS_PATH: &str = "/ww";
/// Longest request head read.
pub const HEAD_MAX: usize = 8 * 1024;
/// Length of `Sec-WebSocket-Key`: 16 bytes in base64.
pub const KEY_LEN: usize = 24;

/// Bytes of a line kept: enough for every header looked at, with a value that can be right.
const LINE_MAX: usize = 96;
const HOST_MAX: usize = 32;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Refusal {
    /// Not HTTP/1.1, a header twice, no Host
    BadRequest,
    /// The Host or the Origin is not one of ours
    Forbidden,
    NotFound,
    MethodNotAllowed,
    /// [`WS_PATH`] without a WebSocket upgrade
    UpgradeRequired,
    /// Longer than [`HEAD_MAX`]
    TooLarge,
    /// The API serves another network client
    Busy,
}

impl Refusal {
    /// The whole response.
    pub const fn response(self) -> &'static [u8] {
        macro_rules! response {
            ($status:literal) => {
                concat!(
                    "HTTP/1.1 ",
                    $status,
                    "\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .as_bytes()
            };
        }
        match self {
            Refusal::BadRequest => response!("400 Bad Request"),
            Refusal::Forbidden => response!("403 Forbidden"),
            Refusal::NotFound => response!("404 Not Found"),
            Refusal::MethodNotAllowed => response!("405 Method Not Allowed\r\nAllow: GET, HEAD"),
            Refusal::UpgradeRequired => response!("426 Upgrade Required\r\nUpgrade: websocket"),
            Refusal::TooLarge => response!("431 Request Header Fields Too Large"),
            Refusal::Busy => response!("503 Service Unavailable\r\nRetry-After: 2"),
        }
    }
}

const UPGRADE_START: &[u8] =
    b"GET /ww HTTP/1.1\r\nHost: dongle\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: ";
const UPGRADE_END: &[u8] = b"\r\n\r\n";
/// Length of [`upgrade_head`].
pub const UPGRADE_HEAD_LEN: usize = UPGRADE_START.len() + KEY_LEN + UPGRADE_END.len();

/// The shortest head of an upgrade with `key`: what the WebSocket server reads in place of the client's head, which
/// was taken and checked here.
pub fn upgrade_head(key: &[u8; KEY_LEN]) -> [u8; UPGRADE_HEAD_LEN] {
    let mut head = [0; UPGRADE_HEAD_LEN];
    let parts = UPGRADE_START.iter().chain(key).chain(UPGRADE_END);
    for (to, from) in head.iter_mut().zip(parts) {
        *to = *from;
    }
    head
}

/// What to do with a request.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Send the start page, only its headers for `HEAD`.
    Page { head_only: bool },
    /// Serve the API on this connection; `key` is the `Sec-WebSocket-Key`.
    Upgrade { key: [u8; KEY_LEN] },
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Method {
    Get,
    Head,
    Other,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Target {
    Page,
    Ws,
    Other,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Origin {
    App,
    /// `http://` and this authority
    Http,
    Other,
}

/// A whole request head, what matters of it.
#[derive(Copy, Clone, Debug)]
pub struct Request {
    method: Method,
    target: Target,
    host: Option<Text<HOST_MAX>>,
    origin: Option<Origin>,
    /// The authority of an [`Origin::Http`]
    origin_host: Text<HOST_MAX>,
    websocket: bool,
    version_13: bool,
    key: Option<[u8; KEY_LEN]>,
}

impl Request {
    /// What `request` gets from the dongle at address `device`.
    pub fn decide(&self, device: [u8; 4]) -> Result<Action, Refusal> {
        let host = self.host.ok_or(Refusal::BadRequest)?;
        if !is_own_host(host.as_bytes(), device) {
            return Err(Refusal::Forbidden);
        }
        let head_only = match self.method {
            Method::Get => false,
            Method::Head => true,
            Method::Other => return Err(Refusal::MethodNotAllowed),
        };
        match self.target {
            Target::Page => Ok(Action::Page { head_only }),
            Target::Other => Err(Refusal::NotFound),
            Target::Ws => {
                let same_origin = || self.origin_host.as_bytes() == host.as_bytes();
                match self.origin {
                    None | Some(Origin::App) => {}
                    Some(Origin::Http) if same_origin() => {}
                    Some(Origin::Http | Origin::Other) => return Err(Refusal::Forbidden),
                }
                match self.key {
                    Some(key) if self.websocket && self.version_13 && !head_only => {
                        Ok(Action::Upgrade { key })
                    }
                    _ => Err(Refusal::UpgradeRequired),
                }
            }
        }
    }
}

/// `host` names the dongle itself, or this computer's end of a port forward.
fn is_own_host(host: &[u8], device: [u8; 4]) -> bool {
    let own = dotted(device);
    if let Some(port) = host.strip_prefix(own.as_bytes()) {
        return matches!(port, b"" | b":80");
    }
    ["localhost", "127.0.0.1", "[::1]"]
        .iter()
        .filter_map(|name| {
            let (start, port) = host.split_at_checked(name.len())?;
            start.eq_ignore_ascii_case(name.as_bytes()).then_some(port)
        })
        .any(|port| match port.split_first() {
            None => true,
            Some((b':', digits)) => {
                (1..=5).contains(&digits.len()) && digits.iter().all(u8::is_ascii_digit)
            }
            Some(_) => false,
        })
}

/// Reads a request head, byte by byte.
#[derive(Debug)]
pub struct Head {
    request: Option<Request>,
    line: Text<LINE_MAX>,
    /// The line is longer than what is kept of it
    cut: bool,
    total: usize,
}

impl Default for Head {
    fn default() -> Self {
        Self::new()
    }
}

impl Head {
    pub const fn new() -> Self {
        Head {
            request: None,
            line: Text::new(),
            cut: false,
            total: 0,
        }
    }

    /// Takes the bytes that arrived. Returns how many belong to the head, all of them until it is whole, and then the
    /// request. After an error the connection is of no use.
    pub fn feed(&mut self, bytes: &[u8]) -> Result<(usize, Option<Request>), Refusal> {
        for (i, &byte) in bytes.iter().enumerate() {
            self.total += 1;
            if self.total > HEAD_MAX {
                return Err(Refusal::TooLarge);
            }
            if byte != b'\n' {
                self.cut |= !self.line.push(&[byte]);
                continue;
            }
            let line = self.line;
            let line = line.as_bytes();
            let line = line.strip_suffix(b"\r").unwrap_or(line);
            let done = self.take_line(line)?;
            self.line.clear();
            self.cut = false;
            if done {
                return Ok((i + 1, self.request));
            }
        }
        Ok((bytes.len(), None))
    }

    /// `true` at the empty line that ends the head.
    fn take_line(&mut self, line: &[u8]) -> Result<bool, Refusal> {
        let Some(request) = &mut self.request else {
            self.request = Some(request_line(line, self.cut)?);
            return Ok(false);
        };
        if line.is_empty() {
            return Ok(true);
        }
        // a name with a space around it, or a line continued from the one before, is read differently by different
        // servers: refused (RFC 9112, 5.1 and 5.2)
        let colon = line.iter().position(|b| *b == b':');
        let Some((name, value)) = colon.and_then(|at| line.split_at_checked(at)) else {
            // a long name without a colon in the part kept is none of those looked at
            return if self.cut {
                Ok(false)
            } else {
                Err(Refusal::BadRequest)
            };
        };
        if name.is_empty() || name.iter().any(u8::is_ascii_whitespace) {
            return Err(Refusal::BadRequest);
        }
        let value = value.get(1..).unwrap_or(&[]).trim_ascii();
        request.header(name, value, self.cut)?;
        Ok(false)
    }
}

fn request_line(line: &[u8], cut: bool) -> Result<Request, Refusal> {
    let mut parts = line.split(|b| *b == b' ');
    let method = match parts.next() {
        Some(b"GET") => Method::Get,
        Some(b"HEAD") => Method::Head,
        _ => Method::Other,
    };
    let target = parts.next().ok_or(Refusal::BadRequest)?;
    // the version is not in the part kept of a long line
    if !cut && (parts.next() != Some(b"HTTP/1.1") || parts.next().is_some()) {
        return Err(Refusal::BadRequest);
    }
    let path = target.split(|b| *b == b'?').next().unwrap_or(target);
    Ok(Request {
        method,
        target: if path == b"/" {
            Target::Page
        } else if path == WS_PATH.as_bytes() {
            Target::Ws
        } else {
            Target::Other
        },
        host: None,
        origin: None,
        origin_host: Text::new(),
        websocket: false,
        version_13: false,
        key: None,
    })
}

impl Request {
    /// `cut`: `value` is not all of it.
    fn header(&mut self, name: &[u8], value: &[u8], cut: bool) -> Result<(), Refusal> {
        let is = |header: &str| name.eq_ignore_ascii_case(header.as_bytes());
        if is("host") {
            let mut host = Text::new();
            // one that doesn't fit is not ours
            if cut || !host.push(value) {
                return Err(Refusal::Forbidden);
            }
            if self.host.replace(host).is_some() {
                return Err(Refusal::BadRequest);
            }
        } else if is("origin") {
            let origin = if !cut && value == APP_ORIGIN.as_bytes() {
                Origin::App
            } else if !cut
                && let Some(host) = value.strip_prefix(b"http://")
                && self.origin_host.push(host)
            {
                Origin::Http
            } else {
                Origin::Other
            };
            if self.origin.replace(origin).is_some() {
                return Err(Refusal::BadRequest);
            }
        } else if is("upgrade") {
            self.websocket = !cut && value.eq_ignore_ascii_case(b"websocket");
        } else if is("sec-websocket-version") {
            self.version_13 = !cut && value == b"13";
        } else if is("sec-websocket-key") {
            // it goes into another request head as it is
            let is_base64 = |b: &u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=');
            let key = value
                .try_into()
                .ok()
                .filter(|_| !cut && value.iter().all(is_base64))
                .ok_or(Refusal::BadRequest)?;
            if self.key.replace(key).is_some() {
                return Err(Refusal::BadRequest);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    extern crate std;
    use super::*;
    use std::format;
    use std::string::String;

    const DEVICE: [u8; 4] = [10, 200, 7, 1];
    const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";

    #[test]
    fn upgrade_head_is_one() {
        let key: [u8; KEY_LEN] = KEY.as_bytes().try_into().unwrap();
        let head = upgrade_head(&key);
        let (taken, request) = Head::new().feed(&head).unwrap();
        assert_eq!(taken, head.len());
        assert_eq!(request.unwrap().key, Some(key));
        assert!(request.unwrap().websocket && request.unwrap().version_13);
    }

    /// The decision, with the head arriving in pieces of `piece` bytes.
    fn decide_in(head: &str, piece: usize) -> Result<Action, Refusal> {
        let mut parser = Head::new();
        for bytes in head.as_bytes().chunks(piece) {
            if let (_, Some(request)) = parser.feed(bytes)? {
                return request.decide(DEVICE);
            }
        }
        panic!("the head doesn't end: {head}");
    }

    fn decide(head: &str) -> Result<Action, Refusal> {
        let whole = decide_in(head, usize::MAX);
        for piece in [1, 7] {
            assert_eq!(decide_in(head, piece), whole, "in pieces of {piece}");
        }
        whole
    }

    fn upgrade(host: &str, origin: Option<&str>) -> Result<Action, Refusal> {
        let origin = origin.map_or(String::new(), |o| format!("Origin: {o}\r\n"));
        decide(&format!(
            "GET /ww HTTP/1.1\r\nHost: {host}\r\n{origin}Connection: keep-alive, Upgrade\r\nUpgrade: websocket\r\n\
             Sec-WebSocket-Version: 13\r\nSec-WebSocket-Key: {KEY}\r\n\r\n"
        ))
    }

    fn page(host: &str) -> Result<Action, Refusal> {
        decide(&format!("GET / HTTP/1.1\r\nHost: {host}\r\n\r\n"))
    }

    const ALLOWED: Result<Action, Refusal> = Ok(Action::Upgrade {
        key: *b"dGhlIHNhbXBsZSBub25jZQ==",
    });
    const PAGE: Result<Action, Refusal> = Ok(Action::Page { head_only: false });
    const FORBIDDEN: Result<Action, Refusal> = Err(Refusal::Forbidden);

    #[test]
    fn upgrade_from_our_page_the_app_and_programs() {
        assert_eq!(upgrade("10.200.7.1", Some("http://10.200.7.1")), ALLOWED);
        assert_eq!(upgrade("10.200.7.1", Some(APP_ORIGIN)), ALLOWED);
        assert_eq!(upgrade("10.200.7.1", None), ALLOWED);
        assert_eq!(upgrade("10.200.7.1:80", None), ALLOWED);
    }

    #[test]
    fn upgrade_from_any_other_page_is_refused() {
        for origin in [
            "https://evil.example",
            "http://evil.example",
            "null",
            "",
            "http://",
            "https://10.200.7.1",
            "http://10.200.7.1:8080",
            "http://10.200.7.1.evil.example",
            "http://10.200.7.10",
            "http://scopewright.vhrd.tech",
            "https://scopewright.vhrd.tech.evil.example",
            "https://scopewright.vhrd.tech:8443",
            "https://evil.example/https://scopewright.vhrd.tech",
            "http://localhost",
            "http://localhost:3000",
        ] {
            assert_eq!(upgrade("10.200.7.1", Some(origin)), FORBIDDEN, "{origin}");
        }
        let long = format!("http://{}", "a".repeat(300));
        assert_eq!(upgrade("10.200.7.1", Some(&long)), FORBIDDEN);
    }

    #[test]
    fn rebound_names_are_refused() {
        // the attacker's name now resolves to the dongle: page and socket are same-origin for the browser
        assert_eq!(
            upgrade("evil.example", Some("http://evil.example")),
            FORBIDDEN
        );
        assert_eq!(page("evil.example"), FORBIDDEN);
        for host in [
            "10.200.7.1.evil.example",
            "10.200.7.11",
            "10.200.7.1:8080",
            "localhost.evil.example",
            "evil.localhost",
            "localhost:",
            "localhost:80a",
            "localhost:123456",
            "127.0.0.1.evil.example",
            "",
        ] {
            assert_eq!(page(host), FORBIDDEN, "{host}");
            assert_eq!(upgrade(host, None), FORBIDDEN, "{host}");
        }
        assert_eq!(page(&"a".repeat(500)), FORBIDDEN);
    }

    #[test]
    fn port_forward_lets_in_only_the_forwarded_page() {
        for host in ["localhost:8080", "127.0.0.1:8080", "[::1]:8080"] {
            assert_eq!(page(host), PAGE);
            assert_eq!(upgrade(host, Some(&format!("http://{host}"))), ALLOWED);
            assert_eq!(upgrade(host, None), ALLOWED);
            assert_eq!(upgrade(host, Some(APP_ORIGIN)), ALLOWED);
            // a development server, or whatever else runs on the same computer
            assert_eq!(upgrade(host, Some("http://localhost:3000")), FORBIDDEN);
            assert_eq!(upgrade(host, Some("https://evil.example")), FORBIDDEN);
        }
        // two names of one computer are two origins
        assert_eq!(
            upgrade("127.0.0.1:8080", Some("http://localhost:8080")),
            FORBIDDEN
        );
    }

    #[test]
    fn page_and_paths() {
        assert_eq!(page("10.200.7.1"), PAGE);
        let get = |target: &str| {
            decide(&format!(
                "GET {target} HTTP/1.1\r\nHost: 10.200.7.1\r\n\r\n"
            ))
        };
        assert_eq!(get("/?here"), PAGE);
        assert_eq!(get("/favicon.ico"), Err(Refusal::NotFound));
        assert_eq!(get("/ww/"), Err(Refusal::NotFound));
        assert_eq!(get("/ww"), Err(Refusal::UpgradeRequired));
        assert_eq!(
            get(&format!("/{}", "a".repeat(400))),
            Err(Refusal::NotFound)
        );
        assert_eq!(
            decide("HEAD / HTTP/1.1\r\nHost: 10.200.7.1\r\n\r\n"),
            Ok(Action::Page { head_only: true })
        );
        assert_eq!(
            decide("POST / HTTP/1.1\r\nHost: 10.200.7.1\r\nContent-Length: 3\r\n\r\nabc"),
            Err(Refusal::MethodNotAllowed)
        );
    }

    #[test]
    fn what_different_servers_read_differently_is_refused() {
        for head in [
            "GET / HTTP/1.1\r\n\r\n",
            "GET / HTTP/1.0\r\nHost: 10.200.7.1\r\n\r\n",
            "GET /\r\nHost: 10.200.7.1\r\n\r\n",
            "\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: 10.200.7.1\r\nHost: evil.example\r\n\r\n",
            "GET /ww HTTP/1.1\r\nOrigin: null\r\nOrigin: http://10.200.7.1\r\n\r\n",
            "GET / HTTP/1.1\r\nHost : 10.200.7.1\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: 10.200.7.1\r\n folded: x\r\n\r\n",
            "GET / HTTP/1.1\r\nHost: 10.200.7.1\r\nnonsense\r\n\r\n",
            "GET /ww HTTP/1.1\r\nHost: 10.200.7.1\r\nSec-WebSocket-Key: short\r\n\r\n",
        ] {
            assert_eq!(decide(head), Err(Refusal::BadRequest), "{head}");
        }
    }

    #[test]
    fn long_cookies_pass_and_an_endless_head_does_not() {
        let with_cookie = |len| {
            decide(&format!(
                "GET / HTTP/1.1\r\nCookie: {}\r\nHost: localhost:8080\r\n\r\n",
                "c".repeat(len)
            ))
        };
        assert_eq!(with_cookie(6000), PAGE);
        assert_eq!(with_cookie(HEAD_MAX), Err(Refusal::TooLarge));
    }

    #[test]
    fn the_first_frame_after_the_head_is_not_taken() {
        let head = b"GET / HTTP/1.1\r\nHost: 10.200.7.1\r\n\r\n";
        let mut bytes = head.to_vec();
        bytes.extend_from_slice(b"\x82\x01");
        let (taken, request) = Head::new().feed(&bytes).unwrap();
        assert_eq!(taken, head.len());
        assert!(request.is_some());
    }
}
