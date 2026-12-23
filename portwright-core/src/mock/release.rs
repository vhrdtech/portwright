//! Firmware releases for tests and the book (CLI-60): [MockReleases] serves one release from memory, as GitHub
//! serves `vhrdtech/portwright`'s, with images a mock dongle boots ([mock_firmware_elf]). Their signatures (CLI-61) are
//! made with a key pair of its own, forgotten once the release is signed: no other source accepts it.

use crate::release::{
    Asset, FirmwareFiles, FirmwareRelease, GITHUB_REPO, ReleaseError, ReleaseSource, asset_names,
    checksum_file, signature_name,
};
use crate::signature::{ReleaseKey, statement};
use crate::variant::FirmwareVariant;
use minisign::{KeyAlgorithm, KeyPair};
use portwright_board::boot::image::{
    FLASH_START, Header, IMAGE_START, variant_record, version_record,
};
use portwright_boot::BOOT_PAGE;

/// The first bytes of a mock firmware; the version follows as three little-endian `u32`, then the variant as one, its
/// place in [FirmwareVariant::ALL].
const MOCK_FIRMWARE_MARKER: &[u8; 8] = b"PWMOCKFW";
/// The first bytes of one that crashes at every start.
const CRASHING_FIRMWARE_MARKER: &[u8; 8] = b"PWMOCKCR";
/// Bytes of the marker, the version and the variant.
pub(super) const MOCK_HEADER_BYTES: usize = 24;

/// Bytes of a mock firmware behind that: enough for the progress bar to move, and whole doublewords.
const MOCK_IMAGE_FILL_BYTES: usize = 6 * 1024;

/// A firmware ELF a mock dongle boots as the standard firmware `version`: one load segment at the start of the flash
/// with the boot page, the image header, the version and variant records and the firmware, which starts with the marker,
/// the version and the variant.
pub fn mock_firmware_elf(version: [u32; 3]) -> Vec<u8> {
    mock_firmware_elf_of(FirmwareVariant::Standard, version)
}

/// The same for either variant.
pub fn mock_firmware_elf_of(variant: FirmwareVariant, version: [u32; 3]) -> Vec<u8> {
    elf_of(MOCK_FIRMWARE_MARKER, variant, version)
}

/// The same for a firmware that crashes at every start, so that the boot page gives up on it.
pub fn crashing_firmware_elf(version: [u32; 3]) -> Vec<u8> {
    elf_of(CRASHING_FIRMWARE_MARKER, FirmwareVariant::Standard, version)
}

