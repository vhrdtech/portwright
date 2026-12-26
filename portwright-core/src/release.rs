//! Firmware releases (CLI-60): the latest release's firmware image, downloaded and checked before anything is written.
//!
//! Every release on GitHub (`vhrdtech/portwright`) carries two firmwares, `standard` and `lab` ([crate::variant]). Each
//! is an ELF `portwright-fw-VARIANT-X.Y.Z.elf` with its SHA-256 in `sha256sum` format as `.elf.sha256` (PKG-14) and its
//! signature as `.elf.minisig` (CLI-61). [download] fetches the three files of one, compares the SHA-256, checks the
//! signature and only then parses the image, which must say the release's version and the variant itself. After any
//! failure nothing reaches the dongle.
//!
//! What is trusted: the keys in [crate::signature::RELEASE_KEYS]. The checksum tells a corrupted or cut download from a
//! forged one. TLS to GitHub (rustls with ring and the Mozilla roots of `webpki-roots`, HTTPS only, redirects too) and
//! the repository [GITHUB_REPO], a constant of the build and not a setting, stand in front of that: a config file cannot
//! point a download elsewhere.

use std::fmt;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::image::FirmwareImage;
use crate::signature::{
    self, RELEASE_KEYS, REVISION, ReleaseKey, SIGNATURE_SIZE_MAX_BYTES, SIGNATURE_SUFFIX,
    SignatureError,
};
use crate::update::FirmwareVersion;
use crate::variant::FirmwareVariant;

/// The repository whose releases carry the firmware.
pub const GITHUB_REPO: &str = "vhrdtech/portwright";

/// Biggest release listing read from the GitHub API.
pub const LISTING_SIZE_MAX_BYTES: u64 = 1024 * 1024;
/// Biggest checksum file read.
pub const CHECKSUM_SIZE_MAX_BYTES: u64 = 4096;
/// Biggest firmware ELF read: the image is under 512 KiB, the rest is debug info for `device log` and crash reports.
pub const ELF_SIZE_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Longest wait to connect to GitHub.
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// Longest wait between two reads of an answer.
pub const READ_TIMEOUT: Duration = Duration::from_secs(30);

/// Prefix and suffix of a firmware asset's name: `portwright-fw-lab-0.25.0.elf`.
const ELF_PREFIX: &str = "portwright-fw-";
const ELF_SUFFIX: &str = ".elf";
const CHECKSUM_SUFFIX: &str = ".sha256";

/// The command that updates a dongle, for texts that name it: with a file while this build accepts no release key and
/// refuses every download.
pub const UPDATE_COMMAND: &str =
    command_of_a_build_with(RELEASE_KEYS, "pw fw update", "pw fw update FILE");
/// The command that writes a board in its bootloader, as [UPDATE_COMMAND].
pub const FIRST_FLASH_COMMAND: &str =
    command_of_a_build_with(RELEASE_KEYS, "pw fw first-flash", "pw fw first-flash FILE");

const fn command_of_a_build_with(
    keys: &[ReleaseKey],
    download: &'static str,
    file: &'static str,
) -> &'static str {
    if keys.is_empty() { file } else { download }
}

