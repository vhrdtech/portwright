//! Settings kept in flash (API-19): [UserSettings] in a `ww_settings` store in the last 4 pages of bank 2
//! (`SETTINGS` in `memory.x`), served as `device.settings` and `device.label` (`src/ww/device.rs`).
//!
//! The same store has the meter's calibration under [Key::FACTORY] (FW-9, `portwright_board::calibration`): a settings
//! reset leaves it, and an update ends before `SETTINGS`. A third record, [HOLD_CHOICES], has what a person chose for the
//! levels that a program can hold (FW-127, `src/ww/holds.rs`): a settings reset clears it, in both firmwares.
//!
//! The store keeps a record of the fields not at their default, power-cut safe at every word written and byte
//! erased; a firmware of any version reads and writes back the fields of the others. The flash is read through
//! `ww_ecc_flash`: a word left half-programmed by a power cut has an uncorrectable ECC error, which reads as zeros
//! (an item the store skips) instead of an NMI on every boot. See WireWeaver `docs/api/settings.md`.
//!
//! Writes and erases use embassy's blocking driver: a write of a record programs a few dozen double words (56 µs
//! each), a page erase takes ~25 ms. The code runs from bank 1 (and the first KiB of bank 2), so only code that
//! happens to sit in bank 2 waits during an erase; the executor waits for both. `Store::maintain` does the erase
//! ahead of the write that needs it, called from the server task after a write was answered.

use defmt::{info, warn};
use embassy_stm32::flash::{Blocking, FLASH_BASE, Flash};
use embassy_stm32::{Peri, peripherals};
use portwright_api::{ButtonAction, MeterDeadband, SwdPort, VbusMode};
use portwright_board::calibration::{self, Calibration};
use portwright_board::power::{CUT_CURRENT_DEFAULT_MA, REVERSE_MARGIN_DEFAULT_MV};
use static_cell::StaticCell;
use wire_weaver::shrink_wrap::ArrayString;
use ww_ecc_flash::EccSafeFlash;
use ww_settings::{Debounce, Key};
use ww_si::{Ampere, Second, Volt};
use ww_uart::{DataBits, Mode, Parity, StopBits, UartConfig};
use ww_user_info::{MAX_NAME_LEN, MAX_NOTES_LEN};

/// Biggest record of [UserSettings] (every field set, the longest label and notes: about 360 bytes) and the store's
/// buffer for one item. The current records, with the choices for a hold (144 bytes) and the calibration, must stay under
/// half a 2 KiB page.
const RECORD_LEN: usize = 512;

/// What a person chose for each level that a program can hold (FW-127).
pub const HOLD_CHOICES: Key = Key(2);

pub type SettingsFlash = EccSafeFlash<Flash<'static, Blocking>>;
pub type Store = ww_settings::Store<SettingsFlash, RECORD_LEN>;
pub type User = ww_settings::Settings<UserSettings, RECORD_LEN>;