fn elf_of(marker: &[u8; 8], variant: FirmwareVariant, version: [u32; 3]) -> Vec<u8> {
    let mut firmware = marker.to_vec();
    for part in version {
        firmware.extend_from_slice(&part.to_le_bytes());
    }
    let code = match variant {
        FirmwareVariant::Standard => 0u32,
        FirmwareVariant::Lab => 1,
    };
    firmware.extend_from_slice(&code.to_le_bytes());
    firmware.extend((0..MOCK_IMAGE_FILL_BYTES).map(|i| (i % 251) as u8));
    let header = Header::of(&firmware).expect("a mock firmware is a few KiB of whole doublewords");
    let mut payload = BOOT_PAGE.to_vec();
    payload.extend_from_slice(&header.to_bytes());
    let [major, minor, patch] = version;
    let record = version_record(&format!("{major}.{minor}.{patch}"));
    payload.extend_from_slice(&record.expect("three numbers fit the version record"));
    payload.extend_from_slice(&variant_record(variant));
    payload.resize((IMAGE_START - FLASH_START) as usize, 0xFF);
    payload.extend_from_slice(&firmware);
    let len = u32::try_from(payload.len()).expect("a mock image is a few KiB");
    const EHSIZE: u16 = 52;
    const PHENTSIZE: u16 = 32;
    let mut elf = Vec::with_capacity(usize::from(EHSIZE + PHENTSIZE) + payload.len());
    // ELF header: 32-bit, little-endian, an ARM executable with one program header right after it
    elf.extend_from_slice(&[0x7f, b'E', b'L', b'F', 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
    elf.extend_from_slice(&2u16.to_le_bytes()); // e_type: EXEC
    elf.extend_from_slice(&40u16.to_le_bytes()); // e_machine: ARM
    elf.extend_from_slice(&1u32.to_le_bytes()); // e_version
    elf.extend_from_slice(&(FLASH_START | 1).to_le_bytes()); // e_entry, Thumb
    elf.extend_from_slice(&u32::from(EHSIZE).to_le_bytes()); // e_phoff
    elf.extend_from_slice(&0u32.to_le_bytes()); // e_shoff: no sections
    elf.extend_from_slice(&0x0500_0200u32.to_le_bytes()); // e_flags: EABI5, soft float
    elf.extend_from_slice(&EHSIZE.to_le_bytes());
    elf.extend_from_slice(&PHENTSIZE.to_le_bytes());
    elf.extend_from_slice(&1u16.to_le_bytes()); // e_phnum
    elf.extend_from_slice(&40u16.to_le_bytes()); // e_shentsize
    elf.extend_from_slice(&0u16.to_le_bytes()); // e_shnum
    elf.extend_from_slice(&0u16.to_le_bytes()); // e_shstrndx
    // the load segment
    elf.extend_from_slice(&1u32.to_le_bytes()); // p_type: LOAD
    elf.extend_from_slice(&u32::from(EHSIZE + PHENTSIZE).to_le_bytes()); // p_offset
    elf.extend_from_slice(&FLASH_START.to_le_bytes()); // p_vaddr
    elf.extend_from_slice(&FLASH_START.to_le_bytes()); // p_paddr
    elf.extend_from_slice(&len.to_le_bytes()); // p_filesz
    elf.extend_from_slice(&len.to_le_bytes()); // p_memsz
    elf.extend_from_slice(&5u32.to_le_bytes()); // p_flags: R X
    elf.extend_from_slice(&4u32.to_le_bytes()); // p_align
    elf.extend_from_slice(&payload);
    elf
}

/// What a mock firmware says at its start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct MockFirmware {
    pub(super) version: [u32; 3],
    pub(super) variant: FirmwareVariant,
    pub(super) crashes: bool,
}

impl MockFirmware {
    /// `None` for any other firmware.
    pub(super) fn read(image: &[u8]) -> Option<Self> {
        let (marker, rest) = image.split_first_chunk::<8>()?;
        let crashes = match marker {
            MOCK_FIRMWARE_MARKER => false,
            CRASHING_FIRMWARE_MARKER => true,
            _ => return None,
        };
        let word = |i: usize| {
            let bytes = rest.get(i * 4..i * 4 + 4)?;
            Some(u32::from_le_bytes(bytes.try_into().ok()?))
        };
        let version = [word(0)?, word(1)?, word(2)?];
        let variant = *FirmwareVariant::ALL.get(word(3)? as usize)?;
        Some(MockFirmware {
            version,
            variant,
            crashes,
        })
    }
}

/// The name of the key a mock release is signed with, made for tests only.
pub const MOCK_KEY_NAME: &str = "test-only";

/// What a [MockReleases] does when asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Behaviour {
    Serve,
    /// Every request fails as without network.
    Offline,
    /// The images differ from what the checksum files say.
    CorruptImage,
}

/// The bytes of the three files of one variant.
#[derive(Clone, Debug)]
struct Contents {
    elf: Vec<u8>,
    checksum: Vec<u8>,
    signature: Vec<u8>,
}

