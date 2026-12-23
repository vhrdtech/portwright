//! Writes the image header into a linked firmware ELF and takes the boot page out of its own ELF (FW-104). The header is
//! `portwright_boot`'s; this crate only finds the bytes.

mod elf;

use std::fmt;

use portwright_boot::image::{
    BOOT_PAGE_BYTES, FLASH_START, HEADER_BYTES, HEADER_START, Header, IMAGE_END, IMAGE_START,
    PageInfo, Refused,
};

/// Unused flash between two parts of an image that is still taken as a gap and filled. More is a linker script gone
/// wrong.
const GAP_MAX_BYTES: usize = 256;

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// The file is not a firmware ELF.
    Elf(&'static str),
    /// Nothing is linked where the header goes.
    NoHeaderSpace,
    /// Something is linked outside the boot page, the header and the image.
    Outside(u32),
    /// A hole in the image.
    Gap { address: u32, bytes: usize },
    /// The image is empty or too long.
    Image(Refused),
    /// The ELF of the boot page has no page of it.
    NoPage,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Elf(why) => f.write_str(why),
            Error::NoHeaderSpace => write!(f, "nothing is linked at {HEADER_START:#010x}"),
            Error::Outside(address) => write!(f, "{address:#010x} is not in the firmware's flash"),
            Error::Gap { address, bytes } => {
                write!(f, "{bytes} bytes at {address:#010x} are not linked")
            }
            Error::Image(why) => write!(f, "the image is refused: {why}"),
            Error::NoPage => write!(f, "no boot page of {BOOT_PAGE_BYTES} bytes in the file"),
        }
    }
}

impl std::error::Error for Error {}

/// Writes the header into the firmware `elf`. The image is what the ELF loads from [`IMAGE_START`] on, with gaps and
/// the end up to a whole doubleword as blank flash.
pub fn stamp(elf: &mut [u8]) -> Result<Header, Error> {
    let segments = elf::segments(elf)?;
    let mut image = Vec::new();
    let mut header_at = None;
    for s in segments {
        let end = s.address as usize + s.bytes;
        if s.address >= IMAGE_START && end <= IMAGE_END as usize {
            let at = (s.address - IMAGE_START) as usize;
            let bytes = at - image.len();
            if bytes > GAP_MAX_BYTES {
                let address = IMAGE_START + image.len() as u32;
                return Err(Error::Gap { address, bytes });
            }
            image.resize(at, 0xFF);
            image.extend_from_slice(&elf[s.offset..s.offset + s.bytes]);
        } else if s.address >= FLASH_START && end <= IMAGE_START as usize {
            if s.address <= HEADER_START && end >= HEADER_START as usize + HEADER_BYTES {
                header_at = Some(s.offset + (HEADER_START - s.address) as usize);
            }
        } else {
            return Err(Error::Outside(s.address));
        }
    }
    let header_at = header_at.ok_or(Error::NoHeaderSpace)?;
    image.resize(image.len().next_multiple_of(8), 0xFF);
    let header = Header::of(&image).map_err(Error::Image)?;
    elf[header_at..header_at + HEADER_BYTES].copy_from_slice(&header.to_bytes());
    Ok(header)
}

/// The boot page from its own `elf`: exactly page 0, and it says what it is.
pub fn page(elf: &[u8]) -> Result<(&[u8], PageInfo), Error> {
    let segments = elf::segments(elf)?;
    let [s] = segments[..] else {
        return Err(Error::NoPage);
    };
    let page = &elf[s.offset..s.offset + s.bytes];
    if s.address != FLASH_START || page.len() != BOOT_PAGE_BYTES as usize {
        return Err(Error::NoPage);
    }
    let info = PageInfo::of_page(page).ok_or(Error::NoPage)?;
    Ok((page, info))
}

