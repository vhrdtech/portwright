//! What a person chose for a hold (FW-127) in the settings store of the firmware, beside the records of the firmware
//! before it: these stay as they are, and the choices start as the API declares.

use embassy_futures::block_on;
use portwright_board::calibration::{Calibration, Constants, RECORD_LEN};
use ww_lifecycle_device::RECORD_LEN as CHOICES_LEN;
use ww_lifecycle_device::stored::LifecycleSettings;
use ww_settings::fake_flash::FakeFlash;
use ww_settings::{Debounce, Key, Settings, Store};

type Flash = FakeFlash<8, 2_048>;
const BYTES: u32 = 4 * 2_048;
/// `HOLD_CHOICES` of `fw/portwright/src/settings.rs`.
const HOLD_CHOICES: Key = Key(2);

/// The user's settings, shortened.
#[derive(ww_settings::Settings, Clone, Debug, PartialEq)]
struct User {
    #[setting(slot = 0, default = 100)]
    window_ms: u16,
}

type UserSettings = Settings<User, 512>;
type Choices = Settings<LifecycleSettings, CHOICES_LEN>;

/// The store after a restart with `flash`: only what was written is there.
fn boot(flash: &Flash) -> Store<Flash, 512> {
    Store::new(Flash::from_image(0, flash.image()), 0..BYTES).unwrap()
}

async fn user(store: &mut Store<Flash, 512>) -> UserSettings {
    let mut user = UserSettings::new(Key::USER, Debounce::default());
    let report = user.load(store).await.unwrap();
    assert!(report.unreadable.is_none(), "{report:?}");
    user
}

async fn choices(store: &mut Store<Flash, 512>) -> Choices {
    let mut choices = Choices::new(HOLD_CHOICES, Debounce::default());
    let report = choices.load(store).await.unwrap();
    assert!(report.unreadable.is_none(), "{report:?}");
    choices
}

fn calibration() -> Calibration {
    let constants = Constants {
        vbus_in_offset_mv: -12,
        ..Constants::default()
    };
    Calibration::new(constants).unwrap()
}

async fn stored_calibration(store: &mut Store<Flash, 512>) -> Option<Calibration> {
    let mut record = [0; RECORD_LEN];
    let len = store.fetch(Key::FACTORY, &mut record).await.unwrap()?;
    Calibration::decode(&record[..len])
}

/// What a firmware before the choices leaves in the flash.
async fn earlier_firmware() -> Store<Flash, 512> {
    let mut store = boot(&Flash::new(0, 4));
    let mut earlier = user(&mut store).await;
    earlier.set(0, |s| s.window_ms = 7);
    earlier.persist(&mut store).await.unwrap();
    let record = calibration().encode();
    store.store(Key::FACTORY, &record).await.unwrap();
    store
}

#[test]
fn settings_of_an_earlier_firmware_load_and_outlive_the_choices() {
    block_on(async {
        let mut earlier = earlier_firmware().await;
        let mut store = boot(earlier.flash());
        assert!(choices(&mut store).await.get().levels.is_empty());
        // many choices, over several pages of the store
        for n in 0..500u32 {
            let record = [n as u8; CHOICES_LEN];
            store.store(HOLD_CHOICES, &record).await.unwrap();
        }
        let mut store = boot(store.flash());
        assert_eq!(user(&mut store).await.get().window_ms, 7);
        assert_eq!(stored_calibration(&mut store).await, Some(calibration()));
    });
}

/// The standard firmware has no holds. At a settings reset it writes the user's empty record under the key of the
/// choices, and the lab firmware reads that as no choice.
#[test]
fn the_reset_record_of_the_user_says_no_choice() {
    block_on(async {
        let mut store = earlier_firmware().await;
        store.store(HOLD_CHOICES, &[0xa5; 24]).await.unwrap();
        let mut user = user(&mut store).await;
        user.reset_to_defaults(0);
        user.persist(&mut store).await.unwrap();
        assert!(!user.stored_record().is_empty());
        let reset = store.store(HOLD_CHOICES, user.stored_record()).await;
        reset.unwrap();

        let mut store = boot(store.flash());
        assert!(choices(&mut store).await.get().levels.is_empty());
        assert_eq!(stored_calibration(&mut store).await, Some(calibration()));
    });
}