impl Contents {
    /// `elf` under the name `variant` and `version` give, signed by `pair` as that firmware.
    fn signed(
        elf: Vec<u8>,
        variant: FirmwareVariant,
        version: &semver::Version,
        pair: &KeyPair,
    ) -> Self {
        let (elf_name, _) = asset_names(variant, version);
        let statement = statement(&elf_name, variant, version);
        let signature = minisign::sign(Some(&pair.pk), &pair.sk, &*elf, Some(&statement), None)
            .expect("a new key signs bytes in memory");
        Contents {
            checksum: checksum_file(&elf_name, &elf).into_bytes(),
            signature: signature.into_string().into_bytes(),
            elf,
        }
    }
}

/// One release served from memory: the latest, with a mock firmware image of each variant, their `sha256sum` files and
/// their signatures, all by one key.
#[derive(Clone, Debug)]
pub struct MockReleases {
    release: FirmwareRelease,
    standard: Contents,
    lab: Contents,
    keys: Vec<ReleaseKey>,
    behaviour: Behaviour,
}

impl MockReleases {
    /// The latest release is `v{version}` with the mock firmwares `version`, signed with a new key for tests.
    ///
    /// # Panics
    ///
    /// When the system has no random numbers for the key.
    pub fn new(version: [u32; 3]) -> Self {
        Self::with_images(version, |variant| mock_firmware_elf_of(variant, version))
    }

    /// The release `version` with the image `elf` gives for each variant, signed as that.
    fn with_images(version: [u32; 3], elf: impl Fn(FirmwareVariant) -> Vec<u8>) -> Self {
        let [major, minor, patch] = version;
        let tag = format!("v{major}.{minor}.{patch}");
        let version = semver::Version::new(major.into(), minor.into(), patch.into());
        let pair = KeyPair::generate_unencrypted_keypair(KeyAlgorithm::Ed25519)
            .expect("the system has random numbers");
        let contents = |variant| Contents::signed(elf(variant), variant, &version, &pair);
        let asset = |name: String, bytes: &[u8]| Asset {
            url: format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{name}"),
            name,
            size_bytes: bytes.len() as u64,
        };
        let files = |variant, contents: &Contents| {
            let (elf_name, checksum_name) = asset_names(variant, &version);
            FirmwareFiles {
                signature: Some(asset(signature_name(&elf_name), &contents.signature)),
                elf: asset(elf_name, &contents.elf),
                checksum: asset(checksum_name, &contents.checksum),
            }
        };
        let standard = contents(FirmwareVariant::Standard);
        let lab = contents(FirmwareVariant::Lab);
        MockReleases {
            release: FirmwareRelease {
                tag: tag.clone(),
                standard: files(FirmwareVariant::Standard, &standard),
                lab: files(FirmwareVariant::Lab, &lab),
                version: version.clone(),
            },
            standard,
            lab,
            keys: vec![ReleaseKey {
                name: MOCK_KEY_NAME.into(),
                public_key: pair.pk.to_base64().into(),
            }],
            behaviour: Behaviour::Serve,
        }
    }

    /// The same releases out of reach: every request fails as on a PC without network.
    #[must_use]
    pub fn offline(mut self) -> Self {
        self.behaviour = Behaviour::Offline;
        self
    }

    /// The same release with images that differ from their checksum files, as a corrupted download.
    #[must_use]
    pub fn with_corrupt_image(mut self) -> Self {
        self.behaviour = Behaviour::CorruptImage;
        self
    }

    /// The same release without signature files.
    #[must_use]
    pub fn unsigned(mut self) -> Self {
        self.release.standard.signature = None;
        self.release.lab.signature = None;
        self
    }

    /// The same release for a build of `pw` that accepts no key.
    #[must_use]
    pub fn without_keys(mut self) -> Self {
        self.keys.clear();
        self
    }

    /// The same release with the signature files of `other`, and `other`'s key accepted too.
    #[must_use]
    pub fn with_signature_of(mut self, other: &MockReleases) -> Self {
        self.standard
            .signature
            .clone_from(&other.standard.signature);
        self.lab.signature.clone_from(&other.lab.signature);
        self.keys.extend_from_slice(&other.keys);
        self
    }