/// The flash from [`FLASH_START`] to the end of what the ELF loads: gaps and the end up to a whole doubleword as blank
/// flash. Also for a firmware without a boot page.
pub fn flash(elf: &[u8]) -> Result<Vec<u8>, Error> {
    let mut flash = Vec::new();
    for s in elf::segments(elf)? {
        if s.address < FLASH_START || s.address as usize + s.bytes > IMAGE_END as usize {
            return Err(Error::Outside(s.address));
        }
        let at = (s.address - FLASH_START) as usize;
        let bytes = at - flash.len();
        if bytes > GAP_MAX_BYTES {
            let address = FLASH_START + flash.len() as u32;
            return Err(Error::Gap { address, bytes });
        }
        flash.resize(at, 0xFF);
        flash.extend_from_slice(&elf[s.offset..s.offset + s.bytes]);
    }
    flash.resize(flash.len().next_multiple_of(8), 0xFF);
    Ok(flash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flash_is_what_the_elf_loads() {
        let file = elf(&[(FLASH_START + 8, &[2; 3]), (FLASH_START, &[1; 4])]);
        let mut expected = vec![1; 4];
        expected.extend([0xFF; 4]);
        expected.extend([2; 3]);
        expected.extend([0xFF; 5]);
        assert_eq!(flash(&file), Ok(expected));
        let far = FLASH_START + 0x1000;
        let gap = Error::Gap {
            address: FLASH_START + 4,
            bytes: 0xFFC,
        };
        assert_eq!(
            flash(&elf(&[(FLASH_START, &[1; 4]), (far, &[1; 4])])),
            Err(gap)
        );
        let settings = elf(&[(IMAGE_END, &[0; 8])]);
        assert_eq!(flash(&settings), Err(Error::Outside(IMAGE_END)));
    }

    /// An ELF that loads each part at its address, the parts one after the other in the file.
    fn elf(parts: &[(u32, &[u8])]) -> Vec<u8> {
        let mut elf = vec![0; 52 + 32 * parts.len()];
        elf[..6].copy_from_slice(b"\x7fELF\x01\x01");
        elf[28] = 52;
        elf[42] = 32;
        elf[44] = parts.len() as u8;
        for (i, (address, content)) in parts.iter().enumerate() {
            let (at, offset) = (52 + 32 * i, elf.len() as u32);
            // type, offset, virtual address (RAM, not used), load address, bytes
            let fields = [1, offset, 0x2000_0000, *address, content.len() as u32];
            for (to, field) in elf[at..].chunks_mut(4).zip(fields) {
                to.copy_from_slice(&field.to_le_bytes());
            }
            elf.extend_from_slice(content);
        }
        elf
    }

    const SPACE: (u32, &[u8]) = (HEADER_START, &[0xFF; 256]);

    #[test]
    fn stamps_the_image_as_it_is_in_the_flash() {
        // out of order, a gap of 4 bytes and an end that is no doubleword
        let mut file = elf(&[(IMAGE_START + 12, &[2; 5]), SPACE, (IMAGE_START, &[1; 8])]);
        let header = stamp(&mut file).unwrap();
        let mut image = vec![1; 8];
        image.extend([0xFF; 4]);
        image.extend([2; 5]);
        image.extend([0xFF; 7]);
        assert_eq!(header, Header::of(&image).unwrap());
        let segments = elf::segments(&file).unwrap();
        let at = segments
            .iter()
            .find(|s| s.address == HEADER_START)
            .unwrap()
            .offset;
        let written: [u8; HEADER_BYTES] = file[at..at + HEADER_BYTES].try_into().unwrap();
        assert_eq!(Header::from_bytes(&written), Ok(header));
        assert!(file[at + HEADER_BYTES..at + 256].iter().all(|b| *b == 0xFF));
    }

    #[test]
    fn what_cannot_be_stamped_is_refused() {
        let image = (IMAGE_START, &[1u8; 8][..]);
        let stamp = |parts: &[(u32, &[u8])]| stamp(&mut elf(parts)).unwrap_err();
        assert_eq!(stamp(&[image]), Error::NoHeaderSpace);
        assert_eq!(stamp(&[SPACE]), Error::Image(Refused::Length(0)));
        assert_eq!(
            stamp(&[SPACE, image, (IMAGE_END, &[0; 8])]),
            Error::Outside(IMAGE_END)
        );
        assert_eq!(
            stamp(&[SPACE, image, (IMAGE_START + 0x1000, &[0; 8])]),
            Error::Gap {
                address: IMAGE_START + 8,
                bytes: 0xFF8
            }
        );
        assert!(matches!(
            stamp(&[SPACE, image, (IMAGE_START + 4, &[0; 8])]),
            Error::Elf(_)
        ));
        for cut in 0..52 {
            let mut file = elf(&[SPACE, image]);
            file.truncate(cut);
            assert!(super::stamp(&mut file).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn page_is_whole_and_says_what_it_is() {
        let info = PageInfo {
            layout: 1,
            version: 3,
        };
        let mut content = vec![0xFF; 2048];
        assert_eq!(page(&elf(&[(FLASH_START, &content)])), Err(Error::NoPage));
        for (i, word) in info.to_words().into_iter().enumerate() {
            content[2040 + 4 * i..2044 + 4 * i].copy_from_slice(&word.to_le_bytes());
        }
        let file = elf(&[(FLASH_START, &content)]);
        assert_eq!(page(&file), Ok((&content[..], info)));
        assert_eq!(page(&elf(&[(HEADER_START, &content)])), Err(Error::NoPage));
    }
}
