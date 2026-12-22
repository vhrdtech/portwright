//! Device enumeration and selection (CORE-1).
//!
//! A Portwright is a USB device with VID:PID `c0de:cafe` whose WireWeaver API id (read from the USB descriptors, no
//! open needed) is `portwright_api`; other WireWeaver devices share the VID:PID. A [Selector] picks one of them by
//! index, serial number (the chip UID) or USB path; without one, the only connected dongle is taken.

use std::fmt;
use std::str::FromStr;
use std::sync::OnceLock;

use wire_weaver_client::{ClientConfig, ClientKind, ClientMeta, DeviceInfo};

use crate::any_line::{AnyLine, Line};
use crate::client::PortwrightClient;
use crate::lock::{DongleLock, LockOptions};
use crate::{Error, Result};

/// USB VID:PID of WireWeaver devices, Portwright among them.
pub const USB_VID: u16 = 0xc0de;
pub const USB_PID: u16 = 0xcafe;
/// API crate name a Portwright reports in its USB descriptors.
pub const API_GID: &str = "portwright_api";

/// A connected dongle as seen on USB, before it is opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceEntry {
    /// Position in [list], sorted by USB path: stable while nothing is re-plugged.
    pub index: usize,
    /// USB serial number: the STM32 UID in hex.
    pub serial: String,
    /// USB path, `<bus>-<port>.<port>...` as in Linux sysfs, e.g. `3-1.2`.
    pub path: String,
    /// `portwright_api` version the firmware reports.
    pub api_version: Option<String>,
    /// User label from the descriptors, empty if not set.
    pub label: String,
    /// Where it is, as wire_weaver_client says (`usb 3-1.2 c0de:cafe`, `in_process sim/0`).
    pub location: String,
    pub(crate) connect: ConnectTo,
}

/// How to reach an entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ConnectTo {
    Usb {
        bus_id: String,
        port_chain: Vec<u8>,
    },
    #[cfg(feature = "mock")]
    InProcess(String),
}

impl ConnectTo {
    /// `c` set to reach this entry: its USB port, or the path of an in-process mock.
    pub(crate) fn configure(&self, c: ClientConfig) -> ClientConfig {
        embed_snapshots();
        match self {
            ConnectTo::Usb { bus_id, port_chain } => {
                let c = c.usb_port_chain(bus_id.clone(), port_chain.clone());
                match CLIENT_KIND.get().copied() {
                    Some(kind) => c.client_meta(ClientMeta::new().kind(kind)),
                    None => c,
                }
            }
            #[cfg(feature = "mock")]
            ConnectTo::InProcess(path) => {
                // the mock is built from this workspace: the embedded snapshots have all it leaves out, so no cache
                // in the home folder and no fetch over the network, which takes seconds in a fresh home
                static EMBEDDED: OnceLock<wire_weaver_client::snapshots::Resolver> =
                    OnceLock::new();
                let resolver = EMBEDDED
                    .get_or_init(|| wire_weaver_client::snapshots::Resolver::new().with_embedded());
                c.in_process_path(path.clone()).resolver(resolver)
            }
        }
    }
}

/// [Error::WireLine] for `entry`, whose USB descriptors name a `portwright_api` of an older wire line: the line and
/// wire version come from the firmware's link setup through the dynamic client, before this host's client is
/// refused there. `Ok` when the firmware is on this host's line after all (a listing from before an update).
async fn older_line(entry: &DeviceEntry) -> Result<()> {
    let any = AnyLine::open_entry(entry.clone()).await?;
    let line = any.wire_line();
    let _closed = any.close().await;
    line.map_or(Ok(()), |line| Err(Error::WireLine(line)))
}

/// The API snapshots of the crates in this build's `Cargo.lock`: the definitions a firmware leaves out of its
/// introspection (the stdlib traits of the tree), which the dynamic client of a firmware update ([crate::any_line])
/// needs, with nothing on disk and no network.
static SNAPSHOTS: ww_snapshots::Set = ww_api::snapshot_set!();

/// Registers [SNAPSHOTS] with every resolver of the process, once.
fn embed_snapshots() {
    // spirit-level: allow(static-interior-mutability) one registration per process, before the first connection
    static EMBEDDED: std::sync::Once = std::sync::Once::new();
    EMBEDDED.call_once(|| ww_snapshots::embed(&SNAPSHOTS));
}

