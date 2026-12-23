//! The flash layout and the header of a firmware image.
//!
//! | address       | bytes            | what                                       |
//! |---------------|------------------|--------------------------------------------|
//! | `0x0800_0000` | 2048, page 0     | the boot page, [`PageInfo`] at its end     |
//! | `0x0800_0800` | 32, page 1 on    | the image's [`Header`]                     |
//! | `0x0800_0820` | 64               | in the ELF [`version_record`], else blank  |
//! | `0x0800_0860` | 32               | in the ELF [`variant_record`], else blank  |
//! | `0x0800_0880` | 128              | blank                                      |
//! | `0x0800_0900` | [`IMAGE_MAX_BYTES`] | the firmware, its vector table first    |
//! | `0x0807_E000` | 8192             | the firmware's settings                    |
//!
//! An update erases page 1 first and writes the header last, its last doubleword after the other three. The header's
//! own CRC is in that doubleword, so a header that is not whole is refused.
//!
//! The two records are for hosts that read the ELF: `pw` does not write them to a board, and the boot page does not
//! look at them.

use core::fmt;

/// Start of the flash and of the boot page.
pub const FLASH_START: u32 = 0x0800_0000;
/// Erase unit of the flash.
pub const FLASH_PAGE_BYTES: u32 = 2048;
/// Size of the boot page: one flash page.
pub const BOOT_PAGE_BYTES: u32 = FLASH_PAGE_BYTES;
/// Start of the header, in a page the boot page is not in.
pub const HEADER_START: u32 = FLASH_START + BOOT_PAGE_BYTES;
/// Start of the firmware. The vector table needs 256-byte alignment (Cortex-M0+ VTOR).
pub const IMAGE_START: u32 = HEADER_START + 256;
/// End of the flash an image can have: the settings start here.
pub const IMAGE_END: u32 = 0x0807_E000;
/// The longest image.
pub const IMAGE_MAX_BYTES: u32 = IMAGE_END - IMAGE_START;
/// The layout described here. A change of an address or of the header's meaning is a new layout.
pub const LAYOUT: u16 = 1;

/// Words of the header.
pub const HEADER_WORDS: usize = 8;
/// Bytes of the header.
pub const HEADER_BYTES: usize = 4 * HEADER_WORDS;
/// Words of the header its own CRC covers: all but that CRC.
pub const HEADER_CRC_WORDS: usize = HEADER_WORDS - 1;

/// Start of the [`version_record`], right behind the header.
pub const VERSION_START: u32 = HEADER_START + HEADER_BYTES as u32;
/// Bytes of the version record.
pub const VERSION_BYTES: usize = 64;
/// The pre-release part, up to its first dot, of the version of an image for one bench board (`0.40.0-bench.b153a`).
/// Its pins are not those of a Portwright on sale, so `pw` writes no such image.
pub const BENCH_VERSION: &str = "bench";
/// The first bytes of the version record.
const VERSION_MAGIC: &[u8; 4] = b"PWFV";

/// Start of the [`variant_record`], right behind the version record.
pub const VARIANT_START: u32 = VERSION_START + VERSION_BYTES as u32;
/// Bytes of the variant record.
pub const VARIANT_BYTES: usize = 32;
/// The first bytes of the variant record.
const VARIANT_MAGIC: &[u8; 4] = b"PWVT";

/// `PWIM` in memory.
const HEADER_MAGIC: u32 = u32::from_le_bytes(*b"PWIM");
/// `PWBP` in memory.
const PAGE_MAGIC: u32 = u32::from_le_bytes(*b"PWBP");
/// Start of [`PageInfo`]: the last doubleword of the boot page.
pub const PAGE_INFO_START: u32 = HEADER_START - 8;

/// Why an image is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// No header: blank, torn, or something else is there.
    NoHeader,
    /// The header does not match its own CRC.
    HeaderCrc,
    /// The image is for another flash layout.
    Layout(u32),
    /// The image starts elsewhere.
    Start(u32),
    /// The length is not possible.
    Length(u32),
    /// The image does not match the CRC in the header.
    ImageCrc,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::NoHeader => write!(f, "it has no image header at {HEADER_START:#010x}"),
            Refused::HeaderCrc => f.write_str("its image header is damaged"),
            Refused::Layout(layout) => {
                write!(f, "it is for flash layout {layout}, not {LAYOUT}")
            }
            Refused::Start(start) => {
                write!(f, "it starts at {start:#010x}, not at {IMAGE_START:#010x}")
            }
            Refused::Length(bytes) => write!(f, "its header says {bytes} bytes"),
            Refused::ImageCrc => f.write_str("its content does not match its CRC"),
        }
    }
}

