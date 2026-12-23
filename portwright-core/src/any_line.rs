//! A dongle whatever wire line its `portwright_api` is on (CLI-66).
//!
//! [Dongle] talks through the client generated from this build's `portwright_api`, and link setup refuses a firmware
//! on another wire line ([Error::WireLine]). [AnyLine] connects with WireWeaver's dynamic client instead: it reads
//! the firmware's API from its introspection data and reaches the device contract by path (`device.firmware`,
//! `device.uid`, `device.boot`), which every line has. That is what a firmware update needs, so an update never
//! depends on the line the dongle runs.

use std::fmt;
use std::sync::Arc;

use serde::Serialize;
use wire_weaver::ww_version::WireVersion;
use wire_weaver_client::ww_self::{ApiBundleOwned, FieldsValueOwned, ValueOwned};
use wire_weaver_client::{ClientConfig, DeviceApiInfo, DynClient, DynResource};

use crate::device::DeviceEntry;
use crate::error::{WireLine, version_triplet};
use crate::lock::{DongleLock, LockOptions};
use crate::update::FirmwareVersion;
use crate::variant::FirmwareVariant;
use crate::{Error, Result};
use portwright_board::boot::image::PageInfo;

pub use portwright_api_host::line::HOST_LINE_SINCE;

/// A firmware's wire line compared with this host's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Line {
    /// This host's line: [crate::Dongle] connects.
    ThisHost,
    /// An older line: a firmware update brings the dongle to this host's line.
    Older,
    /// A newer line: the dongle needs a newer host.
    Newer,
}

impl Line {
    /// `this_host`, `older` or `newer`: the name in JSON output.
    pub fn as_str(self) -> &'static str {
        match self {
            Line::ThisHost => "this_host",
            Line::Older => "older",
            Line::Newer => "newer",
        }
    }

    /// The line of `wire` (`None`: a firmware from before wire versions) next to this host's.
    pub fn of(wire: Option<WireVersion>) -> Line {
        let host = portwright_api::PORTWRIGHT_API_WIRE_VERSION.line.0;
        match wire.map(|w| w.line.0) {
            None => Line::Older,
            Some(line) if line < host => Line::Older,
            Some(line) if line > host => Line::Newer,
            Some(_) => Line::ThisHost,
        }
    }

    /// The line of a firmware that reports `portwright_api` `version` (`0.9.0`) in its USB descriptors, `None` when
    /// it doesn't parse. A version from [HOST_LINE_SINCE] on is taken as this host's line until a connect says
    /// otherwise: the descriptors carry no wire version.
    pub fn from_descriptor(version: &str) -> Option<Line> {
        let mut parts = version.split('.').map(str::parse::<u32>);
        let (Some(Ok(major)), Some(Ok(minor)), Some(Ok(patch))) =
            (parts.next(), parts.next(), parts.next())
        else {
            return None;
        };
        let since = HOST_LINE_SINCE;
        let since = (since.major.0, since.minor.0, since.patch.0);
        Some(if (major, minor, patch) < since {
            Line::Older
        } else {
            Line::ThisHost
        })
    }
}

/// The `portwright_api` a connected firmware speaks, from link setup.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct ApiLine {
    /// `0.9.0`
    pub version: String,
    /// `w2.2`, `None` from a firmware built before wire versions.
    pub wire: Option<String>,
    /// That wire line next to this host's.
    pub line: Line,
}

impl ApiLine {
    fn from_info(info: &DeviceApiInfo) -> ApiLine {
        ApiLine {
            version: version_triplet(&info.user_api_version.version),
            wire: info.user_api_wire.map(|w| w.to_string()),
            line: Line::of(info.user_api_wire),
        }
    }
}

impl fmt::Display for ApiLine {
    /// `portwright_api 0.9.0 (wire w2.2)`
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "portwright_api {}", self.version)?;
        match &self.wire {
            Some(wire) => write!(f, " (wire {wire})"),
            None => f.write_str(" (no wire version)"),
        }
    }
}

impl crate::Dongle {
    /// The `portwright_api` the firmware speaks: always this host's line, which link setup checked.
    pub fn api(&self) -> ApiLine {
        ApiLine::from_info(&self.client.cmd.device_api_info())
    }
}

