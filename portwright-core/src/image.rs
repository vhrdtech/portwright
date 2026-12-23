//! A firmware image as `pw` writes it (FW-104): checked whole before a dongle reboots, and written so that a cut at any
//! moment leaves the old firmware, the new one, or the STM32 ROM bootloader.
//!
//! The boot page in page 0 starts only an image whose header is right. [FirmwareImage::write_behind_page] erases the
//! header first and writes it last, and never touches page 0. [FirmwareImage::write_whole] is for a board without this
//! boot page: there the chip's own check of the first doubleword does the same.

use std::fmt;
use std::path::Path;

/// What the boot page of a board or of an image says about itself.
pub use portwright_board::boot::image::PageInfo;
use portwright_board::boot::image::{
    BENCH_VERSION, BOOT_PAGE_BYTES, FLASH_PAGE_BYTES, FLASH_START, HEADER_BYTES, HEADER_START,
    Header, IMAGE_END, IMAGE_START, LAYOUT, VARIANT_START, VERSION_START, read_variant,
    read_version,
};
use ww_boot_rom::stm32g0::{self, DOUBLEWORD_BYTES};
use ww_boot_rom::ww_stm32_dfu::{self, DfuIo, Dfuse, FlashOptions, Image, Progress};

use crate::variant::FirmwareVariant;
use crate::{Error, Result};

/// Longest ELF read from a file.
const ELF_BYTES_MAX: u64 = crate::release::ELF_SIZE_MAX_BYTES;

/// A firmware image to write: an ELF file as the firmware's `cargo build` makes it, boot page and image header included.
pub struct FirmwareImage {
    /// All of page 0.
    boot_page: Vec<u8>,
    page: PageInfo,
    header: [u8; HEADER_BYTES],
    /// The firmware from [IMAGE_START] on, as long as the header says.
    body: Vec<u8>,
    version: Option<semver::Version>,
    variant: Option<FirmwareVariant>,
    /// The board revision a release's image is signed for, `None` for a file nobody vouches for.
    signed_revision: Option<&'static str>,
}

impl fmt::Debug for FirmwareImage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("FirmwareImage")
            .field("bytes", &self.body.len())
            .field("boot_page", &self.page)
            .field("version", &self.version)
            .field("variant", &self.variant)
            .finish_non_exhaustive()
    }
}

impl FirmwareImage {
    /// Reads a firmware ELF and checks it as the boot page does: refused before any dongle reboots.
    pub fn from_elf(bytes: &[u8]) -> Result<Self> {
        let image = Image::from_elf(bytes)
            .map_err(|e| Error::Link(format!("reading the firmware ELF: {e}")))?;
        Self::from_segments(&image)
    }

    fn from_segments(image: &Image) -> Result<Self> {
        let refuse = |why: String| Err(Error::Link(format!("the firmware ELF {why}")));
        let mut flash = vec![0xFF; (IMAGE_END - FLASH_START) as usize];
        let mut end = 0;
        for s in &image.segments {
            let at = s.addr.checked_sub(FLASH_START).map(|at| at as usize);
            let Some(to) = at.and_then(|at| flash.get_mut(at..at + s.data.len())) else {
                return refuse(format!(
                    "writes {} bytes at {:#010x}, outside the firmware's flash {FLASH_START:#010x}..{IMAGE_END:#010x}",
                    s.data.len(),
                    s.addr
                ));
            };
            to.copy_from_slice(&s.data);
            end = end.max(s.addr as usize + s.data.len());
        }
        let (boot_page, rest) = flash.split_at(BOOT_PAGE_BYTES as usize);
        let Some(page) = PageInfo::of_page(boot_page) else {
            return refuse(
                "has no boot page: it is of a release before the boot page, or not a Portwright firmware"
                    .to_owned(),
            );
        };
        if page.layout != LAYOUT {
            return refuse(format!(
                "has a boot page for flash layout {}, and this pw writes layout {LAYOUT}",
                page.layout
            ));
        }
        let (head, body) = rest.split_at((IMAGE_START - HEADER_START) as usize);
        let header = *head
            .first_chunk::<HEADER_BYTES>()
            .expect("the header area is 256 bytes");
        let version = read_version(&head[(VERSION_START - HEADER_START) as usize..])
            .and_then(|v| semver::Version::parse(v).ok());
        let bench = version
            .as_ref()
            .filter(|v: &&semver::Version| v.pre.split('.').next() == Some(BENCH_VERSION));
        if let Some(version) = bench {
            return refuse(format!(
                "is a bench image for one board ({version}), its pins are not those of this one"
            ));
        }
        let variant = read_variant(&head[(VARIANT_START - HEADER_START) as usize..]);
        let stamp = match Header::from_bytes(&header).and_then(|h| h.check(body).map(|()| h)) {
            Ok(stamp) => stamp,
            Err(why) => {
                return refuse(format!(
                    "is not stamped as a firmware the boot page starts: {why}"
                ));
            }
        };
        let body = &body[..stamp.image_bytes as usize];
        if end > IMAGE_START as usize + body.len() {
            return refuse(format!("has content behind the image, up to {end:#010x}"));
        }
        Ok(FirmwareImage {
            boot_page: boot_page.to_vec(),
            page,
            header,
            body: body.to_vec(),
            version,
            variant,
            signed_revision: None,
        })
    }