impl core::error::Error for Refused {}

/// What the header says about the image behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    /// Bytes from [`IMAGE_START`], a multiple of 8.
    pub image_bytes: u32,
    /// [`crc32`] of those bytes.
    pub image_crc: u32,
}

impl Header {
    /// The header of `image`, the bytes from [`IMAGE_START`] on.
    pub fn of(image: &[u8]) -> Result<Self, Refused> {
        let image_bytes = u32::try_from(image.len()).map_err(|_| Refused::Length(u32::MAX))?;
        check_length(image_bytes)?;
        Ok(Self {
            image_bytes,
            image_crc: crc32(image),
        })
    }

    /// The header as it is in the flash.
    pub fn to_bytes(self) -> [u8; HEADER_BYTES] {
        let words = [
            HEADER_MAGIC,
            LAYOUT.into(),
            IMAGE_START,
            self.image_bytes,
            self.image_crc,
            0,
            !HEADER_MAGIC,
        ];
        let mut bytes = [0; HEADER_BYTES];
        for (to, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
            *to = word.to_le_bytes();
        }
        let crc = crc32(&bytes[..4 * HEADER_CRC_WORDS]);
        bytes[4 * HEADER_CRC_WORDS..].copy_from_slice(&crc.to_le_bytes());
        bytes
    }

    /// Reads a header; `crc` is the CRC of its first [`HEADER_CRC_WORDS`] words, from the chip's CRC unit or
    /// [`crc32`].
    pub fn from_words(words: &[u32; HEADER_WORDS], crc: u32) -> Result<Self, Refused> {
        let [
            magic,
            layout,
            start,
            image_bytes,
            image_crc,
            _,
            inverse,
            own_crc,
        ] = *words;
        if magic != HEADER_MAGIC || inverse != !HEADER_MAGIC {
            return Err(Refused::NoHeader);
        }
        if own_crc != crc {
            return Err(Refused::HeaderCrc);
        }
        if layout != u32::from(LAYOUT) {
            return Err(Refused::Layout(layout));
        }
        if start != IMAGE_START {
            return Err(Refused::Start(start));
        }
        check_length(image_bytes)?;
        Ok(Self {
            image_bytes,
            image_crc,
        })
    }

    /// Reads a header from its bytes.
    pub fn from_bytes(bytes: &[u8; HEADER_BYTES]) -> Result<Self, Refused> {
        let mut words = [0; HEADER_WORDS];
        for (word, b) in words.iter_mut().zip(bytes.as_chunks::<4>().0) {
            *word = u32::from_le_bytes(*b);
        }
        Self::from_words(&words, crc32(&bytes[..4 * HEADER_CRC_WORDS]))
    }

    /// Checks `image`, the flash from [`IMAGE_START`] on, against the header.
    pub fn check(self, image: &[u8]) -> Result<(), Refused> {
        match image.get(..self.image_bytes as usize) {
            Some(image) if crc32(image) == self.image_crc => Ok(()),
            _ => Err(Refused::ImageCrc),
        }
    }
}

/// Whole doublewords, at least a stack pointer and a reset vector, at most what fits.
fn check_length(bytes: u32) -> Result<(), Refused> {
    if bytes < 8 || !bytes.is_multiple_of(8) || bytes > IMAGE_MAX_BYTES {
        return Err(Refused::Length(bytes));
    }
    Ok(())
}

/// The two firmwares of a release for one board. They differ in what they serve, not in the board they are for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum FirmwareVariant {
    /// With the USB network interface. Every board is shipped with it.
    Standard,
    /// With the lab instruments (CAN) in the room of the network interface.
    Lab,
}

impl FirmwareVariant {
    pub const ALL: [FirmwareVariant; 2] = [FirmwareVariant::Standard, FirmwareVariant::Lab];

    /// The name in the record, in the files of a release and on the command line.
    pub const fn name(self) -> &'static str {
        match self {
            FirmwareVariant::Standard => "standard",
            FirmwareVariant::Lab => "lab",
        }
    }

    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.name() == name)
    }
}

impl fmt::Display for FirmwareVariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The record that tells a host the version of the firmware in an ELF, blank behind the text. `None` for a version that
/// is empty, longer than the record, or not printable ASCII.
pub fn version_record(version: &str) -> Option<[u8; VERSION_BYTES]> {
    text_record(VERSION_MAGIC, version)
}