    /// The same release with the files of `other` under this release's names: `other`'s images, their checksums and
    /// their signatures by an accepted key. An old signed release offered as a new one.
    #[must_use]
    pub fn with_files_of(mut self, other: &MockReleases) -> Self {
        self.standard.elf.clone_from(&other.standard.elf);
        self.lab.elf.clone_from(&other.lab.elf);
        self.write_checksums();
        self.with_signature_of(other)
    }

    /// The same release with the mock firmwares `version` in its images, signed as this release's: an old build that was
    /// signed under a new version.
    ///
    /// # Panics
    ///
    /// When the system has no random numbers for the key.
    #[must_use]
    pub fn with_image_of(self, version: [u32; 3]) -> Self {
        Self::with_images(self.numbers(), |variant| {
            mock_firmware_elf_of(variant, version)
        })
    }

    /// The same release with the lab image under the name of the standard one, its checksum right for that name, and
    /// `signature` in the place of the standard signature.
    #[must_use]
    pub fn with_lab_as_standard(mut self, signature: LabAsStandard) -> Self {
        if signature == LabAsStandard::SignedAsStandard {
            return Self::with_images(self.numbers(), |_| self.lab.elf.clone());
        }
        self.standard.elf.clone_from(&self.lab.elf);
        if signature == LabAsStandard::ItsOwnSignature {
            self.standard.signature.clone_from(&self.lab.signature);
        }
        self.write_checksums();
        self
    }

    /// The release's version as a mock firmware tells it.
    fn numbers(&self) -> [u32; 3] {
        let v = &self.release.version;
        [v.major, v.minor, v.patch].map(|n| u32::try_from(n).expect("made of three u32"))
    }

    /// Checksum files that match the images and their names.
    fn write_checksums(&mut self) {
        for (contents, files) in [
            (&mut self.standard, &self.release.standard),
            (&mut self.lab, &self.release.lab),
        ] {
            contents.checksum = checksum_file(&files.elf.name, &contents.elf).into_bytes();
        }
    }

    /// The bytes of `asset`, `None` when this release has no such file.
    fn content(&self, asset: &Asset) -> Option<Vec<u8>> {
        [
            (&self.release.standard, &self.standard),
            (&self.release.lab, &self.lab),
        ]
        .into_iter()
        .find_map(|(files, contents)| {
            if *asset == files.elf {
                let mut elf = contents.elf.clone();
                if self.behaviour == Behaviour::CorruptImage
                    && let Some(last) = elf.last_mut()
                {
                    *last ^= 0xFF;
                }
                Some(elf)
            } else if *asset == files.checksum {
                Some(contents.checksum.clone())
            } else if Some(asset) == files.signature.as_ref() {
                Some(contents.signature.clone())
            } else {
                None
            }
        })
    }

    fn unreachable(url: &str) -> ReleaseError {
        ReleaseError::Http {
            url: url.to_owned(),
            source: Box::new(std::io::Error::new(
                std::io::ErrorKind::NetworkUnreachable,
                "network is unreachable",
            )),
        }
    }
}

/// What signs the lab image that has the standard one's name ([MockReleases::with_lab_as_standard]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabAsStandard {
    /// The lab image's signature, renamed with it.
    ItsOwnSignature,
    /// The signature of the standard image it replaces.
    TheStandardSignature,
    /// A new signature that calls it the standard firmware: only the image itself says what it is.
    SignedAsStandard,
}

impl ReleaseSource for MockReleases {
    fn latest(&self) -> Result<FirmwareRelease, ReleaseError> {
        if self.behaviour == Behaviour::Offline {
            return Err(Self::unreachable(&format!(
                "https://api.github.com/repos/{GITHUB_REPO}/releases/latest"
            )));
        }
        Ok(self.release.clone())
    }