    pub fn from_elf_file(path: &Path) -> Result<Self> {
        let refuse =
            |why: &dyn fmt::Display| Error::Link(format!("reading {}: {why}", path.display()));
        let size = std::fs::metadata(path).map_err(|e| refuse(&e))?.len();
        if size > ELF_BYTES_MAX {
            return Err(refuse(&format!("bigger than {ELF_BYTES_MAX} bytes")));
        }
        Self::from_elf(&std::fs::read(path).map_err(|e| refuse(&e))?)
    }

    /// The version the image says it is, `None` when it does not say one: built before the version record.
    pub fn version(&self) -> Option<&semver::Version> {
        self.version.as_ref()
    }

    /// Which firmware of a release the image says it is, `None` when it does not say.
    pub fn variant(&self) -> Option<FirmwareVariant> {
        self.variant
    }

    /// The same image as the firmware of a release signed for boards of `revision`.
    pub(crate) fn signed_for(mut self, revision: &'static str) -> Self {
        self.signed_revision = Some(revision);
        self
    }

    /// The board revision the image is signed for, `None` for one that is not from a release.
    pub(crate) fn signed_revision(&self) -> Option<&'static str> {
        self.signed_revision
    }

    /// Bytes an update writes: the firmware and its header.
    pub fn update_bytes(&self) -> usize {
        HEADER_BYTES + self.body.len()
    }

    /// What the boot page in the image says about itself. Only [FirmwareImage::write_whole] writes that page.
    pub(crate) fn page(&self) -> PageInfo {
        self.page
    }

    /// Whether `page_0`, read from a board, is this image's boot page.
    pub(crate) fn has_page(&self, page_0: &[u8]) -> bool {
        self.boot_page == page_0
    }

    fn body(&self) -> std::result::Result<Image, ww_stm32_dfu::Error> {
        Image::from_bin(IMAGE_START, self.body.clone())
    }

    /// Writes and verifies the firmware behind the boot page, its header last. Returns the bytes written.
    pub(crate) async fn write_behind_page<I: DfuIo>(
        &self,
        dfu: &mut Dfuse<I>,
        progress: &mut impl Progress,
    ) -> std::result::Result<usize, stm32g0::Error> {
        // the boot page starts nothing from here on, before anything else changes
        dfu.to_idle().await?;
        dfu.erase_sector(HEADER_START).await?;
        let options = FlashOptions {
            align: DOUBLEWORD_BYTES as u32,
            no_verify: false,
        };
        dfu.flash(&self.body()?, &options, progress).await?;
        if let Err(e) = self.write_header(dfu).await {
            // when this fails as well nothing is lost: a header that is not whole is refused
            if dfu.to_idle().await.is_ok() {
                dfu.erase_sector(HEADER_START).await.ok();
            }
            return Err(e.into());
        }
        Ok(self.update_bytes())
    }

    /// The ROM programs doublewords in order, so the one with the header's own CRC comes last.
    async fn write_header<I: DfuIo>(
        &self,
        dfu: &mut Dfuse<I>,
    ) -> std::result::Result<(), ww_stm32_dfu::Error> {
        dfu.write(HEADER_START, &self.header, &mut |_| {}).await?;
        let back = dfu.read(HEADER_START, HEADER_BYTES, &mut |_| {}).await?;
        let differs = self.header.iter().zip(&back).position(|(w, r)| w != r);
        match differs {
            None => Ok(()),
            Some(i) => Err(ww_stm32_dfu::Error::Verify {
                addr: HEADER_START + i as u32,
                wrote: self.header[i],
                read: back[i],
            }),
        }
    }

    /// Writes and verifies boot page, header and firmware, the first doubleword of the flash last. Returns the bytes
    /// written.
    pub(crate) async fn write_whole<I: DfuIo>(
        &self,
        dfu: &mut Dfuse<I>,
        progress: &mut impl Progress,
    ) -> std::result::Result<usize, stm32g0::Error> {
        let mut image = self.body()?;
        image.add(FLASH_START, &self.boot_page)?;
        image.add(HEADER_START, &self.header)?;
        stm32g0::write_image(dfu, &image, progress).await?;
        Ok(image.len())
    }

    /// Whether `flash`, all of it from [FLASH_START] on, holds this firmware behind some boot page.
    #[cfg(test)]
    pub(crate) fn is_in(&self, flash: &[u8]) -> bool {
        let at = |address: u32| &flash[(address - FLASH_START) as usize..];
        at(HEADER_START).starts_with(&self.header) && at(IMAGE_START).starts_with(&self.body)
    }
}

