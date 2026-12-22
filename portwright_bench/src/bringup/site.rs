//! What a check needs from the computer beside the dongle's own link: the USB listing, serial ports, HTTP, time.
//!
//! [Pc] is the real one. Tests put a [Site] of mock dongles in its place, whose waits move the mocks' time only.

use std::future::Future;
use std::net::Ipv4Addr;
use std::pin::Pin;
use std::time::{Duration, SystemTime};

use portwright_core::{DeviceEntry, Error, Result};

/// A boxed future of a [Site] method.
pub type Later<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// USB speed of a listed device, in Mbit/s.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Mbps(pub u32);

/// A USB device as the computer lists it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsbSeen {
    /// Bus and ports, as in [DeviceEntry::path]: `3-2.1`.
    pub path: String,
    pub vid: u16,
    pub pid: u16,
    pub speed: Option<Mbps>,
}

/// An HTTP answer of the dongle.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpAnswer {
    pub status: u16,
    pub body_len: usize,
}

/// What the dongle's HTTP server is asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HttpAsk {
    /// The start page.
    Page,
    /// A WebSocket to the API, as a page of a foreign web site opens it.
    ForeignWebSocket,
}

/// The computer a board hangs on.
pub trait Site: Send + Sync {
    /// The dongles, as [portwright_core::device::list] gives them.
    fn dongles(&self) -> Later<'_, Result<Vec<DeviceEntry>>>;
    /// Every USB device.
    fn usb(&self) -> Later<'_, Result<Vec<UsbSeen>>>;
    /// Lets `time` pass.
    fn wait(&self, time: Duration) -> Later<'_, ()>;
    /// Opens the serial port of the USB device at `path` ([DeviceEntry::path]) as a terminal program does, and closes
    /// it after `time`: what came in.
    fn serial_text<'a>(&'a self, path: &'a str, time: Duration) -> Later<'a, Result<String>>;
    /// Asks the HTTP server at `device`.
    fn http(&self, device: [u8; 4], ask: HttpAsk) -> Later<'_, Result<HttpAnswer>>;
    /// Whether the computer's default route goes through `device`; `None` where the system does not say.
    fn default_route_through(&self, device: [u8; 4]) -> Later<'_, Option<bool>>;
    fn now(&self) -> SystemTime;
}

/// How long the dongle's HTTP server has for an answer.
const HTTP_TIMEOUT: Duration = Duration::from_secs(5);

/// Longest HTTP answer read: the start page is far shorter.
const HTTP_ANSWER_MAX: u64 = 256 * 1024;

/// This computer.
#[derive(Debug, Default)]
pub struct Pc;

impl Site for Pc {
    fn dongles(&self) -> Later<'_, Result<Vec<DeviceEntry>>> {
        Box::pin(portwright_core::device::list())
    }

    fn usb(&self) -> Later<'_, Result<Vec<UsbSeen>>> {
        Box::pin(async {
            let devices = nusb::list_devices()
                .await
                .map_err(|e| Error::Link(format!("listing USB devices: {e}")))?;
            Ok(devices.map(|d| seen(&d)).collect())
        })
    }

    fn wait(&self, time: Duration) -> Later<'_, ()> {
        Box::pin(tokio::time::sleep(time))
    }

    fn serial_text<'a>(&'a self, path: &'a str, time: Duration) -> Later<'a, Result<String>> {
        Box::pin(async move {
            serial_text(path, time)
                .await
                .map_err(|e| Error::Link(format!("serial port of the dongle: {e}")))
        })
    }

    fn http(&self, device: [u8; 4], ask: HttpAsk) -> Later<'_, Result<HttpAnswer>> {
        Box::pin(async move {
            let answer = tokio::time::timeout(HTTP_TIMEOUT, http(device, ask)).await;
            match answer {
                Ok(Ok(a)) => Ok(a),
                Ok(Err(e)) => Err(Error::Link(format!("HTTP to the dongle: {e}"))),
                Err(_) => Err(Error::Timeout("HTTP to the dongle".to_owned())),
            }
        })
    }

    fn default_route_through(&self, device: [u8; 4]) -> Later<'_, Option<bool>> {
        Box::pin(async move {
            let table = tokio::fs::read_to_string("/proc/net/route").await.ok()?;
            default_route_in(&table, device)
        })
    }

    fn now(&self) -> SystemTime {
        SystemTime::now()
    }
}

