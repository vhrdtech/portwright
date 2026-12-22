//! The calibration record (FW-9) in the settings store the firmware keeps it in: what leaves it alone, and a power cut
//! at any step of a replacement.

use embassy_futures::block_on;
use portwright_board::calibration::{Calibration, Constants, RECORD_LEN};
use ww_settings::fake_flash::FakeFlash;
use ww_settings::{Key, Store};

/// The STM32G0's: 8 byte words with ECC, 2 KiB pages.
type Flash = FakeFlash<8, 2_048>;
/// The firmware's store (`fw/portwright/src/settings.rs`).
type Settings = Store<Flash, 512>;

const PAGES: usize = 4;
const BYTES: u32 = PAGES as u32 * 2_048;

fn calibration(offset_mv: i32) -> Calibration {
    Calibration::new(Constants {
        vbus_in_offset_mv: offset_mv,
        current_gain_ppm: 12_345,
        ..Constants::default()
    })
    .unwrap()
}

/// The board starts with what the flash holds.
fn boot(mut flash: Flash) -> Settings {
    flash.power_on();
    Store::new(flash, 0..BYTES).unwrap()
}

/// What the firmware reads at boot.
async fn load(store: &mut Settings) -> Option<Calibration> {
    let mut record = [0; RECORD_LEN];
    let len = store.fetch(Key::FACTORY, &mut record).await.unwrap()?;
    Calibration::decode(&record[..len])
}

/// A store that holds `old` and user settings, written often enough that the next record goes to a page that is not
/// erased yet: a replacement then takes every step there is.
async fn before_a_page_change(old: Calibration) -> Flash {
    let mut store = boot(Flash::new(0, PAGES));
    store.store(Key::FACTORY, &old.encode()).await.unwrap();
    for n in 0..1_000u32 {
        store.store(Key::USER, &[n as u8; 100]).await.unwrap();
        let flash = store.flash().clone();
        let erases = flash.stats().page_erases;
        let mut trial = boot(flash.clone());
        trial.store(Key::FACTORY, &old.encode()).await.unwrap();
        // every page was written before, so the erase is of a page in use
        if n > 200 && trial.flash().stats().page_erases > erases {
            return flash;
        }
    }
    panic!("no write of the record erased a page");
}

#[test]
fn a_power_cut_in_a_replacement_leaves_the_old_or_the_new_one() {
    block_on(async {
        let (old, new) = (calibration(-20), calibration(35));
        let start = before_a_page_change(old).await;
        let mut whole = boot(start.clone());
        whole.store(Key::FACTORY, &new.encode()).await.unwrap();
        let steps = whole.flash().stats().steps - start.stats().steps;
        assert!(steps > 2_048, "a page erase and the writes: {steps}");

        let (mut kept, mut replaced) = (0, 0);
        // the bytes of the erase are alike: a sample of them, and every step around it. The last round has no cut.
        for step in (1..=steps + 1).filter(|s| *s < 64 || s + 64 > steps || s.is_multiple_of(61)) {
            let mut store = boot(start.clone());
            store.flash().cut_after(step);
            // the error of the cut: what counts is what the next boot finds
            let _ = store.store(Key::FACTORY, &new.encode()).await;
            let mut store = boot(store.into_flash());
            match load(&mut store).await {
                Some(c) if c == old => kept += 1,
                Some(c) if c == new => replaced += 1,
                other => panic!("cut at step {step} of {steps}: {other:?}"),
            }
            // the board can be calibrated after it
            store.store(Key::FACTORY, &new.encode()).await.unwrap();
            assert_eq!(load(&mut boot(store.into_flash())).await, Some(new));
        }
        assert!(kept > 0 && replaced > 0, "{kept} kept, {replaced} replaced");
    });
}

#[test]
fn a_settings_reset_and_many_writes_keep_it() {
    block_on(async {
        let c = calibration(8);
        let mut store = boot(Flash::new(0, PAGES));
        store.store(Key::FACTORY, &c.encode()).await.unwrap();
        for n in 0..500u32 {
            store.store(Key::USER, &[n as u8; 200]).await.unwrap();
        }
        assert!(store.flash().stats().page_erases > 4, "the record moved");
        // a settings reset stores the empty record of the user settings
        store.store(Key::USER, &[]).await.unwrap();
        assert_eq!(load(&mut boot(store.into_flash())).await, Some(c));
    });
}

#[test]
fn a_board_without_one_reads_nominal() {
    block_on(async {
        let mut store = boot(Flash::new(0, PAGES));
        assert_eq!(load(&mut store).await, None);
    });
}

/// `meter.store_calibration` tells a board without a record from one it can't use by the store's `Ok(None)`: a longer
/// record, a shorter one and one of another format are none.
#[test]
fn a_record_that_is_not_usable_is_still_a_record() {
    block_on(async {
        let mut format = calibration(8).encode();
        format[0] += 1;
        let records: [&[u8]; 3] = [&[9; RECORD_LEN + 1], &[9; 3], &format];
        for bytes in records {
            let mut store = boot(Flash::new(0, PAGES));
            store.store(Key::FACTORY, bytes).await.unwrap();
            let mut record = [0; RECORD_LEN];
            let found = store.fetch(Key::FACTORY, &mut record).await;
            assert!(!matches!(found, Ok(None)), "{} bytes", bytes.len());
        }
    });
}

/// An update writes the image and nothing past its end, where the settings start: `memory.x` agrees with the boot
/// page about the address.
#[test]
fn an_update_ends_before_the_settings() {
    let memory = include_str!("../../../fw/portwright/memory.x");
    let settings = memory
        .lines()
        .find_map(|l| l.trim().strip_prefix("SETTINGS : ORIGIN = 0x"))
        .and_then(|l| l.split(',').next())
        .and_then(|hex| u32::from_str_radix(hex, 16).ok());
    assert_eq!(settings, Some(portwright_board::boot::image::IMAGE_END));
}