/// A dongle connected through the dynamic client, on any wire line: the device contract a firmware update needs.
pub struct AnyLine {
    client: DynClient,
    root: DynResource,
    entry: DeviceEntry,
    api: ApiLine,
    /// The shared host lock (CORE-8), held for as long as the dongle is open.
    _lock: Option<DongleLock>,
}

impl AnyLine {
    /// Opens a listed dongle, whatever line its firmware is on.
    pub async fn open_entry(entry: DeviceEntry) -> Result<AnyLine> {
        let client = DynClient::from_config(entry.connect.configure(ClientConfig::new()))
            .connect()
            .await
            .map_err(|e| Error::connect(&entry.location, e))?;
        let api = ApiLine::from_info(&client.device_api_info());
        let Some(introspect) = client.device_introspect() else {
            let _closed = client.disconnect().asynch().await;
            return Err(Error::Incompatible(format!(
                "{api}: the firmware sent no introspection data, so its API can't be read"
            )));
        };
        let bundle: Arc<ApiBundleOwned> = introspect.api_bundle.clone();
        Ok(AnyLine {
            client,
            root: DynResource::root(bundle),
            entry,
            api,
            _lock: None,
        })
    }

    /// Opens a listed dongle under the host lock, see [crate::Dongle::open_with].
    pub async fn open_entry_with(entry: DeviceEntry, lock: &LockOptions) -> Result<AnyLine> {
        let held = DongleLock::acquire_shared(&entry, lock).await?;
        let mut dongle = AnyLine::open_entry(entry).await?;
        dongle._lock = held;
        Ok(dongle)
    }

    /// Where this dongle was found.
    pub fn entry(&self) -> &DeviceEntry {
        &self.entry
    }

    /// The `portwright_api` the firmware speaks.
    pub fn api(&self) -> &ApiLine {
        &self.api
    }

    /// Why this host's client would be refused, from the firmware's link setup: `None` on this host's line.
    pub(crate) fn wire_line(&self) -> Option<WireLine> {
        let info = self.client.device_api_info();
        (Line::of(info.user_api_wire) != Line::ThisHost).then(|| WireLine {
            device_version: version_triplet(&info.user_api_version.version),
            device_wire: info.user_api_wire,
            host_wire: portwright_api::PORTWRIGHT_API_WIRE_VERSION,
        })
    }

    /// The item at `path` (`device.boot.reboot`), [Error::Unimplemented] when the firmware's API has none.
    fn item(&self, path: &str) -> Result<DynResource> {
        path.split('.')
            .try_fold(self.root.clone(), |r, name| r.child(name))
            .map_err(|_absent| Error::Unimplemented { item: path.into() })
    }

    async fn read(&self, path: &str) -> Result<ValueOwned> {
        self.item(path)?
            .read(self.client.cmd())
            .await
            .map_err(|e| Error::client(path, e))
    }

    /// The running firmware's name, version, variant and build (`device.firmware.FIRMWARE`).
    pub async fn firmware_version(&self) -> Result<FirmwareVersion> {
        const PATH: &str = "device.firmware.FIRMWARE";
        let value = self.read(PATH).await?;
        let version = firmware_version(&value).ok_or_else(|| unexpected(PATH, &value))?;
        Ok(FirmwareVersion {
            variant: self.firmware_variant().await?,
            ..version
        })
    }

    /// The chip UID as hex (`device.uid.IDS`, the first id).
    pub async fn uid(&self) -> Result<String> {
        const PATH: &str = "device.uid.IDS";
        let value = self.read(PATH).await?;
        let ValueOwned::Vec(ids) = &value else {
            return Err(unexpected(PATH, &value));
        };
        match ids.first() {
            None => Ok(String::new()),
            Some(id) => field(id, "value")
                .and_then(bytes)
                .map(|b| crate::levels::hex(&b))
                .ok_or_else(|| unexpected(PATH, &value)),
        }
    }

