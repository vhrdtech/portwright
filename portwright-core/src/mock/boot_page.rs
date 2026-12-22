//! The boot page of a simulated chip (FW-104): the decision of `portwright_boot`, made over the simulated flash.

use portwright_board::boot::image::{
    BOOT_PAGE_BYTES, FLASH_START, HEADER_BYTES, HEADER_START, Header, IMAGE_START, LAYOUT, PageInfo,
};
use portwright_board::boot::{BootWord, Entry, ImageCheck, Next, decide};
use portwright_boot::BOOT_PAGE;
use ww_stm32_dfu::sim::SimStm32Dfu;

use super::release::{MOCK_HEADER_BYTES, MockFirmware};

/// What the boot page in this pw's images says about itself.
pub(super) fn this_page() -> PageInfo {
    PageInfo::of_page(BOOT_PAGE).expect("the built boot page says what it is")
}

/// The built boot page with another version or layout.
pub(crate) fn page_as(info: PageInfo) -> Vec<u8> {
    let mut page = BOOT_PAGE.to_vec();
    let at = page.len() - 8;
    for (to, word) in page[at..].as_chunks_mut().0.iter_mut().zip(info.to_words()) {
        *to = word.to_le_bytes();
    }
    page
}

/// The boot page in the flash, `None` for a firmware of the layout before it.
pub(super) fn page_in(flash: &SimStm32Dfu) -> Option<PageInfo> {
    PageInfo::of_page(&flash.memory(FLASH_START, BOOT_PAGE_BYTES as usize))
}

struct Flash<'a>(&'a SimStm32Dfu);

impl Flash<'_> {
    fn header(&self) -> Option<Header> {
        let header = self.0.memory(HEADER_START, HEADER_BYTES);
        Header::from_bytes(header.first_chunk()?).ok()
    }
}

impl ImageCheck for Flash<'_> {
    fn is_header_right(&mut self) -> bool {
        self.header().is_some()
    }

    fn is_image_right(&mut self) -> bool {
        self.header().is_some_and(|h| {
            let image = self.0.memory(IMAGE_START, h.image_bytes as usize);
            h.check(&image).is_ok()
        })
    }
}

/// Where a chip whose flash is not empty ends up.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    /// A firmware runs, of this version when it is one of [super::release::mock_firmware_elf].
    Firmware(Option<[u32; 3]>),
    Rom,
}

/// Starts the chip with the boot word `word`, over and over while the firmware crashes, as the boot page does.
pub(super) fn start(flash: &SimStm32Dfu, mut entry: Entry, word: &mut BootWord) -> Outcome {
    match page_in(flash) {
        // whatever is there runs: nothing counts its starts for the simulation
        None => return Outcome::Firmware(None),
        Some(page) if page.layout != LAYOUT => return Outcome::Firmware(None),
        Some(_) => {}
    }
    loop {
        let decision = decide(entry, *word, &mut Flash(flash));
        *word = decision.word;
        entry = Entry::Reset;
        match decision.next {
            Next::ResetOnce => {}
            Next::Rom => return Outcome::Rom,
            Next::Firmware => {
                let firmware = MockFirmware::read(&flash.memory(IMAGE_START, MOCK_HEADER_BYTES));
                if firmware.is_none_or(|f| !f.crashes) {
                    *word = word.healthy();
                    return Outcome::Firmware(firmware.map(|f| f.version));
                }
            }
        }
    }
}