/// Why the latest firmware could not be found, fetched or trusted.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReleaseError {
    /// The host has no release source: an isolated test host.
    #[error("this host has no release source")]
    NoSource,
    /// The request failed: no network, DNS, TLS, an HTTP error status.
    #[error("could not fetch {url}")]
    Http {
        url: String,
        #[source]
        source: Box<dyn std::error::Error + Send + Sync>,
    },
    /// An answer was bigger than its limit.
    #[error("{url} is bigger than {max_bytes} bytes")]
    TooBig { url: String, max_bytes: u64 },
    /// The release listing is not the JSON GitHub sends.
    #[error("the release listing of {repo} could not be read")]
    Listing {
        repo: String,
        #[source]
        source: serde_json::Error,
    },
    /// The release lacks the firmware ELF of a variant in the tag's version, or its checksum file.
    #[error(
        "release {tag} has no {variant} firmware (`{ELF_PREFIX}{variant}-X.Y.Z{ELF_SUFFIX}` and its `{CHECKSUM_SUFFIX}`)"
    )]
    NoFirmware {
        tag: String,
        variant: FirmwareVariant,
    },
    /// An asset's address is not a download of [GITHUB_REPO] over HTTPS.
    #[error("{url} is not a release download of {repo}")]
    ForeignUrl { url: String, repo: String },
    /// The checksum file is not one `sha256sum` line for the image.
    #[error("{name} is not one line `<64 hex digits>  {image}`")]
    ChecksumFile { name: String, image: String },
    /// The image's SHA-256 differs from the release's checksum file.
    #[error(
        "{name}: SHA-256 {actual} differs from the release's {expected}; nothing was written to the dongle"
    )]
    ChecksumMismatch {
        name: String,
        expected: String,
        actual: String,
    },
    /// The image is not signed by a key this build accepts, or cannot be checked (CLI-61).
    #[error("{name}")]
    Signature {
        name: String,
        #[source]
        source: SignatureError,
    },
    /// The image says it is another version than the release's, or none: an older build under a new name.
    #[error("{name} is not firmware {expected}: the image {}", image_says(.says.as_deref()))]
    ImageVersion {
        name: String,
        // boxed: the two versions would double the size of every core error
        expected: Box<semver::Version>,
        says: Option<Box<semver::Version>>,
    },
    /// The image says it is the other variant than its name, or none.
    #[error("{name} is not the {expected} firmware: the image {}", image_says_variant(*.says))]
    ImageVariant {
        name: String,
        expected: FirmwareVariant,
        says: Option<FirmwareVariant>,
    },
    /// The image passed the checks but is not a firmware ELF that fits the dongle's flash.
    #[error("{name}")]
    Image {
        name: String,
        #[source]
        source: Box<crate::Error>,
    },
}

fn image_says(version: Option<&semver::Version>) -> String {
    match version {
        Some(version) => format!("says it is version {version}"),
        None => "does not say its version".to_owned(),
    }
}

fn image_says_variant(variant: Option<FirmwareVariant>) -> String {
    match variant {
        Some(variant) => format!("says it is the {variant} firmware"),
        None => "does not say its variant".to_owned(),
    }
}

/// One file of a release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Asset {
    pub name: String,
    pub url: String,
    pub size_bytes: u64,
}

/// The files of one variant in a release.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FirmwareFiles {
    pub elf: Asset,
    pub checksum: Asset,
    /// The image's signature, `None` for a release that is not signed.
    pub signature: Option<Asset>,
}

/// The firmware of a release: its tag, the firmware's version and the files of both variants.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct FirmwareRelease {
    /// The release's tag, `v0.25.0`.
    pub tag: String,
    /// The firmware's version, from the tag. The image's name has the same one.
    pub version: semver::Version,
    pub standard: FirmwareFiles,
    pub lab: FirmwareFiles,
}

impl FirmwareRelease {
    /// The files of `variant`.
    pub fn files(&self, variant: FirmwareVariant) -> &FirmwareFiles {
        match variant {
            FirmwareVariant::Standard => &self.standard,
            FirmwareVariant::Lab => &self.lab,
        }
    }

    /// The release is older than `pw_version`, the version of the asking `pw`. The two are released together, so either
    /// this `pw` is a development build or an old release is offered as the latest. `false` for a version that is not
    /// `X.Y.Z`.
    pub fn is_older_than(&self, pw_version: &str) -> bool {
        semver::Version::parse(pw_version).is_ok_and(|pw| self.version < pw)
    }

    /// `installed` says it is this release's version, compared as `X.Y.Z`: a firmware does not tell a pre-release.
    pub fn is_version_of(&self, installed: &FirmwareVersion) -> bool {
        let v = &self.version;
        installed.version == format!("{}.{}.{}", v.major, v.minor, v.patch)
    }
}