impl DeviceEntry {
    /// The wire line of the `portwright_api` version the USB descriptors name, next to this host's; `None` without
    /// one. Decided before anything connects: this host's client can only connect on [Line::ThisHost].
    pub fn api_line(&self) -> Option<Line> {
        self.api_version.as_deref().and_then(Line::from_descriptor)
    }

    /// This entry as a listing now gives it: the `portwright_api` version of the descriptors follows the firmware,
    /// which an update changes. A USB entry is returned as it is (`list` reads the bus again); an in-process mock's
    /// names the API the mock serves now.
    pub async fn relisted(self) -> DeviceEntry {
        #[cfg(feature = "mock")]
        if let ConnectTo::InProcess(path) = &self.connect
            && self.api_version.is_some()
            && let Some(mock) = crate::mock::running(path)
        {
            let api_version = Some(mock.api_version().await);
            return DeviceEntry {
                api_version,
                ..self
            };
        }
        self
    }

    /// An entry for a WireWeaver device, `None` if it isn't a Portwright.
    fn from_info(info: &DeviceInfo) -> Option<Self> {
        let usb = info.usb.as_ref()?;
        let api = info.api.as_ref()?;
        if usb.vid != USB_VID || usb.pid != USB_PID || api.gid != API_GID {
            return None;
        }
        Some(DeviceEntry {
            index: 0,
            serial: info.serials.first().cloned().unwrap_or_default(),
            path: usb_path(&usb.bus_id, &usb.port_chain),
            api_version: Some(api.version.to_string()),
            label: info.user_label.clone(),
            location: info.location.clone(),
            connect: ConnectTo::Usb {
                bus_id: usb.bus_id.clone(),
                port_chain: usb.port_chain.clone(),
            },
        })
    }

    /// An in-process device (the mock), registered under `path`.
    #[cfg(feature = "mock")]
    pub fn in_process(path: &str) -> Self {
        DeviceEntry {
            index: 0,
            serial: String::new(),
            path: path.to_string(),
            api_version: None,
            label: String::new(),
            location: format!("in_process {path}"),
            connect: ConnectTo::InProcess(path.to_string()),
        }
    }

    /// An in-process device (a mock scene) shown as a dongle on a bench: `serial`, the USB path `usb_path` and the
    /// API version of this build, still reached under `path`.
    #[cfg(feature = "mock")]
    pub fn bench(path: &str, serial: &str, label: &str, usb_path: &str) -> Self {
        DeviceEntry {
            index: 0,
            serial: serial.to_owned(),
            path: usb_path.to_owned(),
            api_version: Some(crate::any_line::triplet(
                portwright_api::PORTWRIGHT_API_FULL_GID.version,
            )),
            label: label.to_owned(),
            location: format!("usb {usb_path} {USB_VID:04x}:{USB_PID:04x}"),
            connect: ConnectTo::InProcess(path.to_string()),
        }
    }
}

/// `5-1.2`: the bus without the leading zeros nusb keeps on Linux (`005`), as sysfs and `lsusb -t` write it.
pub(crate) fn usb_path(bus_id: &str, port_chain: &[u8]) -> String {
    let ports: Vec<String> = port_chain.iter().map(|p| p.to_string()).collect();
    format!("{}-{}", strip_zeros(bus_id), ports.join("."))
}

fn strip_zeros(n: &str) -> &str {
    match n.trim_start_matches('0') {
        "" if !n.is_empty() => "0",
        s => s,
    }
}

/// A path as typed (`005-1.2`, `5-1.2`) in the form of [DeviceEntry::path].
pub(crate) fn normalize_path(p: &str) -> String {
    match p.split_once('-') {
        Some((bus, ports)) => format!("{}-{ports}", strip_zeros(bus)),
        None => p.to_string(),
    }
}

/// Picks one dongle: by index in [list], serial number (or a unique prefix of it, any case), USB path or user
/// label (any case).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    Index(usize),
    /// A serial, or a unique prefix of one; when no serial matches, a label equal to it (`bench-1`).
    Serial(String),
    Path(String),
    Label(String),
}