#[cfg(target_os = "linux")]
fn bus(d: &nusb::DeviceInfo) -> String {
    d.busnum().to_string()
}

#[cfg(not(target_os = "linux"))]
fn bus(d: &nusb::DeviceInfo) -> String {
    d.bus_id().to_owned()
}

fn seen(d: &nusb::DeviceInfo) -> UsbSeen {
    let ports: Vec<String> = d.port_chain().iter().map(u8::to_string).collect();
    UsbSeen {
        path: format!("{}-{}", bus(d), ports.join(".")),
        vid: d.vendor_id(),
        pid: d.product_id(),
        speed: d.speed().and_then(mbps),
    }
}

fn mbps(s: nusb::Speed) -> Option<Mbps> {
    match s {
        nusb::Speed::Full => Some(Mbps(12)),
        nusb::Speed::High => Some(Mbps(480)),
        nusb::Speed::Super => Some(Mbps(5_000)),
        nusb::Speed::SuperPlus => Some(Mbps(10_000)),
        // low speed is 1.5 Mbit/s: nothing here runs at it
        _ => None,
    }
}

/// How often [serial_text] looks for bytes.
#[cfg(target_os = "linux")]
const SERIAL_LOOK_EVERY: Duration = Duration::from_millis(20);

/// Most text [serial_text] keeps.
#[cfg(target_os = "linux")]
const SERIAL_TEXT_MAX: usize = 4096;

/// The kernel's `cdc_acm` lists the port of the device at `path` below one of its interfaces.
#[cfg(target_os = "linux")]
fn serial_port(path: &str) -> std::io::Result<std::path::PathBuf> {
    let interfaces = format!("{path}:");
    for entry in std::fs::read_dir("/sys/bus/usb/devices")? {
        let entry = entry?;
        if !entry.file_name().to_string_lossy().starts_with(&interfaces) {
            continue;
        }
        if let Ok(mut ports) = std::fs::read_dir(entry.path().join("tty"))
            && let Some(port) = ports.next()
        {
            return Ok(std::path::Path::new("/dev").join(port?.file_name()));
        }
    }
    Err(std::io::Error::other("the computer lists none"))
}

#[cfg(target_os = "linux")]
async fn serial_text(path: &str, time: Duration) -> std::io::Result<String> {
    use rustix::fs::{Mode, OFlags};
    use rustix::termios::{OptionalActions, tcgetattr, tcsetattr};
    let flags = OFlags::RDWR | OFlags::NOCTTY | OFlags::NONBLOCK | OFlags::CLOEXEC;
    let port = rustix::fs::open(serial_port(path)?, flags, Mode::empty())?;
    // raw: no echo back to the dongle, no line editing
    let mut line = tcgetattr(&port)?;
    line.make_raw();
    tcsetattr(&port, OptionalActions::Now, &line)?;
    let until = tokio::time::Instant::now() + time;
    let mut text = Vec::new();
    while tokio::time::Instant::now() < until && text.len() < SERIAL_TEXT_MAX {
        let mut buf = [0; 256];
        match rustix::io::read(&port, &mut buf) {
            Ok(n) if n > 0 => text.extend_from_slice(buf.get(..n).unwrap_or_default()),
            Ok(_) | Err(rustix::io::Errno::AGAIN) => tokio::time::sleep(SERIAL_LOOK_EVERY).await,
            Err(e) => return Err(e.into()),
        }
    }
    Ok(String::from_utf8_lossy(&text).into_owned())
}

#[cfg(not(target_os = "linux"))]
async fn serial_text(_path: &str, _time: Duration) -> std::io::Result<String> {
    Err(std::io::Error::other("read on Linux only"))
}

async fn http(device: [u8; 4], ask: HttpAsk) -> std::io::Result<HttpAnswer> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut link =
        tokio::net::TcpStream::connect((Ipv4Addr::from(device), portwright_board::net::HTTP_PORT))
            .await?;
    link.write_all(request(device, ask).as_bytes()).await?;
    let mut answer = Vec::new();
    link.take(HTTP_ANSWER_MAX).read_to_end(&mut answer).await?;
    parse_answer(&answer).ok_or_else(|| std::io::Error::other("the answer is not HTTP"))
}