/// A downloaded firmware that passed every check.
#[derive(Debug)]
pub struct Downloaded {
    pub image: FirmwareImage,
    /// The name of the key that signed it ([ReleaseKey::name]).
    pub signed_by: String,
}

/// Where firmware releases come from: GitHub ([GithubReleases]), or the mock's releases in tests and the book.
pub trait ReleaseSource: Send + Sync + fmt::Debug {
    /// The latest release (not a draft or a pre-release) and its firmware.
    ///
    /// # Errors
    ///
    /// [ReleaseError] when the listing can't be fetched or the release has no firmware.
    fn latest(&self) -> Result<FirmwareRelease, ReleaseError>;

    /// The bytes of `asset`, at most `max_bytes`; `on_progress(done, total)` while they come, `total` 0 when unknown.
    ///
    /// # Errors
    ///
    /// [ReleaseError::Http] when the request fails, [ReleaseError::TooBig] past `max_bytes`.
    fn fetch(
        &self,
        asset: &Asset,
        max_bytes: u64,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Vec<u8>, ReleaseError>;

    /// The keys that may sign this source's releases. Empty: nothing it serves can be checked.
    fn accepted_keys(&self) -> &[ReleaseKey];
}

/// How a firmware compares with the latest release.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Freshness {
    /// An older version runs: `pw fw update` brings the latest.
    UpdateAvailable,
    /// The latest release's version runs, as a release build without uncommitted changes.
    UpToDate,
    /// The same version, but a debug build or one with uncommitted changes.
    DevBuild,
    /// A version newer than the latest release runs.
    Newer,
    /// The firmware's version is not `X.Y.Z`.
    Unknown,
}

impl Freshness {
    /// `installed` against `latest`.
    pub fn of(installed: &FirmwareVersion, latest: &FirmwareRelease) -> Self {
        let Ok(version) = semver::Version::parse(&installed.version) else {
            return Freshness::Unknown;
        };
        match version.cmp(&latest.version) {
            std::cmp::Ordering::Less => Freshness::UpdateAvailable,
            std::cmp::Ordering::Greater => Freshness::Newer,
            std::cmp::Ordering::Equal if installed.dirty || installed.profile != "release" => {
                Freshness::DevBuild
            }
            std::cmp::Ordering::Equal => Freshness::UpToDate,
        }
    }

    /// An update to the latest release changes what runs, and does not go back to an older version: an old release,
    /// its signature still valid, may be offered as the latest.
    pub fn wants_update(self) -> bool {
        !matches!(self, Freshness::UpToDate | Freshness::Newer)
    }
}

impl fmt::Display for Freshness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Freshness::UpdateAvailable => "update available",
            Freshness::UpToDate => "up to date",
            Freshness::DevBuild => "same version, development build",
            Freshness::Newer => "newer than the latest release",
            Freshness::Unknown => "version not comparable",
        })
    }
}

/// The signature file of `variant` in `release`, when `source` has a key to check it with.
///
/// # Errors
///
/// [SignatureError::NoKeys] without a key, [SignatureError::Unsigned] when the release has no signature.
pub fn signature_asset<'r>(
    source: &dyn ReleaseSource,
    release: &'r FirmwareRelease,
    variant: FirmwareVariant,
) -> Result<&'r Asset, SignatureError> {
    if source.accepted_keys().is_empty() {
        return Err(SignatureError::NoKeys);
    }
    let files = release.files(variant);
    files
        .signature
        .as_ref()
        .ok_or_else(|| SignatureError::Unsigned {
            name: signature_name(&files.elf.name),
        })
}