impl FromStr for Selector {
    type Err = Error;

    /// `index:N`, `serial:S`, `path:P`, `label:L`, or without a prefix: a number below 1000 is an index,
    /// `<bus>-<ports>` a path, anything else a serial or, when no serial matches, a label.
    fn from_str(s: &str) -> Result<Self> {
        let s = s.trim();
        if let Some((kind, value)) = s.split_once(':') {
            return match kind {
                "index" => value
                    .parse()
                    .map(Selector::Index)
                    .map_err(|_| Error::NoDevice(format!("not an index: {value:?}"))),
                "serial" => Ok(Selector::Serial(value.to_string())),
                "path" => Ok(Selector::Path(value.to_string())),
                "label" => Ok(Selector::Label(value.to_string())),
                _ => Err(Error::NoDevice(format!(
                    "unknown selector kind {kind:?}, expected index:, serial:, path: or label:"
                ))),
            };
        }
        if s.is_empty() {
            return Err(Error::NoDevice("empty device selector".into()));
        }
        if s.len() <= 3
            && let Ok(index) = s.parse()
        {
            return Ok(Selector::Index(index));
        }
        if is_usb_path(s) {
            return Ok(Selector::Path(s.to_string()));
        }
        Ok(Selector::Serial(s.to_string()))
    }
}

/// `<bus>-<port>[.<port>...]`, bus and ports decimal.
fn is_usb_path(s: &str) -> bool {
    let Some((bus, ports)) = s.split_once('-') else {
        return false;
    };
    let decimal = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit());
    decimal(bus) && ports.split('.').all(decimal)
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Selector::Index(i) => write!(f, "index:{i}"),
            Selector::Serial(s) => write!(f, "serial:{s}"),
            Selector::Path(p) => write!(f, "path:{p}"),
            Selector::Label(l) => write!(f, "label:{l}"),
        }
    }
}

/// Connected dongles, sorted by USB path, without opening them. In a build with the `mock` feature,
/// `PORTWRIGHT_MOCK=SCENE` lists a mock with that scene instead ([crate::mock::scene::Scene], CORE-17).
pub async fn list() -> Result<Vec<DeviceEntry>> {
    #[cfg(feature = "mock")]
    if let Some(entry) = env_scene().await? {
        return Ok(vec![entry]);
    }
    let devices = wire_weaver_client::list_usb_devices()
        .await
        .map_err(|e| Error::Link(format!("listing USB devices: {e}")))?;
    Ok(entries(&devices))
}

/// The Portwright entries among `devices`, sorted by path and numbered.
fn entries(devices: &[DeviceInfo]) -> Vec<DeviceEntry> {
    let mut entries: Vec<DeviceEntry> = devices.iter().filter_map(DeviceEntry::from_info).collect();
    entries.sort_by_key(|e| path_key(&e.connect));
    for (index, entry) in entries.iter_mut().enumerate() {
        entry.index = index;
    }
    entries
}

fn path_key(c: &ConnectTo) -> (String, Vec<u8>) {
    match c {
        ConnectTo::Usb { bus_id, port_chain } => (bus_id.clone(), port_chain.clone()),
        #[cfg(feature = "mock")]
        ConnectTo::InProcess(path) => (path.clone(), vec![]),
    }
}

/// The mock `PORTWRIGHT_MOCK` names, as a dongle on a bench; `None` without the variable.
#[cfg(feature = "mock")]
async fn env_scene() -> Result<Option<DeviceEntry>> {
    use crate::mock::{MockDevice, scene::Scene};
    // one mock per process, so every command of a run (and a reopen) reaches the same scene
    static MOCK: OnceLock<MockDevice> = OnceLock::new();
    let Some(name) = std::env::var_os("PORTWRIGHT_MOCK").filter(|v| !v.is_empty()) else {
        return Ok(None);
    };
    let scene: Scene =
        name.to_string_lossy()
            .parse()
            .map_err(|e: crate::mock::scene::UnknownScene| {
                Error::NoDevice(format!("PORTWRIGHT_MOCK: {e}"))
            })?;
    let mock = MOCK.get_or_init(|| MockDevice::start_scene("env/portwright_mock", scene));
    Ok(Some(mock.bench_entry().await))
}