/// The version in `record`, the bytes from [`VERSION_START`] on. `None` when there is no whole [`version_record`].
pub fn read_version(record: &[u8]) -> Option<&str> {
    read_text(VERSION_MAGIC, record.get(..VERSION_BYTES)?)
}

/// The record that tells a host the variant of the firmware in an ELF.
pub fn variant_record(variant: FirmwareVariant) -> [u8; VARIANT_BYTES] {
    text_record(VARIANT_MAGIC, variant.name()).expect("a variant's name is short ASCII")
}

/// The variant in `record`, the bytes from [`VARIANT_START`] on. `None` when there is no whole [`variant_record`] of a
/// variant known here.
pub fn read_variant(record: &[u8]) -> Option<FirmwareVariant> {
    read_text(VARIANT_MAGIC, record.get(..VARIANT_BYTES)?).and_then(FirmwareVariant::from_name)
}

/// `magic`, then `text`, then blank flash. `None` for a text that is empty, too long, or not printable ASCII.
fn text_record<const BYTES: usize>(magic: &[u8; 4], text: &str) -> Option<[u8; BYTES]> {
    let printable = !text.is_empty() && text.bytes().all(|b| b.is_ascii_graphic());
    if !printable {
        return None;
    }
    let mut record = [0xFF; BYTES];
    let (to_magic, to_text) = record.split_at_mut(magic.len());
    to_magic.copy_from_slice(magic);
    to_text
        .get_mut(..text.len())?
        .copy_from_slice(text.as_bytes());
    Some(record)
}

/// The text of a whole [`text_record`].
fn read_text<'r>(magic: &[u8; 4], record: &'r [u8]) -> Option<&'r str> {
    let text = record.strip_prefix(magic)?;
    let len = text.iter().position(|b| *b == 0xFF).unwrap_or(text.len());
    let (text, blank) = text.split_at(len);
    let whole = !text.is_empty()
        && text.iter().all(u8::is_ascii_graphic)
        && blank.iter().all(|b| *b == 0xFF);
    if !whole {
        return None;
    }
    core::str::from_utf8(text).ok()
}

/// CRC-32 (IEEE 802.3), as `crc32` of zlib. The chip's CRC unit computes the same with the input reversed by word,
/// the output reversed and a final inversion.
pub fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for byte in bytes {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
    }
    !crc
}

/// What a boot page says about itself in its last doubleword ([`PAGE_INFO_START`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageInfo {
    /// The flash layout it starts images of, [`LAYOUT`].
    pub layout: u16,
    /// Version of the boot page program, counted up with every change.
    pub version: u16,
}

impl PageInfo {
    /// The two words in the flash.
    pub const fn to_words(self) -> [u32; 2] {
        [PAGE_MAGIC, self.version as u32 | (self.layout as u32) << 16]
    }

    /// `None` when there is no boot page.
    pub const fn from_words(words: [u32; 2]) -> Option<Self> {
        if words[0] != PAGE_MAGIC {
            return None;
        }
        Some(Self {
            layout: (words[1] >> 16) as u16,
            version: words[1] as u16,
        })
    }

