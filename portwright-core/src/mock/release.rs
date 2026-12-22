//! Firmware releases for tests and the book (CLI-60): [MockReleases] serves one release from memory, as GitHub
//! serves `vhrdtech/portwright`'s, with an image a mock dongle boots ([mock_firmware_elf]).

use crate::release::{
    Asset, FirmwareRelease, GITHUB_REPO, ReleaseError, ReleaseSource, asset_names, checksum_file,
};
use portwright_board::boot::image::{FLASH_START, Header, IMAGE_START};
use portwright_boot::BOOT_PAGE;

/// The first bytes of a mock firmware; the version follows as three little-endian `u32`.
const MOCK_FIRMWARE_MARKER: &[u8; 8] = b"PWMOCKFW";
/// The first bytes of one that crashes at every start.
const CRASHING_FIRMWARE_MARKER: &[u8; 8] = b"PWMOCKCR";
/// Bytes of the marker and the version.
pub(super) const MOCK_HEADER_BYTES: usize = 20;

/// Bytes of a mock firmware after marker and version: enough for the progress bar to move, and whole doublewords.
const MOCK_IMAGE_FILL_BYTES: usize = 6 * 1024 + 4;

/// A firmware ELF a mock dongle boots as `version`: one load segment at the start of the flash with the boot page, the
/// image header and the firmware, which starts with the marker and the version.
pub fn mock_firmware_elf(version: [u32; 3]) -> Vec<u8> {
    elf_of(MOCK_FIRMWARE_MARKER, version)
}

/// The same for a firmware that crashes at every start, so that the boot page gives up on it.
pub fn crashing_firmware_elf(version: [u32; 3]) -> Vec<u8> {
    elf_of(CRASHING_FIRMWARE_MARKER, version)
}

fn elf_of(marker: &[u8; 8], version: [u32; 3]) -> Vec<u8> {
    let mut firmware = marker.to_vec();
    for part in version {
        firmware.extend_from_slice(&part.to_le_bytes());
    }
    firmware.extend((0..MOCK_IMAGE_FILL_BYTES).map(|i| (i % 251) as u8));
    let header = Header::of(&firmware).expect("a mock firmware is a few KiB of whole doublewords");
    let mut payload = BOOT_PAGE.to_vec();
    payload.extend_from_slice(&header.to_bytes());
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
        Some(MockFirmware { version, crashes })
    }
}

/// What a [MockReleases] does when asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Behaviour {
    Serve,
    /// Every request fails as without network.
    Offline,
    /// The image differs from what the checksum file says.
    CorruptImage,
}

/// One release served from memory: the latest, with a mock firmware image and its `sha256sum` file.
#[derive(Clone, Debug)]
pub struct MockReleases {
    release: FirmwareRelease,
    elf: Vec<u8>,
    checksum: Vec<u8>,
    behaviour: Behaviour,
}

impl MockReleases {
    /// The latest release is `v{version}` with the mock firmware `version`.
    pub fn new(version: [u32; 3]) -> Self {
        let [major, minor, patch] = version;
        let tag = format!("v{major}.{minor}.{patch}");
        let (elf_name, checksum_name) = asset_names(&semver::Version::new(
            major.into(),
            minor.into(),
            patch.into(),
        ));
        let elf = mock_firmware_elf(version);
        let checksum = checksum_file(&elf_name, &elf).into_bytes();
        let url =
            |name: &str| format!("https://github.com/{GITHUB_REPO}/releases/download/{tag}/{name}");
        let release = FirmwareRelease {
            tag: tag.clone(),
            version: semver::Version::new(major.into(), minor.into(), patch.into()),
            elf: Asset {
                url: url(&elf_name),
                name: elf_name,
                size_bytes: elf.len() as u64,
            },
            checksum: Asset {
                url: url(&checksum_name),
                name: checksum_name,
                size_bytes: checksum.len() as u64,
            },
        };
        MockReleases {
            release,
            elf,
            checksum,
            behaviour: Behaviour::Serve,
        }
    }

    /// The same releases out of reach: every request fails as on a PC without network.
    #[must_use]
    pub fn offline(mut self) -> Self {
        self.behaviour = Behaviour::Offline;
        self
    }

    /// The same release with an image that differs from its checksum file, as a corrupted download.
    #[must_use]
    pub fn with_corrupt_image(mut self) -> Self {
        self.behaviour = Behaviour::CorruptImage;
        self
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
        let mut bytes = if *asset == self.release.elf {
            self.elf.clone()
        } else if *asset == self.release.checksum {
            self.checksum.clone()
        } else {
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
        if self.behaviour == Behaviour::CorruptImage
            && *asset == self.release.elf
            && let Some(last) = bytes.last_mut()
        {
            *last ^= 0xFF;
        }
        let total = bytes.len() as u64;
        on_progress(total, total);
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::release::{ReleaseSource, download};
    use crate::update::FirmwareImage;
    use portwright_board::boot::image::HEADER_BYTES;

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
        let image = download(&releases, &latest, &mut |_, _| {}).unwrap();
        assert_eq!(image.update_bytes(), UPDATE_BYTES);

        let corrupt = releases.clone().with_corrupt_image();
        let e = download(&corrupt, &latest, &mut |_, _| {}).unwrap_err();
        assert!(matches!(e, ReleaseError::ChecksumMismatch { .. }), "{e}");
        assert!(
            e.to_string().ends_with("nothing was written to the dongle"),
            "{e}"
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