/// The latest release's firmware `variant`: the checksum file and the signature, then the image, which is parsed only
/// after both matched, and must say the release's version and the variant. `on_progress(done, total)` follows the image's bytes.
///
/// # Errors
///
/// [ReleaseError::Signature] when the image is not signed by an accepted key as this version's firmware; without a key
/// or a signature file nothing is fetched. [ReleaseError::ChecksumMismatch] when the image's SHA-256 differs from the
/// checksum file, [ReleaseError::ImageVersion] or [ReleaseError::ImageVariant] when the image says another version or
/// variant, the other [ReleaseError]s when a file can't be fetched or read.
pub fn download(
    source: &dyn ReleaseSource,
    release: &FirmwareRelease,
    variant: FirmwareVariant,
    on_progress: &mut dyn FnMut(u64, u64),
) -> Result<Downloaded, ReleaseError> {
    let files = release.files(variant);
    let signature =
        signature_asset(source, release, variant).map_err(|source| ReleaseError::Signature {
            name: files.elf.name.clone(),
            source,
        })?;
    let checksum = source.fetch(&files.checksum, CHECKSUM_SIZE_MAX_BYTES, &mut |_, _| {})?;
    let signature = source.fetch(signature, SIGNATURE_SIZE_MAX_BYTES, &mut |_, _| {})?;
    if files.elf.size_bytes > ELF_SIZE_MAX_BYTES {
        return Err(ReleaseError::TooBig {
            url: files.elf.url.clone(),
            max_bytes: ELF_SIZE_MAX_BYTES,
        });
    }
    let elf = source.fetch(&files.elf, ELF_SIZE_MAX_BYTES, on_progress)?;
    check_files(
        source.accepted_keys(),
        variant,
        &release.version,
        &elf,
        &checksum,
        &signature,
    )
}

/// The firmware `variant` in its three files of release `version`, when they pass every check: `elf` against
/// `checksum`, then `signature` by one of `keys`, then the version and the variant the image says. [download] ends
/// here, and so does the check of a release before it is published.
///
/// # Errors
///
/// As [download], without those of fetching.
pub fn check_files(
    keys: &[ReleaseKey],
    variant: FirmwareVariant,
    version: &semver::Version,
    elf: &[u8],
    checksum: &[u8],
    signature: &[u8],
) -> Result<Downloaded, ReleaseError> {
    let (name, checksum_name) = asset_names(variant, version);
    let expected = parse_checksum(checksum, &checksum_name, &name)?;
    let actual = hex(&Sha256::digest(elf));
    if actual != expected {
        return Err(ReleaseError::ChecksumMismatch {
            name,
            expected,
            actual,
        });
    }
    // bytes that are not UTF-8 fail the check as replacement characters
    let signature = String::from_utf8_lossy(signature);
    let statement = signature::statement(&name, variant, version);
    let key = signature::verify(keys, elf, &signature, &statement).map_err(|source| {
        ReleaseError::Signature {
            name: name.clone(),
            source,
        }
    })?;
    Ok(Downloaded {
        image: release_image(elf, &name, variant, version)?,
        signed_by: key.name.clone().into_owned(),
    })
}

/// The image `elf` named `name` as the firmware `variant` of release `version`, for boards of [REVISION]. Signatures are not
/// checked here: [check_files] does.
///
/// # Errors
///
/// [ReleaseError::Image] when `elf` is not a firmware, [ReleaseError::ImageVersion] when it says another version than
/// `version`, or none, and [ReleaseError::ImageVariant] the same for `variant`.
pub fn release_image(
    elf: &[u8],
    name: &str,
    variant: FirmwareVariant,
    version: &semver::Version,
) -> Result<FirmwareImage, ReleaseError> {
    let image = FirmwareImage::from_elf(elf).map_err(|e| ReleaseError::Image {
        name: name.to_owned(),
        source: Box::new(e),
    })?;
    if image.version() != Some(version) {
        return Err(ReleaseError::ImageVersion {
            name: name.to_owned(),
            expected: Box::new(version.clone()),
            says: image.version().cloned().map(Box::new),
        });
    }
    if image.variant() != Some(variant) {
        return Err(ReleaseError::ImageVariant {
            name: name.to_owned(),
            expected: variant,
            says: image.variant(),
        });
    }
    Ok(image.signed_for(REVISION))
}

/// The names of a release's firmware assets for `variant` and `version`: the image and its checksum file.
pub fn asset_names(variant: FirmwareVariant, version: &semver::Version) -> (String, String) {
    let elf = format!("{ELF_PREFIX}{variant}-{version}{ELF_SUFFIX}");
    let checksum = format!("{elf}{CHECKSUM_SUFFIX}");
    (elf, checksum)
}