/// The entry `selector` picks from `entries`; without a selector the only one.
pub fn select<'e>(
    entries: &'e [DeviceEntry],
    selector: Option<&Selector>,
) -> Result<&'e DeviceEntry> {
    let Some(selector) = selector else {
        return match entries {
            [] => Err(Error::NoDevice("no Portwright connected".into())),
            [one] => Ok(one),
            many => Err(Error::NoDevice(format!(
                "{} Portwright connected, pick one with --device:{}",
                many.len(),
                describe(many)
            ))),
        };
    };
    let found: Vec<&DeviceEntry> = match selector {
        Selector::Index(i) => entries.iter().filter(|e| e.index == *i).collect(),
        Selector::Path(p) => {
            let p = normalize_path(p);
            entries.iter().filter(|e| e.path == p).collect()
        }
        Selector::Serial(s) => {
            let exact: Vec<_> = entries
                .iter()
                .filter(|e| e.serial.eq_ignore_ascii_case(s))
                .collect();
            if !exact.is_empty() {
                exact
            } else {
                let upper = s.to_ascii_uppercase();
                let prefixed: Vec<_> = entries
                    .iter()
                    .filter(|e| {
                        !upper.is_empty() && e.serial.to_ascii_uppercase().starts_with(&upper)
                    })
                    .collect();
                if prefixed.is_empty() {
                    by_label(entries, s)
                } else {
                    prefixed
                }
            }
        }
        Selector::Label(l) => by_label(entries, l),
    };
    match found.as_slice() {
        [one] => Ok(one),
        [] if entries.is_empty() => Err(Error::NoDevice(format!(
            "{selector}: no Portwright connected"
        ))),
        [] => Err(Error::NoDevice(format!(
            "{selector} matches none of the connected Portwright:{}",
            describe(entries)
        ))),
        many => Err(Error::NoDevice(format!(
            "{selector} matches {} Portwright, give more of the serial:{}",
            many.len(),
            describe(&many.iter().map(|e| (*e).clone()).collect::<Vec<_>>())
        ))),
    }
}

/// The entries whose label matches `pattern` (`*` any run of characters, `?` one character, any case), in order:
/// what `pw each` runs on. An empty label matches only a pattern that matches the empty text (`*`).
pub fn match_labels<'e>(entries: &'e [DeviceEntry], pattern: &str) -> Vec<&'e DeviceEntry> {
    entries
        .iter()
        .filter(|e| glob_matches(pattern, &e.label))
        .collect()
}

/// `text` matches the glob `pattern`, any case.
fn glob_matches(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    // two pointers, backtracking to the last `*`
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// One node of the USB tree of [tree]: a bus, a hub port or a dongle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    /// The USB path up to this node (`3`, `3-1`, `3-1.2`).
    pub path: String,
    /// The dongle at this node; `None` for a bus or a hub port with only dongles further down.
    pub dongle: Option<DeviceEntry>,
    pub children: Vec<TreeNode>,
}

/// The dongles by bus, hub and port: every USB path `<bus>-<port>.<port>...` is a walk from its bus down the ports,
/// so a dongle behind a hub sits under the hub's own node. A path that is not a USB path (the in-process mocks) is a
/// bus of its own. Buses and ports are in numeric order.
pub fn tree(entries: &[DeviceEntry]) -> Vec<TreeNode> {
    let mut roots: Vec<TreeNode> = Vec::new();
    for e in entries {
        let (bus, ports) = e.path.split_once('-').unwrap_or((e.path.as_str(), ""));
        let mut chain = vec![bus.to_owned()];
        chain.extend(
            ports
                .split('.')
                .filter(|p| !p.is_empty())
                .map(str::to_owned),
        );
        let mut level = &mut roots;
        let mut path = String::new();
        for (i, part) in chain.iter().enumerate() {
            path = match i {
                0 => part.clone(),
                1 => format!("{path}-{part}"),
                _ => format!("{path}.{part}"),
            };
            let at = match level.iter().position(|n| n.path == path) {
                Some(at) => at,
                None => {
                    level.push(TreeNode {
                        path: path.clone(),
                        dongle: None,
                        children: vec![],
                    });
                    level.len() - 1
                }
            };
            if i + 1 == chain.len() {
                level[at].dongle = Some(e.clone());
            }
            level = &mut level[at].children;
        }
    }
    sort_nodes(&mut roots);
    roots
}