    /// Reads it from the content of page 0.
    pub fn of_page(page: &[u8]) -> Option<Self> {
        let info = page.get((PAGE_INFO_START - FLASH_START) as usize..BOOT_PAGE_BYTES as usize)?;
        let word = |i: usize| u32::from_le_bytes([info[i], info[i + 1], info[i + 2], info[i + 3]]);
        Self::from_words([word(0), word(4)])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: [u8; 64] = [0x5A; 64];

    fn header() -> [u8; HEADER_BYTES] {
        Header::of(&IMAGE).unwrap().to_bytes()
    }

    #[test]
    fn crc_is_the_common_one() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn header_round_trip() {
        let read = Header::from_bytes(&header()).unwrap();
        assert_eq!(read, Header::of(&IMAGE).unwrap());
        assert_eq!(read.check(&IMAGE), Ok(()));
        // the flash behind the image does not matter
        let mut flash = [0xFF; 80];
        flash[..64].copy_from_slice(&IMAGE);
        assert_eq!(read.check(&flash), Ok(()));
    }

    /// An update cut inside the header: any of its doublewords still blank, or read as zeros after a torn write.
    #[test]
    fn header_that_is_not_whole_is_refused() {
        for blank in [0xFF, 0x00] {
            for missing in 1u8..16 {
                let mut bytes = header();
                for (i, doubleword) in bytes.as_chunks_mut::<8>().0.iter_mut().enumerate() {
                    if missing & (1 << i) != 0 {
                        doubleword.fill(blank);
                    }
                }
                assert!(Header::from_bytes(&bytes).is_err(), "{missing:#b}");
            }
        }
    }

    #[test]
    fn every_flipped_bit_is_refused() {
        for bit in 0..HEADER_BYTES * 8 {
            let mut bytes = header();
            bytes[bit / 8] ^= 1 << (bit % 8);
            assert!(Header::from_bytes(&bytes).is_err(), "header bit {bit}");
        }
        let read = Header::from_bytes(&header()).unwrap();
        for bit in 0..IMAGE.len() * 8 {
            let mut image = IMAGE;
            image[bit / 8] ^= 1 << (bit % 8);
            assert_eq!(
                read.check(&image),
                Err(Refused::ImageCrc),
                "image bit {bit}"
            );
        }
        assert_eq!(read.check(&IMAGE[..56]), Err(Refused::ImageCrc));
    }

    /// Whole headers that say what this layout does not have.
    #[test]
    fn other_layouts_and_lengths_are_refused() {
        let with = |word: usize, value: u32| {
            let mut bytes = header();
            bytes[4 * word..4 * word + 4].copy_from_slice(&value.to_le_bytes());
            let crc = crc32(&bytes[..28]);
            bytes[28..].copy_from_slice(&crc.to_le_bytes());
            Header::from_bytes(&bytes).unwrap_err()
        };
        assert_eq!(with(1, 2), Refused::Layout(2));
        assert_eq!(with(2, FLASH_START), Refused::Start(FLASH_START));
        for bytes in [0, 4, 12, IMAGE_MAX_BYTES + 8, u32::MAX, 0xFFFF_FFF8] {
            assert_eq!(with(3, bytes), Refused::Length(bytes));
        }
    }

    #[test]
    fn version_record_round_trip() {
        let digits = [b'9'; VERSION_BYTES];
        let digits = |len: usize| core::str::from_utf8(&digits[..len]).unwrap();
        for version in ["0.39.0", "1.0.0-rc.1", digits(VERSION_BYTES - 4)] {
            let record = version_record(version).unwrap();
            assert_eq!(read_version(&record), Some(version));
            // the area behind the header is longer than the record
            let mut area = [0xFF; (IMAGE_START - VERSION_START) as usize];
            area[..VERSION_BYTES].copy_from_slice(&record);
            assert_eq!(read_version(&area), Some(version));
        }
        let too_long = digits(VERSION_BYTES - 3);
        for version in ["", "0.39 0", "0.39.0\n", "é", too_long] {
            assert_eq!(version_record(version), None, "{version:?}");
        }
    }

    #[test]
    fn a_blank_or_torn_version_record_is_none() {
        assert_eq!(read_version(&[0xFF; VERSION_BYTES]), None);
        assert_eq!(read_version(&[0; VERSION_BYTES]), None);
        let record = version_record("0.39.0").unwrap();
        assert_eq!(read_version(&record[..VERSION_BYTES - 1]), None);
        let mut torn = record;
        torn[6] = 0xFF;
        assert_eq!(read_version(&torn), None);
    }

    #[test]
    fn variant_record_round_trip() {
        for variant in FirmwareVariant::ALL {
            let record = variant_record(variant);
            assert_eq!(read_variant(&record), Some(variant));
            assert_eq!(FirmwareVariant::from_name(variant.name()), Some(variant));
            for at in 0..VARIANT_BYTES {
                let mut torn = record;
                torn[at] ^= 0x80;
                assert_eq!(read_variant(&torn), None, "{variant}, byte {at}");
            }
            assert_eq!(read_variant(&record[..VARIANT_BYTES - 1]), None);
        }
        assert_eq!(read_variant(&[0xFF; VARIANT_BYTES]), None);
        // neither a variant of a later release nor a version is one
        let later: [u8; VARIANT_BYTES] = text_record(VARIANT_MAGIC, "later").unwrap();
        assert_eq!(read_variant(&later), None);
        assert_eq!(read_variant(&version_record("lab").unwrap()), None);
    }

    #[test]
    fn page_info_is_the_last_doubleword() {
        let info = PageInfo {
            layout: 1,
            version: 7,
        };
        let mut page = [0xFF; BOOT_PAGE_BYTES as usize];
        assert_eq!(PageInfo::of_page(&page), None);
        for (to, word) in page[2040..]
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(info.to_words())
        {
            *to = word.to_le_bytes();
        }
        assert_eq!(PageInfo::of_page(&page), Some(info));
        assert_eq!(PageInfo::of_page(&page[..2047]), None);
    }
}