/// The name of the signature file of the image `elf_name`.
pub fn signature_name(elf_name: &str) -> String {
    format!("{elf_name}{SIGNATURE_SUFFIX}")
}

/// The checksum file of the image `elf` named `name`: one `sha256sum` line, as [download] reads it.
pub fn checksum_file(name: &str, elf: &[u8]) -> String {
    format!("{}  {name}\n", hex(&Sha256::digest(elf)))
}

/// The SHA-256 a `sha256sum` line gives for `image`, lowercase.
fn parse_checksum(bytes: &[u8], name: &str, image: &str) -> Result<String, ReleaseError> {
    let bad = || ReleaseError::ChecksumFile {
        name: name.to_owned(),
        image: image.to_owned(),
    };
    // bytes that are not UTF-8 fail the checks below as replacement characters
    let text = String::from_utf8_lossy(bytes);
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let line = lines.next().ok_or_else(bad)?;
    if lines.next().is_some() {
        return Err(bad());
    }
    let (sum, file) = line.split_once(char::is_whitespace).ok_or_else(bad)?;
    // `sha256sum` writes ` *` before the name in binary mode, two spaces in text mode
    let file = file.trim_start().trim_start_matches('*');
    let valid = sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit());
    if !valid || file != image {
        return Err(bad());
    }
    Ok(sum.to_ascii_lowercase())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The firmware of a release as the GitHub API lists it (`GET /repos/{repo}/releases/latest`): for the tag `vX.Y.Z` and
/// each variant the asset `portwright-fw-VARIANT-X.Y.Z.elf`, its `.sha256` and its `.minisig` if it has one, downloads of
/// `repo` over HTTPS.
///
/// # Errors
///
/// [ReleaseError::Listing] when `json` is not a release, [ReleaseError::NoFirmware] without the image or
/// the checksum of either variant,
/// [ReleaseError::ForeignUrl] when an asset is not a download of `repo`.
pub fn parse_listing(json: &str, repo: &str) -> Result<FirmwareRelease, ReleaseError> {
    #[derive(serde::Deserialize)]
    struct Listing {
        tag_name: String,
        assets: Vec<ListedAsset>,
    }
    #[derive(serde::Deserialize)]
    struct ListedAsset {
        name: String,
        browser_download_url: String,
        #[serde(rename = "size")]
        size_bytes: u64,
    }
    let listing: Listing = serde_json::from_str(json).map_err(|source| ReleaseError::Listing {
        repo: repo.to_owned(),
        source,
    })?;
    let no_firmware = |variant| ReleaseError::NoFirmware {
        tag: listing.tag_name.clone(),
        variant,
    };
    // from the tag, so an image of another version attached to this release is not taken for this one
    let version = listing
        .tag_name
        .strip_prefix('v')
        .and_then(|v| semver::Version::parse(v).ok())
        .ok_or_else(|| no_firmware(FirmwareVariant::Standard))?;
    let named = |name: &str| listing.assets.iter().find(|a| a.name == name);
    let prefix = format!("https://github.com/{repo}/releases/download/");
    let asset = |a: &ListedAsset| {
        if a.browser_download_url.starts_with(&prefix) {
            Ok(Asset {
                name: a.name.clone(),
                url: a.browser_download_url.clone(),
                size_bytes: a.size_bytes,
            })
        } else {
            Err(ReleaseError::ForeignUrl {
                url: a.browser_download_url.clone(),
                repo: repo.to_owned(),
            })
        }
    };
    let files = |variant| {
        let (elf_name, checksum_name) = asset_names(variant, &version);
        let elf = named(&elf_name).ok_or_else(|| no_firmware(variant))?;
        let checksum = named(&checksum_name).ok_or_else(|| no_firmware(variant))?;
        let signature = named(&signature_name(&elf_name));
        Ok(FirmwareFiles {
            elf: asset(elf)?,
            checksum: asset(checksum)?,
            signature: signature.map(asset).transpose()?,
        })
    };
    Ok(FirmwareRelease {
        tag: listing.tag_name.clone(),
        standard: files(FirmwareVariant::Standard)?,
        lab: files(FirmwareVariant::Lab)?,
        version,
    })
}