fn sort_nodes(nodes: &mut [TreeNode]) {
    let key = |n: &TreeNode| {
        n.path
            .rsplit(['-', '.'])
            .next()
            .and_then(|p| p.parse::<u32>().ok())
            .unwrap_or(u32::MAX)
    };
    nodes.sort_by_key(|n| (key(n), n.path.clone()));
    for n in nodes {
        sort_nodes(&mut n.children);
    }
}

/// Entries whose label is `label`, any case; an empty label matches none.
fn by_label<'e>(entries: &'e [DeviceEntry], label: &str) -> Vec<&'e DeviceEntry> {
    entries
        .iter()
        .filter(|e| !label.is_empty() && e.label.eq_ignore_ascii_case(label))
        .collect()
}

fn describe(entries: &[DeviceEntry]) -> String {
    entries
        .iter()
        .map(|e| {
            let label = if e.label.is_empty() {
                String::new()
            } else {
                format!(" label {:?}", e.label)
            };
            format!("\n  {} {} serial {}{label}", e.index, e.path, e.serial)
        })
        .collect()
}

/// The kind of program this process is, set once by it: what wire_weaver_client sends to the dongle and the ww hub
/// on [Dongle::open]. Unset, it guesses `Cli` only under an interactive shell, so under `watch` (whose shell execs
/// the command) a `pw` would refuse to hand the dongle to the hub when another program asks for it.
static CLIENT_KIND: OnceLock<ClientKind> = OnceLock::new();

/// Sets this process's [ClientKind] for every dongle it opens; the first call wins. `pw` sets `Cli`, so it hands a
/// dongle it holds to the ww hub when another program asks for it.
pub fn set_client_kind(kind: ClientKind) {
    CLIENT_KIND.get_or_init(|| kind);
}

/// A connected dongle: the levels of the API tree through [Dongle::plug], [Dongle::meter], ... (see
/// [crate::levels]), the generated client through [Dongle::client].
pub struct Dongle {
    pub(crate) client: PortwrightClient,
    entry: DeviceEntry,
    /// The shared host lock (CORE-8), held for as long as the dongle is open.
    _lock: Option<DongleLock>,
}

impl Dongle {
    /// Lists, selects and opens a dongle.
    pub async fn open(selector: Option<&Selector>) -> Result<Dongle> {
        let entries = list().await?;
        let entry = select(&entries, selector)?;
        Dongle::open_entry(entry.clone()).await
    }

    /// Lists, selects and opens a dongle under the host lock (CORE-8): waits up to `lock.wait` while a job holds it, then
    /// fails with [Error::Locked].
    pub async fn open_with(selector: Option<&Selector>, lock: &LockOptions) -> Result<Dongle> {
        let entries = list().await?;
        let entry = select(&entries, selector)?;
        Dongle::open_entry_with(entry.clone(), lock).await
    }

    /// Opens a listed dongle under the host lock, see [Dongle::open_with].
    pub async fn open_entry_with(entry: DeviceEntry, lock: &LockOptions) -> Result<Dongle> {
        let held = DongleLock::acquire_shared(&entry, lock).await?;
        let mut dongle = Dongle::open_entry(entry).await?;
        dongle._lock = held;
        Ok(dongle)
    }

