//! A switch between the standard and the lab firmware (API-85) keeps the settings, also one that only one of the two
//! has. Both keep them in the same flash with the store used here, and today both have the same ones.

use embassy_futures::block_on;
use ww_settings::fake_flash::FakeFlash;
use ww_settings::{Debounce, Key, Settings, Store};

type Flash = FakeFlash<8, 2_048>;
const BYTES: u32 = 4 * 2_048;

/// The settings of a standard firmware with one that the lab firmware does not have.
#[derive(ww_settings::Settings, Clone, Debug, PartialEq)]
struct Standard {
    #[setting(slot = 0, default = 100)]
    window_ms: u16,
    #[setting(slot = 20, default = 80)]
    http_port: u16,
}

/// The settings of a lab firmware with one that the standard firmware does not have.
#[derive(ww_settings::Settings, Clone, Debug, PartialEq)]
struct Lab {
    #[setting(slot = 0, default = 100)]
    window_ms: u16,
    #[setting(slot = 21, default = 500)]
    can_kbit: u16,
}

/// The store after a restart with `flash`: only what was written is there.
fn boot(flash: &Flash) -> Store<Flash, 512> {
    Store::new(Flash::from_image(0, flash.image()), 0..BYTES).unwrap()
}

#[test]
fn a_setting_of_one_variant_survives_the_other() {
    block_on(async {
        let mut store = boot(&Flash::new(0, 4));
        let mut standard: Settings<Standard, 64> = Settings::new(Key::USER, Debounce::default());
        standard.load(&mut store).await.unwrap();
        standard.set(0, |s| {
            s.window_ms = 7;
            s.http_port = 8080;
        });
        standard.persist(&mut store).await.unwrap();

        // the lab firmware reads the shared one, and writes both a shared one and its own
        let mut store = boot(store.flash());
        let mut lab: Settings<Lab, 64> = Settings::new(Key::USER, Debounce::default());
        lab.load(&mut store).await.unwrap();
        assert_eq!(lab.get().window_ms, 7);
        lab.set(0, |s| {
            s.window_ms = 8;
            s.can_kbit = 250;
        });
        lab.persist(&mut store).await.unwrap();

        // back to standard, with another write there
        let mut store = boot(store.flash());
        let mut standard: Settings<Standard, 64> = Settings::new(Key::USER, Debounce::default());
        standard.load(&mut store).await.unwrap();
        let expected = Standard {
            window_ms: 8,
            http_port: 8080,
        };
        assert_eq!(*standard.get(), expected);
        standard.set(0, |s| s.window_ms = 9);
        standard.persist(&mut store).await.unwrap();

        // and to lab again
        let mut store = boot(store.flash());
        let mut lab: Settings<Lab, 64> = Settings::new(Key::USER, Debounce::default());
        lab.load(&mut store).await.unwrap();
        let expected = Lab {
            window_ms: 9,
            can_kbit: 250,
        };
        assert_eq!(*lab.get(), expected);
    });
}