    fn fetch(
        &self,
        asset: &Asset,
        max_bytes: u64,
        on_progress: &mut dyn FnMut(u64, u64),
    ) -> Result<Vec<u8>, ReleaseError> {
        if self.behaviour == Behaviour::Offline {
            return Err(Self::unreachable(&asset.url));
        }
        let Some(bytes) = self.content(asset) else {
            return Err(ReleaseError::Http {
                url: asset.url.clone(),
                source: "404 Not Found".into(),
            });
        };
        if bytes.len() as u64 > max_bytes {
            return Err(ReleaseError::TooBig {
                url: asset.url.clone(),
                max_bytes,
            });
        }
        let total = bytes.len() as u64;
        on_progress(total, total);
        Ok(bytes)
    }

    fn accepted_keys(&self) -> &[ReleaseKey] {
        &self.keys
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::{ReleaseSource, download, release_image};
    use crate::signature::SignatureError;
    use crate::update::FirmwareImage;
    use portwright_board::boot::image::{
        HEADER_BYTES, VARIANT_BYTES, VARIANT_START, VERSION_BYTES, VERSION_START,
    };

    const UPDATE_BYTES: usize = HEADER_BYTES + MOCK_HEADER_BYTES + MOCK_IMAGE_FILL_BYTES;

    #[test]
    fn mock_image_is_a_firmware_elf_with_its_version() {
        let elf = mock_firmware_elf([0, 25, 0]);
        let image = FirmwareImage::from_elf(&elf).unwrap();
        assert_eq!(image.update_bytes(), UPDATE_BYTES);
        let firmware = &elf[84 + (IMAGE_START - FLASH_START) as usize..];
        let read = MockFirmware::read(firmware).unwrap();
        assert_eq!((read.version, read.crashes), ([0, 25, 0], false));
        assert_eq!(MockFirmware::read(&[0xFF; 32]), None);
    }

    #[test]
    fn download_checks_the_checksum() {
        let releases = MockReleases::new([0, 25, 0]);
        let latest = releases.latest().unwrap();
        assert_eq!(latest.tag, "v0.25.0");
        let downloaded = download(
            &releases,
            &latest,
            FirmwareVariant::Standard,
            &mut |_, _| {},
        )
        .unwrap();
        assert_eq!(downloaded.image.update_bytes(), UPDATE_BYTES);
        assert_eq!(downloaded.signed_by, MOCK_KEY_NAME);

        let corrupt = releases.clone().with_corrupt_image();
        let e = download(&corrupt, &latest, FirmwareVariant::Standard, &mut |_, _| {}).unwrap_err();
        assert!(matches!(e, ReleaseError::ChecksumMismatch { .. }), "{e}");
        assert!(
            e.to_string().ends_with("nothing was written to the dongle"),
            "{e}"
        );
    }

    /// What a download of `releases` is refused for.
    fn refused(releases: &MockReleases) -> SignatureError {
        let latest = releases.latest().unwrap();
        match download(releases, &latest, FirmwareVariant::Standard, &mut |_, _| {}).unwrap_err() {
            ReleaseError::Signature { name, source } => {
                assert_eq!(name, latest.standard.elf.name);
                source
            }
            other => panic!("not refused for its signature: {other}"),
        }
    }

    #[test]
    fn download_needs_a_signature_and_a_key() {
        let releases = MockReleases::new([0, 25, 0]);
        let e = refused(&releases.clone().unsigned());
        assert!(matches!(e, SignatureError::Unsigned { .. }), "{e}");
        let e = refused(&releases.clone().without_keys());
        assert!(matches!(e, SignatureError::NoKeys), "{e}");
        // without a key also an unsigned release is refused for the missing key
        let e = refused(&releases.unsigned().without_keys());
        assert!(matches!(e, SignatureError::NoKeys), "{e}");
    }

    #[test]
    fn download_refuses_the_signature_of_another_release() {
        let old = MockReleases::new([0, 24, 0]);
        let e = refused(&MockReleases::new([0, 25, 0]).with_signature_of(&old));
        assert!(matches!(e, SignatureError::Mismatch { .. }), "{e}");
    }

    /// Every byte of the old release is genuine, only the names are new.
    #[test]
    fn download_refuses_an_old_release_under_a_new_name() {
        let old = MockReleases::new([0, 24, 0]);
        let e = refused(&MockReleases::new([0, 25, 0]).with_files_of(&old));
        assert!(matches!(e, SignatureError::OtherFirmware { .. }), "{e}");
        assert!(e.to_string().contains("version=0.24.0"), "{e}");
    }

    #[test]
    fn download_refuses_an_old_image_signed_as_the_new_version() {
        let releases = MockReleases::new([0, 25, 0]).with_image_of([0, 24, 0]);
        let latest = releases.latest().unwrap();
        let e = download(
            &releases,
            &latest,
            FirmwareVariant::Standard,
            &mut |_, _| {},
        )
        .unwrap_err();
        assert_eq!(
            e.to_string(),
            "portwright-fw-standard-0.25.0.elf is not firmware 0.25.0: the image says it is version 0.24.0"
        );
    }

    #[test]
    fn a_release_image_without_a_version_or_a_variant_is_refused() {
        let mut elf = mock_firmware_elf([0, 25, 0]);
        let record = 84 + (VERSION_START - FLASH_START) as usize;
        elf[record..record + VERSION_BYTES].fill(0xFF);
        let variant = FirmwareVariant::Standard;
        let version = semver::Version::new(0, 25, 0);
        let e = release_image(&elf, "fw.elf", variant, &version).unwrap_err();
        assert_eq!(
            e.to_string(),
            "fw.elf is not firmware 0.25.0: the image does not say its version"
        );
        let mut elf = mock_firmware_elf([0, 25, 0]);
        let record = 84 + (VARIANT_START - FLASH_START) as usize;
        elf[record..record + VARIANT_BYTES].fill(0xFF);
        let e = release_image(&elf, "fw.elf", variant, &version).unwrap_err();
        assert_eq!(
            e.to_string(),
            "fw.elf is not the standard firmware: the image does not say its variant"
        );
    }

    #[test]
    fn each_variant_is_downloaded_as_itself() {
        let releases = MockReleases::new([0, 25, 0]);
        let latest = releases.latest().unwrap();
        for variant in FirmwareVariant::ALL {
            let image = download(&releases, &latest, variant, &mut |_, _| {})
                .unwrap()
                .image;
            assert_eq!(image.variant(), Some(variant));
        }
    }

    /// The lab image under the standard name: its own signature names the lab firmware, the standard one does not match
    /// it, and with a signature that calls it standard the image still says what it is.
    #[test]
    fn download_refuses_the_lab_image_under_the_standard_name() {
        let releases = MockReleases::new([0, 25, 0]);
        let as_standard = |signature| releases.clone().with_lab_as_standard(signature);
        let e = refused(&as_standard(LabAsStandard::ItsOwnSignature));
        assert!(matches!(e, SignatureError::OtherFirmware { .. }), "{e}");
        assert!(e.to_string().contains("variant=lab"), "{e}");
        let e = refused(&as_standard(LabAsStandard::TheStandardSignature));
        assert!(matches!(e, SignatureError::Mismatch { .. }), "{e}");
        let signed = as_standard(LabAsStandard::SignedAsStandard);
        let latest = signed.latest().unwrap();
        let e = download(&signed, &latest, FirmwareVariant::Standard, &mut |_, _| {}).unwrap_err();
        assert_eq!(
            e.to_string(),
            "portwright-fw-standard-0.25.0.elf is not the standard firmware: the image says it is the lab firmware"
        );
    }

    #[test]
    fn offline_says_where_it_could_not_reach() {
        let e = MockReleases::new([0, 25, 0])
            .offline()
            .latest()
            .unwrap_err();
        assert_eq!(
            e.to_string(),
            "could not fetch https://api.github.com/repos/vhrdtech/portwright/releases/latest"
        );
    }
}