    /// The board revision (`device.board`), `None` from a firmware whose API has no board item.
    pub async fn board_revision(&self) -> Result<Option<String>> {
        const PATH: &str = "device.board.BOARD";
        let value = match self.read(PATH).await {
            Ok(value) => value,
            Err(Error::Unimplemented { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        field(&value, "revision")
            .and_then(text)
            .map(Some)
            .ok_or_else(|| unexpected(PATH, &value))
    }

    /// The boot page of the board (`device.boot_page`), `None` when it has none: a firmware of a release before it.
    pub async fn boot_page(&self) -> Result<Option<PageInfo>> {
        const PATH: &str = "device.boot_page";
        let value = match self.read(PATH).await {
            Ok(value) => value,
            Err(Error::Unimplemented { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        let part = |name| {
            let n = field(&value, name).and_then(number)?;
            u16::try_from(n).ok()
        };
        match (part("layout"), part("version")) {
            (Some(layout), Some(version)) => Ok(Some(PageInfo { layout, version })),
            _ => Err(unexpected(PATH, &value)),
        }
    }

    /// Which firmware of the release runs (`device.firmware_variant`), `None` from one that does not tell.
    pub async fn firmware_variant(&self) -> Result<Option<FirmwareVariant>> {
        const PATH: &str = "device.firmware_variant";
        let value = match self.read(PATH).await {
            Ok(value) => value,
            Err(Error::Unimplemented { .. }) => return Ok(None),
            Err(e) => return Err(e),
        };
        let variant = match inner(&value) {
            ValueOwned::Enum { variant, .. } => variant,
            _ => return Err(unexpected(PATH, &value)),
        };
        FirmwareVariant::from_name(&variant.to_lowercase())
            .map(Some)
            .ok_or_else(crate::variant::unknown)
    }

    /// `device.boot.reboot(target)`: [ww_dfu::BootTarget::Updater] starts the STM32 ROM bootloader.
    pub async fn reboot(&self, target: ww_dfu::BootTarget) -> Result<()> {
        const PATH: &str = "device.boot.reboot";
        const ITEM: &str = "BootControl::reboot";
        let variant = match target {
            ww_dfu::BootTarget::App => "App",
            ww_dfu::BootTarget::Updater => "Updater",
        };
        let arg = ValueOwned::Enum {
            variant: variant.into(),
            fields: FieldsValueOwned::Unit,
        };
        let answer = self
            .item(PATH)?
            .call(self.client.cmd(), &[arg])
            .await
            .map_err(|e| Error::client(ITEM, e))?;
        match answer {
            Some(ValueOwned::Result(Ok(_))) | None => Ok(()),
            Some(ValueOwned::Result(Err(e))) if names_variant(&e, "Unsupported") => {
                Err(Error::Unimplemented { item: ITEM.into() })
            }
            Some(ValueOwned::Result(Err(e))) => Err(Error::Link(format!("{ITEM} refused: {e:?}"))),
            Some(other) => Err(unexpected(PATH, &other)),
        }
    }

    /// Closes the link, see [crate::Dongle::close].
    pub async fn close(self) -> Result<()> {
        self.client
            .disconnect()
            .asynch()
            .await
            .map_err(|e| Error::client("disconnect", e))
    }
}

fn unexpected(path: &str, value: &ValueOwned) -> Error {
    Error::Incompatible(format!("{path}: unexpected value {value:?}"))
}

/// The field `name` of a struct value.
fn field<'v>(v: &'v ValueOwned, name: &str) -> Option<&'v ValueOwned> {
    let ValueOwned::Struct {
        fields: FieldsValueOwned::Named(fields),
    } = v
    else {
        return None;
    };
    fields.iter().find(|(n, _)| n == name).map(|(_, v)| v)
}

/// The one field of a struct of one field (a bounded string or vector), or `v` itself.
fn inner(v: &ValueOwned) -> &ValueOwned {
    match v {
        ValueOwned::Struct {
            fields: FieldsValueOwned::Unnamed(f),
        } if f.len() == 1 => inner(&f[0]),
        ValueOwned::Struct {
            fields: FieldsValueOwned::Named(f),
        } if f.len() == 1 => inner(&f[0].1),
        v => v,
    }
}

fn text(v: &ValueOwned) -> Option<String> {
    match inner(v) {
        ValueOwned::String(s) => Some(s.clone()),
        _ => None,
    }
}

fn number(v: &ValueOwned) -> Option<u64> {
    match inner(v) {
        ValueOwned::Numeric(n) => n.to_i128().and_then(|n| u64::try_from(n).ok()),
        _ => None,
    }
}

fn bytes(v: &ValueOwned) -> Option<Vec<u8>> {
    match inner(v) {
        ValueOwned::Vec(items) | ValueOwned::Array(items) => items
            .iter()
            .map(|b| number(b).and_then(|n| u8::try_from(n).ok()))
            .collect(),
        _ => None,
    }
}

/// An enum value (or an error wrapping one) with the variant `name`.
fn names_variant(v: &ValueOwned, name: &str) -> bool {
    match v {
        ValueOwned::Enum { variant, fields } => {
            variant == name
                || match fields {
                    FieldsValueOwned::Unnamed(f) => f.iter().any(|v| names_variant(v, name)),
                    FieldsValueOwned::Named(f) => f.iter().any(|(_, v)| names_variant(v, name)),
                    FieldsValueOwned::Unit => false,
                }
        }
        _ => false,
    }
}

/// A `ww_firmware_info::FirmwareSummary` read by field names, as [FirmwareVersion::from_summary] does from the typed
/// one.
fn firmware_version(v: &ValueOwned) -> Option<FirmwareVersion> {
    let version = field(v, "version")?;
    let part = |name| field(version, name).and_then(number);
    let (git, dirty) = match field(v, "git").map(inner) {
        Some(ValueOwned::Option(Some(git))) => {
            let commit = field(git, "commit").and_then(bytes)?;
            let dirty = matches!(field(git, "dirty"), Some(ValueOwned::Bool(true)));
            (Some(crate::update::short_commit(&commit)), dirty)
        }
        _ => (None, false),
    };
    let profile = match field(v, "profile")? {
        ValueOwned::Enum { variant, fields } => match (variant.as_str(), fields) {
            ("Other", FieldsValueOwned::Unnamed(f)) => f.first().and_then(text)?,
            (name, _) => name.to_lowercase(),
        },
        _ => return None,
    };
    Some(FirmwareVersion {
        name: text(field(v, "name")?)?,
        version: format!("{}.{}.{}", part("major")?, part("minor")?, part("patch")?),
        git,
        dirty,
        profile,
        variant: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_names_match_serde() {
        for line in [Line::ThisHost, Line::Older, Line::Newer] {
            assert_eq!(serde_json::to_value(line).unwrap(), line.as_str());
        }
    }

    #[test]
    fn host_line_since_is_the_first_version_of_this_line() {
        // tripwire: a new wire line of `portwright_api` moves HOST_LINE_SINCE to its first version
        assert_eq!(portwright_api::PORTWRIGHT_API_WIRE_VERSION.line.0, 4);
        let v = portwright_api::PORTWRIGHT_API_FULL_GID.version;
        let since = HOST_LINE_SINCE;
        assert!(
            (v.major.0, v.minor.0, v.patch.0) >= (since.major.0, since.minor.0, since.patch.0),
            "this build's portwright_api is older than HOST_LINE_SINCE"
        );
    }

    #[test]
    fn lines_from_descriptor_and_wire() {
        assert_eq!(Line::from_descriptor("0.9.0"), Some(Line::Older));
        assert_eq!(Line::from_descriptor("0.10.3"), Some(Line::Older));
        assert_eq!(Line::from_descriptor("0.11.0"), Some(Line::ThisHost));
        assert_eq!(Line::from_descriptor("0.11.3"), Some(Line::ThisHost));
        assert_eq!(Line::from_descriptor("garbage"), None);
        assert_eq!(Line::of(Some(WireVersion::new(3, 2))), Line::Older);
        assert_eq!(Line::of(None), Line::Older);
        assert_eq!(Line::of(Some(WireVersion::new(4, 7))), Line::ThisHost);
        assert_eq!(Line::of(Some(WireVersion::new(5, 0))), Line::Newer);
    }

    #[tokio::test]
    async fn reads_the_device_contract_by_path() {
        use crate::mock::MockDeviceExt as _;
        let mock = crate::mock::MockDevice::start("tests/any_line/contract");
        // the in-process device takes one link at a time
        let typed = mock.open().await.unwrap();
        let version = typed.device().firmware_version().await.unwrap();
        let uid = typed.device().uid().await.unwrap();
        typed.close().await.unwrap();

        let dongle = AnyLine::open_entry(mock.entry()).await.unwrap();
        assert_eq!(dongle.api().line, Line::ThisHost);
        assert_eq!(dongle.firmware_version().await.unwrap(), version);
        assert_eq!(dongle.uid().await.unwrap(), uid);
        assert_eq!(dongle.board_revision().await.unwrap().as_deref(), Some("B"));
        dongle.reboot(ww_dfu::BootTarget::Updater).await.unwrap();
        assert_eq!(
            mock.state().await.reboots,
            vec![ww_dfu::BootTarget::Updater]
        );
        dongle.close().await.unwrap();
    }
}
