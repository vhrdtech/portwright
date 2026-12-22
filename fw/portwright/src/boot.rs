//! The firmware's side of the boot page (`fw/boot_page`, FW-104): the reboots `device.boot.reboot` asks for
//! (`src/ww/boot.rs`) and the healthy mark. The page starts this firmware, counts its starts and goes to the ROM
//! bootloader; the two talk through the boot word in TAMP_BKP4R ([`BootWord`]).
//!
//! - `reboot(Updater)`: [reboot_task] writes the ROM request into the boot word and resets (FW-12): USB DFU behind the
//!   hub, which `pw fw update` writes.
//! - The hub stays up through those resets: a pull-up holds its RESET_N (`src/hub.rs`). After a power-on it comes up
//!   without this firmware (notes_b153b.md N8), so the ROM's USB is always seen.
//! - [healthy_task] clears the count of failed starts once USB is configured or the firmware has run
//!   `HEALTHY_AFTER_S` (FW-45). After `BOOT_LOOP_LIMIT` starts without that the page goes to the ROM bootloader, and
//!   the next firmware reports it in `device.dfu.node` as `Outcome::Recovery` ([fell_back]).
//! - [watchdog_task] feeds the watchdog the page started: a main executor that hangs is reset.

use core::sync::atomic::{AtomicBool, Ordering};
use cortex_m::peripheral::SCB;
use defmt::{info, unwrap, warn};
use embassy_futures::select::{Either, select};
use embassy_stm32::pac;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::Timer;
use portwright_board::boot::image::{PAGE_INFO_START, PageInfo};
use portwright_board::boot::{
    BOOT_LOOP_LIMIT, BootWord, HEALTHY_AFTER_S, SERIAL_LEN, TAMP_BKP_BOOT, rom_serial, watchdog,
};
use static_cell::StaticCell;

fn boot_register() -> *mut u32 {
    TAMP_BKP_BOOT as *mut u32
}

/// Read-modify-write of the boot word at run time (backup registers writable since `init::init`): the tasks that
/// write it and the early boot never run at the same time, the critical section keeps an interrupt out of the way.
fn update_word(f: impl FnOnce(BootWord) -> BootWord) -> BootWord {
    cortex_m::interrupt::free(|_| {
        // SAFETY: TAMP_BKP4R, clocked and writable since init::init
        unsafe {
            let word = f(BootWord::from_word(boot_register().read_volatile()));
            boot_register().write_volatile(word.word());
            word
        }
    })
}

/// The ROM bootloader took over after a boot loop before this firmware ([BootWord::fell_back], set by [keep_word]).
static FELL_BACK: AtomicBool = AtomicBool::new(false);

/// The ROM bootloader took over after a boot loop (FW-45) and no update was requested since: `device.dfu.node`'s
/// last result.
pub fn fell_back() -> bool {
    FELL_BACK.load(Ordering::Relaxed)
}

/// The boot word as the boot page left it, for [keep_word]. Before the HAL init, which resets the backup domain at the
/// first start after a power-on.
pub fn page_word() -> BootWord {
    pac::RCC.apbenr1().modify(|w| w.set_rtcapben(true));
    let _ = pac::RCC.apbenr1().read(); // the clock is on before the access
    // SAFETY: TAMP_BKP4R, clocked
    BootWord::from_word(unsafe { boot_register().read_volatile() })
}

/// Writes the [page_word] back once the backup registers are writable (`init::init`), and logs what it says.
pub fn keep_word(word: BootWord) {
    update_word(|_| word);
    FELL_BACK.store(word.fell_back, Ordering::Relaxed);
    if word.fell_back {
        warn!("boot: the ROM bootloader took over after a boot loop before this firmware (FW-45)");
    }
    if word.unhealthy_boots > 1 {
        warn!(
            "boot: {=u8} in a row without a healthy mark, the ROM bootloader after {=u8} (FW-45)",
            word.unhealthy_boots, BOOT_LOOP_LIMIT
        );
    }
}

/// What the boot page in the flash says about itself: an update never writes it, so it can be another than the one
/// this firmware was built with. `None` when none is there.
pub fn page_info() -> Option<PageInfo> {
    let info = PAGE_INFO_START as *const [u32; 2];
    // SAFETY: aligned main flash, always mapped, written by no firmware
    PageInfo::from_words(unsafe { info.read_volatile() })
}

/// Set by `src/ww/mod.rs`'s USB handler when the device is configured: a healthy boot.
static USB_CONFIGURED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// USB is configured: this boot is healthy ([healthy_task]).
pub fn usb_configured() {
    USB_CONFIGURED.signal(());
}

/// Marks the boot healthy once USB is configured or the firmware has run [HEALTHY_AFTER_S] (a dongle that only
/// charges never sees a USB host): the boot-loop count starts over (FW-45).
#[embassy_executor::task]
pub async fn healthy_task() {
    let why = match select(USB_CONFIGURED.wait(), Timer::after_secs(HEALTHY_AFTER_S)).await {
        Either::First(()) => "USB configured",
        Either::Second(()) => "up long enough",
    };
    update_word(BootWord::healthy);
    info!("boot: healthy ({=str})", why);
}

/// Feeds the watchdog the boot page started ([watchdog]). On the main executor, beside every other task: one that
/// blocks or spins for [watchdog::TIMEOUT_MS] ends in a reset, `Cause::Watchdog` at the next boot. The longest block of
/// a normal load is the settings store's page erases, 40 ms each.
#[embassy_executor::task]
pub async fn watchdog_task() {
    loop {
        pac::IWDG
            .kr()
            .write(|w| w.set_key(pac::iwdg::vals::Key::Reset));
        Timer::after_secs(watchdog::FEED_EVERY_S).await;
    }
}

/// Where `device.boot.reboot` goes.
#[derive(Clone, Copy, defmt::Format)]
pub enum Reboot {
    /// The firmware again.
    App,
    /// The STM32 ROM bootloader, USB DFU.
    RomBootloader,
}

/// Set by `device.boot.reboot`: [reboot_task] resets into it.
pub static REBOOT: Signal<CriticalSectionRawMutex, Reboot> = Signal::new();

/// Time for the reply to `device.boot.reboot` to leave over USB before the reset.
const REPLY_MS: u64 = 50;

/// Resets into what [REBOOT] asks for, [REPLY_MS] after it. Backup registers are writable since `init::init`.
#[embassy_executor::task]
pub async fn reboot_task() {
    let into = REBOOT.wait().await;
    warn!("reboot into {}", into);
    Timer::after_millis(REPLY_MS).await;
    update_word(|w| w.reboot(matches!(into, Reboot::RomBootloader)));
    SCB::sys_reset()
}

/// The USB serial number: the one the ROM bootloader reports for this chip (`portwright_board::boot::rom_serial`), so a
/// host follows the board into the ROM and back by it. The full UID stays in `device.uid`.
pub fn usb_serial() -> &'static str {
    static SERIAL: StaticCell<[u8; SERIAL_LEN]> = StaticCell::new();
    let uid = embassy_stm32::uid::uid();
    let word =
        |i: usize| u32::from_le_bytes([uid[4 * i], uid[4 * i + 1], uid[4 * i + 2], uid[4 * i + 3]]);
    let serial = SERIAL.init(rom_serial([word(0), word(1), word(2)]));
    // upper case hex digits only
    unwrap!(core::str::from_utf8(serial).ok())
}