/// The releases of [GITHUB_REPO] on GitHub, over HTTPS.
pub struct GithubReleases {
    agent: ureq::Agent,
}

impl fmt::Debug for GithubReleases {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GithubReleases")
            .field("repo", &GITHUB_REPO)
            .finish()
    }
}

impl GithubReleases {
    /// A client that sends `user_agent` (GitHub's API refuses requests without one).
    #[expect(
        deprecated,
        reason = "ring lacks post-quantum key exchange; the image's signature carries the trust, not TLS, and \
                  aws-lc-rs, the provider that has it, builds C with cmake"
    )]
    pub fn new(user_agent: &str) -> Self {
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::WebPki)
            .unversioned_rustls_crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .build();
        let agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .https_only(true)
            .user_agent(user_agent)
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_per_read(Some(READ_TIMEOUT))
            .build()
            .into();
        GithubReleases { agent }
    }

    fn get(
        &self,
        url: &str,
        accept: &str,
        max_bytes: u64,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Vec<u8>, ReleaseError> {
        let http = |e: ureq::Error| ReleaseError::Http {
            url: url.to_owned(),
            source: Box::new(e),
        };
        let mut response = self
            .agent
            .get(url)
            .header("Accept", accept)
            .call()
            .map_err(http)?;
        let total = response.body().content_length().unwrap_or(0);
        if total > max_bytes {
            return Err(ReleaseError::TooBig {
                url: url.to_owned(),
                max_bytes,
            });
        }
        let mut reader = response.body_mut().with_config().limit(max_bytes).reader();
        let mut bytes = Vec::with_capacity(usize::try_from(total).unwrap_or(0));
        let mut chunk = [0u8; 16 * 1024];
        loop {
            let n = match reader.read(&mut chunk) {
                Ok(0) => break,
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    return Err(match e.downcast::<ureq::Error>() {
                        Ok(ureq::Error::BodyExceedsLimit(_)) => ReleaseError::TooBig {
                            url: url.to_owned(),
                            max_bytes,
                        },
                        Ok(e) => http(e),
                        Err(e) => http(ureq::Error::Io(e)),
                    });
                }
            };
            bytes.extend_from_slice(&chunk[..n]);
            on_progress(bytes.len() as u64, total);
        }
        Ok(bytes)
    }
}

impl ReleaseSource for GithubReleases {
    fn latest(&self) -> Result<FirmwareRelease, ReleaseError> {
        let url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
        let bytes = self.get(
            &url,
            "application/vnd.github+json",
            LISTING_SIZE_MAX_BYTES,
            &mut |_, _| {},
        )?;
        let json = String::from_utf8_lossy(&bytes);
        parse_listing(&json, GITHUB_REPO)
    }