/// What users change, in [Key::USER]. A slot belongs to its field for good: a removed field's slot goes into
/// `#[settings(retired(..))]`, see WireWeaver `docs/evolution/rules_settings.md`.
///
/// Retired: slot 6, `uart_plug` with the back-feed guard off by default (FW-85). A stored slot 6 could only hold
/// the guard off, as nothing could set it on, so `uart_plug` took slot 7 rather than a new default: a record that
/// stored a baud rate kept the old flag with it. Its line settings go back to 115200 8N1 once.
#[derive(ww_settings::Settings, Clone, Debug, PartialEq)]
#[settings(retired(6))]
pub struct UserSettings {
    /// `device.label.name`.
    #[setting(slot = 0, default = ArrayString::new())]
    pub label: ArrayString<{ MAX_NAME_LEN.get() as usize }>,
    /// `device.label.notes`.
    #[setting(slot = 1, default = ArrayString::new())]
    pub notes: ArrayString<{ MAX_NOTES_LEN.get() as usize }>,
    /// `plug.vbus_mode` at boot.
    #[setting(slot = 2, default = VbusMode::ForceOff)]
    pub plug_vbus_at_boot: VbusMode,
    /// `inputs.button_action` at boot.
    #[setting(slot = 3, default = ButtonAction::Off)]
    pub button_action: ButtonAction,
    /// `meter.window` at boot.
    #[setting(slot = 4, default = Second::micro(crate::adc::DEFAULT_WINDOW_US as i32))]
    pub meter_window: Second,
    /// `meter.deadband` at boot.
    #[setting(slot = 5, default = default_deadband())]
    pub meter_deadband: MeterDeadband,
    /// `uart[0]` default config (API-14); the serial port takes only its back-feed guard (API-20).
    #[setting(slot = 7, default = default_uart())]
    pub uart_plug: UartConfig,
    /// The current at which the comparator cuts plug VBUS (`src/pwr_cut.rs`, FW-76).
    #[setting(slot = 8, default = Ampere::milli(CUT_CURRENT_DEFAULT_MA))]
    pub plug_vbus_cut_current: Ampere,
    /// `vio.level` at boot, 0 V: VIO stays off (FW-110).
    #[setting(slot = 9, default = Volt::milli(0i32))]
    pub vio_at_boot: Volt,
    /// How far plug VBUS may be above the receptacle's (`src/adc.rs`, FW-112).
    #[setting(slot = 12, default = Volt::milli(REVERSE_MARGIN_DEFAULT_MV))]
    pub plug_vbus_reverse_margin: Volt,
    /// `swd.port` (FW-116).
    #[setting(slot = 13, default = SwdPort::Plug)]
    pub swd_port: SwdPort,
}

/// 20 mV and 10 mA, what `meter.deadband` starts with.
pub fn default_deadband() -> MeterDeadband {
    MeterDeadband {
        voltage: Volt::milli(20i32),
        current: Ampere::milli(10i32),
    }
}

/// 115200 8N1, no flow control, the back-feed guard on, V_SBU left as it is.
fn default_uart() -> UartConfig {
    UartConfig {
        baud_rate: ww_si::Baud::base(115_200u32),
        data_bits: DataBits::Eight,
        parity: Parity::None,
        stop_bits: StopBits::Stop1,
        mode: Mode::Asynchronous,
        prevent_back_feed: true,
        io_level: None,
        idle_chars: ww_si::Fixed::new(ww_uart::IDLE_CHARS_DEFAULT),
    }
}

unsafe extern "C" {
    /// `SETTINGS` in `memory.x`, as offsets from the start of flash.
    static __settings_start: u8;
    static __settings_end: u8;
}

static STORE: StaticCell<Store> = StaticCell::new();
static USER: StaticCell<User> = StaticCell::new();

/// Opens the store, hands the meter's calibration to the ADC task and loads [UserSettings]: defaults for what isn't
/// stored, all of them when the flash can't be read or holds a record of a newer format (left alone, see
/// [ww_settings::Settings::is_read_only]). Both live in statics: moved by value through the boot futures they would take their size a few times over in RAM.
pub async fn open(
    flash: Peri<'static, peripherals::FLASH>,
) -> (&'static mut Store, &'static mut User) {
    // linker symbols: only their addresses mean something, here offsets
    let range = (&raw const __settings_start) as u32..(&raw const __settings_end) as u32;
    // SAFETY: embassy's `Flash` offsets start at FLASH_BASE, which is where its memory is mapped
    let flash = unsafe { EccSafeFlash::new(Flash::new_blocking(flash), FLASH_BASE as u32) };
    let store = match Store::new(flash, range) {
        Ok(store) => STORE.init(store),
        // memory.x gives 4 whole pages, so this is a build mistake
        Err(_) => defmt::panic!("SETTINGS in memory.x is not a range of at least 2 whole pages"),
    };
    load_calibration(store).await;
    let user = USER.init(User::new(Key::USER, Debounce::default()));
    match user.load(store).await {
        Ok(report) => info!("settings: {}", report),
        Err(e) => {
            cnt::bkp_cnt!(settings_load_errors: u32, warn);
            warn!("settings not loaded, defaults: {}", e);
        }
    }
    if user.is_read_only() {
        warn!(
            "settings: record of a newer format, kept; writes refused until device.settings.reset"
        );
    }
    (store, user)
}