    /// Opens a listed dongle. Link setup checks the firmware's wire line: one on another line than this host's is
    /// refused with [Error::WireLine]; [crate::any_line::AnyLine] reaches it for a firmware update.
    pub async fn open_entry(entry: DeviceEntry) -> Result<Dongle> {
        let connect = entry.connect.clone();
        if entry.api_line() == Some(Line::Older) {
            older_line(&entry).await?;
        }
        #[cfg_attr(
            not(feature = "mock"),
            expect(unused_mut, reason = "only a mock sets the pace")
        )]
        let mut client = PortwrightClient::config(move |c| connect.configure(c))
            .connect()
            .await
            .map_err(|e| Error::connect(&entry.location, e))?;
        #[cfg(feature = "mock")]
        if let ConnectTo::InProcess(path) = &entry.connect {
            client.pace = crate::paced::Pace::of(path, &client.cmd);
        }
        Ok(Dongle {
            client,
            entry,
            _lock: None,
        })
    }

    /// Where this dongle was found.
    pub fn entry(&self) -> &DeviceEntry {
        &self.entry
    }

    /// The generated client, for what the facade doesn't cover.
    pub fn client(&self) -> &PortwrightClient {
        &self.client
    }

    /// Closes the link. Returns once the connection's tasks have ended (wire_weaver_client's `disconnect`), so a
    /// runtime dropped right after has nothing left to wind down (CLI-64).
    pub async fn close(self) -> Result<()> {
        self.client
            .disconnect()
            .asynch()
            .await
            .map_err(|e| Error::client("disconnect", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(index: usize, serial: &str, path: &str) -> DeviceEntry {
        DeviceEntry {
            index,
            serial: serial.into(),
            path: path.into(),
            api_version: Some("0.2.0".into()),
            label: String::new(),
            location: format!("usb {path}"),
            connect: ConnectTo::Usb {
                bus_id: "3".into(),
                port_chain: vec![1, index as u8],
            },
        }
    }

    fn two() -> Vec<DeviceEntry> {
        vec![
            entry(0, "0049002A3133510B37363436", "3-1.1"),
            entry(1, "0049002A3133510B99999999", "3-1.2"),
        ]
    }

    #[test]
    fn selector_parsing() {
        assert_eq!("0".parse::<Selector>().unwrap(), Selector::Index(0));
        assert_eq!("12".parse::<Selector>().unwrap(), Selector::Index(12));
        assert_eq!(
            "3-1.2".parse::<Selector>().unwrap(),
            Selector::Path("3-1.2".into())
        );
        assert_eq!(
            "1-4".parse::<Selector>().unwrap(),
            Selector::Path("1-4".into())
        );
        assert_eq!(
            "0049002A3133".parse::<Selector>().unwrap(),
            Selector::Serial("0049002A3133".into())
        );
        assert_eq!(
            "serial:12".parse::<Selector>().unwrap(),
            Selector::Serial("12".into())
        );
        assert_eq!("index:7".parse::<Selector>().unwrap(), Selector::Index(7));
        assert_eq!(
            "path:2-3".parse::<Selector>().unwrap(),
            Selector::Path("2-3".into())
        );
        assert!("index:x".parse::<Selector>().is_err());
        assert!("bogus:x".parse::<Selector>().is_err());
        assert!("".parse::<Selector>().is_err());
        // a long number is a serial, not an index
        assert_eq!(
            "12345".parse::<Selector>().unwrap(),
            Selector::Serial("12345".into())
        );
    }

    #[test]
    fn auto_select_only_when_one() {
        assert!(matches!(select(&[], None), Err(Error::NoDevice(_))));
        let one = vec![entry(0, "AB", "3-1")];
        assert_eq!(select(&one, None).unwrap().serial, "AB");
        let Err(Error::NoDevice(msg)) = select(&two(), None) else {
            panic!("two dongles must not auto-select");
        };
        assert!(msg.contains("--device"), "{msg}");
        assert!(msg.contains("3-1.2"), "{msg}");
    }

    #[test]
    fn select_by_index_path_serial() {
        let e = two();
        assert_eq!(select(&e, Some(&Selector::Index(1))).unwrap().path, "3-1.2");
        assert_eq!(
            select(&e, Some(&Selector::Path("3-1.1".into())))
                .unwrap()
                .index,
            0
        );
        let s = Selector::Serial("0049002a3133510b37363436".into());
        assert_eq!(select(&e, Some(&s)).unwrap().index, 0, "serial in any case");
        let s = Selector::Serial("0049002A3133510B9".into());
        assert_eq!(select(&e, Some(&s)).unwrap().index, 1, "unique prefix");
        let s = Selector::Serial("0049002A".into());
        assert!(matches!(select(&e, Some(&s)), Err(Error::NoDevice(m)) if m.contains("matches 2")));
        assert!(select(&e, Some(&Selector::Index(5))).is_err());
        assert!(select(&e, Some(&Selector::Path("9-9".into()))).is_err());
    }

    #[test]
    fn glob_on_labels() {
        for (pattern, text, yes) in [
            ("bench-*", "Bench-12", true),
            ("bench-?", "bench-12", false),
            ("*", "", true),
            ("bench-*", "", false),
            ("a*b*c", "axxbyyc", true),
            ("a*b*c", "axxbyy", false),
            ("", "", true),
            ("*-1", "rack-1", true),
        ] {
            assert_eq!(glob_matches(pattern, text), yes, "{pattern} on {text}");
        }
    }

    #[test]
    fn tree_by_hub_and_port() {
        let mut e = Vec::new();
        for path in ["3-1.2", "3-1.10", "5-2", "3-1.2.4"] {
            let mut entry = entry(e.len(), "", path);
            entry.label = path.replace(['-', '.'], "_");
            e.push(entry);
        }
        let t = tree(&e);
        assert_eq!(
            t.iter().map(|n| n.path.as_str()).collect::<Vec<_>>(),
            ["3", "5"]
        );
        let hub = &t[0].children[0];
        assert_eq!(hub.path, "3-1");
        assert!(hub.dongle.is_none());
        assert_eq!(
            hub.children
                .iter()
                .map(|n| n.path.as_str())
                .collect::<Vec<_>>(),
            ["3-1.2", "3-1.10"],
            "ports in numeric order"
        );
        assert_eq!(hub.children[0].dongle.as_ref().unwrap().label, "3_1_2");
        assert_eq!(hub.children[0].children[0].path, "3-1.2.4");
        assert_eq!(t[1].children[0].dongle.as_ref().unwrap().path, "5-2");
    }

    #[test]
    fn select_by_label() {
        let mut e = two();
        e[1].label = "bench-1".into();
        assert_eq!(
            "label:bench-1".parse::<Selector>().unwrap(),
            Selector::Label("bench-1".into())
        );
        let l = Selector::Label("Bench-1".into());
        assert_eq!(select(&e, Some(&l)).unwrap().index, 1, "label in any case");
        // without a prefix: a serial first, a label when no serial matches
        let s: Selector = "bench-1".parse().unwrap();
        assert_eq!(select(&e, Some(&s)).unwrap().index, 1);
        e[0].label = "0049002A".into();
        let s = Selector::Serial("0049002A".into());
        assert!(
            matches!(select(&e, Some(&s)), Err(Error::NoDevice(m)) if m.contains("matches 2")),
            "a serial prefix wins over a label"
        );
        assert!(select(&e, Some(&Selector::Label(String::new()))).is_err());
        assert!(select(&e, Some(&Selector::Label("nope".into()))).is_err());
    }

    fn info(vid: u16, gid: &str, serial: &str, ports: Vec<u8>) -> DeviceInfo {
        DeviceInfo {
            location: format!("usb 3-{ports:?}"),
            manufacturer: "vhrd.tech".into(),
            product: "Portwright".into(),
            serials: vec![serial.into()],
            user_label: String::new(),
            api: Some(wire_weaver_client::ApiInfo {
                gid: gid.into(),
                version: "0.2.0".parse().unwrap(),
                signature: wire_weaver_client::ww_version::ApiHashOwned { hash: vec![] },
            }),
            usb: Some(wire_weaver_client::UsbLocation {
                bus_id: "003".into(),
                port_chain: ports,
                vid,
                pid: USB_PID,
            }),
        }
    }

    #[test]
    fn only_portwright_listed_sorted_by_path() {
        let devices = vec![
            info(USB_VID, API_GID, "B", vec![1, 3]),
            info(USB_VID, "report_api", "X", vec![1, 1]),
            info(0x1234, API_GID, "Y", vec![1, 2]),
            info(USB_VID, API_GID, "A", vec![1, 2]),
        ];
        let e = entries(&devices);
        assert_eq!(e.len(), 2);
        assert_eq!(
            (e[0].index, e[0].serial.as_str(), e[0].path.as_str()),
            (0, "A", "3-1.2")
        );
        assert_eq!(
            (e[1].index, e[1].serial.as_str(), e[1].path.as_str()),
            (1, "B", "3-1.3")
        );
        assert_eq!(e[0].api_version.as_deref(), Some("0.2.0"));
    }
}