    fn fetch(
        &self,
        asset: &Asset,
        max_bytes: u64,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Vec<u8>, ReleaseError> {
        self.get(
            &asset.url,
            "application/octet-stream",
            max_bytes,
            on_progress,
        )
    }

    fn accepted_keys(&self) -> &[ReleaseKey] {
        RELEASE_KEYS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_checksum_file_reads_back() {
        let (elf, sums) = asset_names(FirmwareVariant::Lab, &semver::Version::new(0, 25, 0));
        assert_eq!(elf, "portwright-fw-lab-0.25.0.elf");
        assert_eq!(sums, "portwright-fw-lab-0.25.0.elf.sha256");
        let file = checksum_file(&elf, b"image");
        assert_eq!(
            parse_checksum(file.as_bytes(), &sums, &elf).unwrap(),
            "6105d6cc76af400325e94d588ce511be5bfdbb73b437dc51eca43917d7a43e3d"
        );
        assert!(parse_checksum(b"\xff\xfe", &sums, &elf).is_err());
    }

    fn listing(elf_url: &str) -> String {
        const DOWNLOADS: &str = "https://github.com/vhrdtech/portwright/releases/download/v0.25.0";
        let other = "portwright-x86_64-linux.tar.gz";
        let mut assets = vec![serde_json::json!({
            "name": other, "size": 10, "browser_download_url": format!("{DOWNLOADS}/{other}"),
        })];
        for variant in FirmwareVariant::ALL {
            let elf = format!("portwright-fw-{variant}-0.25.0.elf");
            for (suffix, size) in [(".sha256", 90), (".minisig", 300), ("", 4_000_000)] {
                let name = format!("{elf}{suffix}");
                let url = match (variant, suffix) {
                    (FirmwareVariant::Standard, "") => elf_url.to_owned(),
                    _ => format!("{DOWNLOADS}/{name}"),
                };
                assets.push(serde_json::json!({
                    "name": name, "size": size, "browser_download_url": url,
                }));
            }
        }
        serde_json::json!({"tag_name": "v0.25.0", "draft": false, "assets": assets}).to_string()
    }

    const ELF_URL: &str = "https://github.com/vhrdtech/portwright/releases/download/v0.25.0/portwright-fw-standard-0.25.0.elf";

    #[test]
    fn listing_gives_the_firmware_its_checksum_and_its_signature() {
        let r = parse_listing(&listing(ELF_URL), GITHUB_REPO).unwrap();
        assert_eq!(r.tag, "v0.25.0");
        assert_eq!(r.version, semver::Version::new(0, 25, 0));
        for variant in FirmwareVariant::ALL {
            let files = r.files(variant);
            let elf = format!("portwright-fw-{variant}-0.25.0.elf");
            assert_eq!(files.elf.name, elf);
            assert_eq!(files.elf.size_bytes, 4_000_000);
            assert_eq!(files.checksum.name, format!("{elf}.sha256"));
            let signature = files.signature.as_ref().unwrap();
            assert_eq!(signature.name, format!("{elf}.minisig"));
        }
    }

    #[test]
    fn listing_without_a_signature_is_still_a_release() {
        let json = listing(ELF_URL).replace(".elf.minisig", ".elf.asc");
        let r = parse_listing(&json, GITHUB_REPO).unwrap();
        assert_eq!(r.standard.signature, None);
        assert_eq!(r.lab.signature, None);
    }

    /// An image of another version than the tag, attached to a newer release, is not that release's firmware.
    #[test]
    fn listing_takes_only_the_image_of_its_tag() {
        for tag in ["v0.26.0", "0.25.0", "nightly"] {
            let json = listing(ELF_URL).replace("\"v0.25.0\"", &format!("\"{tag}\""));
            let e = parse_listing(&json, GITHUB_REPO).unwrap_err();
            assert!(matches!(e, ReleaseError::NoFirmware { .. }), "{tag}: {e}");
        }
    }

    #[test]
    fn github_releases_are_checked_with_the_keys_of_the_build() {
        assert_eq!(GithubReleases::new("test").accepted_keys(), RELEASE_KEYS);
    }

    #[test]
    fn listing_refuses_a_download_of_another_repository() {
        let other = "https://github.com/someone/portwright/releases/download/v0.25.0/portwright-fw-standard-0.25.0.elf";
        let e = parse_listing(&listing(other), GITHUB_REPO).unwrap_err();
        assert!(matches!(e, ReleaseError::ForeignUrl { .. }), "{e}");
        let plain = ELF_URL.replace("https://", "http://");
        let e = parse_listing(&listing(&plain), GITHUB_REPO).unwrap_err();
        assert!(matches!(e, ReleaseError::ForeignUrl { .. }), "{e}");
    }

    #[test]
    fn listing_without_firmware_says_so() {
        let json = r#"{"tag_name": "v0.25.0", "assets": []}"#;
        let e = parse_listing(json, GITHUB_REPO).unwrap_err();
        assert_eq!(
            e.to_string(),
            "release v0.25.0 has no standard firmware (`portwright-fw-standard-X.Y.Z.elf` and its `.sha256`)"
        );
        // both or nothing: a release is not whole without the lab firmware
        let json = listing(ELF_URL).replace("fw-lab-0.25.0.elf\"", "fw-lab-0.24.0.elf\"");
        let e = parse_listing(&json, GITHUB_REPO).unwrap_err();
        assert!(e.to_string().contains("has no lab firmware"), "{e}");
        let e = parse_listing("{\"message\": \"Not Found\"}", GITHUB_REPO).unwrap_err();
        assert!(matches!(e, ReleaseError::Listing { .. }), "{e}");
    }

    #[test]
    fn checksum_line_in_text_and_binary_mode() {
        let sum = "A".repeat(64);
        let text = format!("{sum}  fw.elf\n");
        assert_eq!(
            parse_checksum(text.as_bytes(), "fw.elf.sha256", "fw.elf").unwrap(),
            "a".repeat(64)
        );
        let binary = format!("{sum} *fw.elf\n");
        assert!(parse_checksum(binary.as_bytes(), "s", "fw.elf").is_ok());
    }

    #[test]
    fn checksum_file_for_another_image_or_with_two_lines_is_refused() {
        let sum = "a".repeat(64);
        for bad in [
            format!("{sum}  other.elf\n"),
            format!("{sum}  fw.elf\n{sum}  fw.elf\n"),
            format!("{}  fw.elf\n", &sum[1..]),
            String::new(),
        ] {
            let e = parse_checksum(bad.as_bytes(), "s", "fw.elf").unwrap_err();
            assert!(matches!(e, ReleaseError::ChecksumFile { .. }), "{bad:?}");
        }
    }

    #[test]
    fn a_release_is_compared_with_pw_and_with_what_came_up() {
        let latest = parse_listing(&listing(ELF_URL), GITHUB_REPO).unwrap();
        assert!(latest.is_older_than("0.25.1"));
        for not_newer in ["0.25.0", "0.24.9", "x"] {
            assert!(!latest.is_older_than(not_newer), "{not_newer}");
        }
        assert!(latest.is_version_of(&fw("0.25.0", "release", false)));
        assert!(!latest.is_version_of(&fw("0.24.0", "release", false)));
    }

    /// Texts name a command that works in the build that prints them.
    #[test]
    fn a_build_without_keys_names_the_commands_with_a_file() {
        let key = ReleaseKey::new("test", "not read here");
        let named = |keys: &[ReleaseKey]| {
            command_of_a_build_with(keys, "pw fw update", "pw fw update FILE")
        };
        assert_eq!(named(&[key]), "pw fw update");
        assert_eq!(named(&[]), "pw fw update FILE");
    }

    fn fw(version: &str, profile: &str, dirty: bool) -> FirmwareVersion {
        FirmwareVersion {
            name: "portwright".into(),
            version: version.into(),
            git: None,
            dirty,
            profile: profile.into(),
            variant: None,
        }
    }

    #[test]
    fn freshness_against_the_latest_release() {
        let latest = parse_listing(&listing(ELF_URL), GITHUB_REPO).unwrap();
        let of = |v, p, d| Freshness::of(&fw(v, p, d), &latest);
        assert_eq!(of("0.24.0", "release", false), Freshness::UpdateAvailable);
        assert_eq!(of("0.25.0", "release", false), Freshness::UpToDate);
        assert_eq!(of("0.25.0", "release", true), Freshness::DevBuild);
        assert_eq!(of("0.25.0", "debug", false), Freshness::DevBuild);
        assert_eq!(of("0.26.0", "release", false), Freshness::Newer);
        assert_eq!(of("x", "release", false), Freshness::Unknown);
        assert!(!Freshness::UpToDate.wants_update());
        assert!(Freshness::DevBuild.wants_update());
        // an old release offered as the latest does not bring an old firmware back
        assert!(!Freshness::Newer.wants_update());
    }
}