/// Reads page 0 of a chip in its ROM bootloader.
pub(crate) async fn read_page<I: DfuIo>(
    dfu: &mut Dfuse<I>,
) -> std::result::Result<Vec<u8>, ww_stm32_dfu::Error> {
    dfu.to_idle().await?;
    dfu.read(FLASH_START, FLASH_PAGE_BYTES as usize, &mut |_| {})
        .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::release::mock_firmware_elf;
    use portwright_board::boot::image::version_record;

    fn segments() -> Image {
        Image::from_elf(&mock_firmware_elf([0, 25, 0])).unwrap()
    }

    fn refused(image: &Image) -> String {
        FirmwareImage::from_segments(image).unwrap_err().to_string()
    }

    /// The mock image with the byte at `address` changed.
    fn flipped(address: u32) -> Image {
        let mut image = segments();
        let s = image
            .segments
            .iter_mut()
            .rfind(|s| s.addr <= address)
            .unwrap();
        s.data[(address - s.addr) as usize] ^= 1;
        image
    }

    #[test]
    fn a_stamped_image_is_taken() {
        let image = FirmwareImage::from_segments(&segments()).unwrap();
        assert_eq!(image.page().layout, LAYOUT);
        assert!(image.update_bytes() > HEADER_BYTES);
        assert_eq!(image.version(), Some(&semver::Version::new(0, 25, 0)));
        assert_eq!(image.variant(), Some(FirmwareVariant::Standard));
        assert_eq!(image.signed_revision(), None);
    }

    /// A firmware from before the version record is still a firmware: only a release needs the version.
    #[test]
    fn an_image_without_a_version_or_a_variant_is_taken() {
        let image = FirmwareImage::from_segments(&flipped(VERSION_START)).unwrap();
        assert_eq!(image.version(), None);
        let image = FirmwareImage::from_segments(&flipped(VARIANT_START)).unwrap();
        assert_eq!(image.variant(), None);
    }

    /// Its pins are those of one bench board: `pw` must not write it, by name of a file either.
    #[test]
    fn a_bench_image_is_refused() {
        let mut image = segments();
        let s = image
            .segments
            .iter_mut()
            .rfind(|s| s.addr <= VERSION_START)
            .unwrap();
        let at = (VERSION_START - s.addr) as usize;
        let record = version_record("0.25.0-bench.b153a").unwrap();
        s.data[at..at + record.len()].copy_from_slice(&record);
        let why = refused(&image);
        assert!(why.contains("0.25.0-bench.b153a"), "{why}");
    }

    #[test]
    fn an_image_of_the_layout_without_a_boot_page_is_refused() {
        let old = Image::from_bin(FLASH_START, vec![1; 8192]).unwrap();
        let why = refused(&old);
        assert!(why.contains("has no boot page"), "{why}");
    }

    #[test]
    fn an_image_that_does_not_match_its_stamp_is_refused() {
        for (address, names) in [
            (HEADER_START, "no image header"),
            (HEADER_START + 16, "header is damaged"),
            (IMAGE_START, "does not match its CRC"),
            (IMAGE_START + 4000, "does not match its CRC"),
        ] {
            let why = refused(&flipped(address));
            assert!(why.contains("is not stamped"), "{why}");
            assert!(why.contains(names), "{address:#010x}: {why}");
        }
    }

    #[test]
    fn a_boot_page_of_another_layout_is_refused() {
        // the upper half of the last word
        let why = refused(&flipped(HEADER_START - 2));
        assert!(why.contains("for flash layout"), "{why}");
    }

    /// Neither the settings, nor the option bytes, nor anything the CRC does not cover is ever written.
    #[test]
    fn content_outside_the_image_is_refused() {
        for (address, names) in [
            (IMAGE_END, "outside the firmware's flash"),
            (IMAGE_END - 8, "content behind the image"),
            (0x1FFF_7800, "outside the firmware's flash"),
            (0x2000_0000, "outside the firmware's flash"),
        ] {
            let mut image = segments();
            image.add(address, &[1; 16][..8]).unwrap();
            let why = refused(&image);
            assert!(why.contains(names), "{address:#010x}: {why}");
        }
    }
}