/// The stored calibration to the ADC task. Without a good one the readings stay nominal: a damaged record is no
/// record, not a wrong one.
async fn load_calibration(store: &mut Store) {
    let mut record = [0; calibration::RECORD_LEN];
    match store.fetch(Key::FACTORY, &mut record).await {
        Ok(None) => info!("meter: not calibrated"),
        Ok(Some(len)) => match record.get(..len).and_then(Calibration::decode) {
            Some(c) => {
                info!("meter: {}", c);
                crate::adc::set_calibration(c);
            }
            None => {
                cnt::cnt!(meter_calibration_bad: u32, warn);
                warn!("meter: calibration record not usable, nominal readings");
            }
        },
        // also a longer record, of a newer format
        Err(e) => {
            cnt::cnt!(meter_calibration_bad: u32, warn);
            warn!("meter: calibration not read, nominal readings: {}", e);
        }
    }
}

/// Whether the store holds a calibration record, a usable one or not; also when it can't be read, so that nothing is
/// written over unasked.
pub async fn has_calibration_record(store: &mut Store) -> bool {
    let mut record = [0; calibration::RECORD_LEN];
    !matches!(store.fetch(Key::FACTORY, &mut record).await, Ok(None))
}

/// Forgets what a person chose for the levels that a program can hold, in a firmware without holds: a choice to go on
/// without a host must not come back with the lab firmware after a settings reset. `reset` is the user record a reset
/// just wrote. It names no field, so it says "all defaults" for every group. The `code` of the `Fault` on an error
/// ([fault_code]).
#[cfg(not(feature = "holds"))]
pub async fn clear_hold_choices(store: &mut Store, reset: &User) -> Result<(), u32> {
    let mut record = [0; RECORD_LEN];
    if matches!(store.fetch(HOLD_CHOICES, &mut record).await, Ok(None)) {
        return Ok(());
    }
    let cleared = store.store(HOLD_CHOICES, reset.stored_record()).await;
    cleared.map_err(|e| {
        let e = ww_settings::Error::from(e);
        cnt::cnt!(settings_write_errors: u32, warn);
        warn!("holds: choices not cleared: {}", e);
        fault_code(&e)
    })
}

/// Writes `calibration` over the one stored, if any, or the `code` of the `Fault` ([fault_code]). A power cut leaves
/// the old or the new one.
pub async fn store_calibration(store: &mut Store, calibration: Calibration) -> Result<(), u32> {
    let record = calibration.encode();
    store.store(Key::FACTORY, &record).await.map_err(|e| {
        let e = ww_settings::Error::from(e);
        cnt::cnt!(settings_write_errors: u32, warn);
        warn!("meter: calibration not written: {}", e);
        fault_code(&e)
    })
}

/// The `code` of the `Fault` a settings write answers with (`device.settings`, `device.label`):
/// 1 the flash failed, 2 a record of a newer format is stored and kept (`device.settings.reset` overwrites it),
/// 3 the record doesn't fit (a bug: [RECORD_LEN] is sized for every field at its longest).
pub fn fault_code(e: &ww_settings::Error<ww_ecc_flash::Error<embassy_stm32::flash::Error>>) -> u32 {
    use ww_settings::{Error, StoreError};
    match e {
        Error::Store(StoreError::Flash(_)) => 1,
        Error::ReadOnly => 2,
        Error::Store(_) | Error::TooBig(_) => 3,
    }
}