/// The request's text.
fn request(device: [u8; 4], ask: HttpAsk) -> String {
    let [a, b, c, d] = device;
    let host = format!("Host: {a}.{b}.{c}.{d}\r\n");
    match ask {
        HttpAsk::Page => format!("GET / HTTP/1.1\r\n{host}Connection: close\r\n\r\n"),
        // the key is the example of RFC 6455; the origin is a name reserved for examples
        HttpAsk::ForeignWebSocket => format!(
            "GET {} HTTP/1.1\r\n{host}Origin: http://example.com\r\nUpgrade: websocket\r\n\
             Connection: Upgrade\r\nSec-WebSocket-Version: 13\r\n\
             Sec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
            portwright_board::net::http::WS_PATH
        ),
    }
}

fn parse_answer(answer: &[u8]) -> Option<HttpAnswer> {
    let head_len = answer.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
    let head = std::str::from_utf8(answer.get(..head_len)?).ok()?;
    let status = head
        .strip_prefix("HTTP/1.1 ")?
        .split_whitespace()
        .next()?
        .parse()
        .ok()?;
    Some(HttpAnswer {
        status,
        body_len: answer.len() - head_len,
    })
}

/// Reads `/proc/net/route`: whether the interface that reaches `device` also has the default route. `None` when no
/// interface reaches it.
fn default_route_in(table: &str, device: [u8; 4]) -> Option<bool> {
    // addresses are hex of the network-order word read in the machine's order
    let device = u32::from_ne_bytes(device);
    let rows: Vec<(&str, u32, u32)> = table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let f: Vec<&str> = line.split_whitespace().collect();
            let hex = |i: usize| u32::from_str_radix(f.get(i)?, 16).ok();
            Some((*f.first()?, hex(1)?, hex(7)?))
        })
        .collect();
    let (interface, ..) = rows
        .iter()
        .find(|(_, dest, mask)| *mask != 0 && device & mask == *dest)?;
    Some(
        rows.iter()
            .any(|(i, dest, mask)| i == interface && *dest == 0 && *mask == 0),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `/proc/net/route` of a PC with a router on enp1s0 and a dongle on usb0.
    fn table(dongle_default: bool) -> String {
        let hex = |a: [u8; 4]| format!("{:08X}", u32::from_ne_bytes(a));
        let row = |i: &str, dest, mask| {
            format!(
                "{i}\t{}\t0\t1\t0\t0\t0\t{}\t0\t0\t0\n",
                hex(dest),
                hex(mask)
            )
        };
        let mut t = "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\n".to_owned();
        t += &row("enp1s0", [0; 4], [0; 4]);
        t += &row("enp1s0", [192, 168, 1, 0], [255, 255, 255, 0]);
        t += &row("usb0", [10, 101, 7, 0], [255, 255, 255, 252]);
        if dongle_default {
            t += &row("usb0", [0; 4], [0; 4]);
        }
        t
    }

    #[test]
    fn the_default_route_is_looked_up_on_the_dongles_interface() {
        let dongle = [10, 101, 7, 1];
        assert_eq!(default_route_in(&table(false), dongle), Some(false));
        assert_eq!(default_route_in(&table(true), dongle), Some(true));
        assert_eq!(default_route_in(&table(false), [10, 9, 9, 1]), None);
    }

    #[test]
    fn the_firmwares_server_refuses_the_foreign_websocket_and_serves_the_page() {
        use portwright_board::net::http::{Action, Head, Refusal};
        let device = [10, 101, 7, 1];
        let decide = |ask| {
            let mut head = Head::new();
            let (_, request) = head.feed(request(device, ask).as_bytes()).unwrap();
            request.unwrap().decide(device)
        };
        assert!(matches!(decide(HttpAsk::Page), Ok(Action::Page { .. })));
        assert_eq!(
            decide(HttpAsk::ForeignWebSocket).unwrap_err(),
            Refusal::Forbidden
        );
        let answer = parse_answer(Refusal::Forbidden.response()).unwrap();
        assert_eq!((answer.status, answer.body_len), (403, 0));
    }
}
