//! What only the bench image has: the start of image 1 without a boot page, the deliberate crash loop, and the calls
//! for both, which come as `debug.hub_read` / `debug.hub_write` of registers the hub does not have:
//!
//! | Call | Does |
//! |---|---|
//! | `debug.hub_write(0xE0, [1])` | crashes now and at the next [`BOOT_LOOP_LIMIT`] starts: ends in the ROM |
//! | `debug.hub_write(0xE0, [2, N])` | HSITRIM = N, at most 2 from its reset value |
//! | `debug.hub_write(0xE0, [3])` | starts the release's CAN trim of HSI16, until the next reset |
//! | `debug.hub_read(0xE1, 32)` | the clock record ([`crate::clock`]) |
//! | `debug.hub_read(0xE2, 32)` | the last clock record taken without SOF |

use core::mem::MaybeUninit;

use defmt::error;
use embassy_time::Timer;
use portwright_board::boot::{BOOT_LOOP_LIMIT, BootWord};

use crate::hub::{SmbusBlock, SmbusError, SmbusRequest, SmbusTransfer};

const COMMAND: u8 = 0xE0;
const CLOCK: u8 = 0xE1;
const CLOCK_WITHOUT_SOF: u8 = 0xE2;

const CRASH_LOOP: u8 = 1;
const SET_TRIM: u8 = 2;
const RELEASE_TRIM: u8 = 3;

type Answer = Result<SmbusBlock, SmbusError>;

/// Answers a request to one of the bench's registers, `None` for the hub's own.
pub fn call(request: &SmbusRequest) -> Option<Answer> {
    let nothing = SmbusBlock::new();
    let first = |len: u8, record| {
        let mut block = SmbusBlock::from_array(record);
        block.truncate(usize::from(len));
        Ok(block)
    };
    Some(match (request.reg, &request.transfer) {
        (COMMAND, SmbusTransfer::Write(data)) => match data.as_slice() {
            [CRASH_LOOP] => {
                CRASH_NOW.signal(());
                Ok(nothing)
            }
            [RELEASE_TRIM] => {
                crate::clock::start_release_trim();
                Ok(nothing)
            }
            [SET_TRIM, trim] if crate::clock::set_trim(*trim) => Ok(nothing),
            _ => Err(SmbusError::Nack),
        },
        (CLOCK, SmbusTransfer::Read(len)) => first(*len, crate::clock::record()),
        (CLOCK_WITHOUT_SOF, SmbusTransfer::Read(len)) => {
            first(*len, crate::clock::record_without_sof())
        }
        (COMMAND | CLOCK | CLOCK_WITHOUT_SOF, _) => Err(SmbusError::Nack),
        _ => return None,
    })
}

static CRASH_NOW: embassy_sync::signal::Signal<
    embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex,
    (),
> = embassy_sync::signal::Signal::new();

/// How many more starts crash, with a mark that tells it from the RAM's power-on content.
#[derive(Clone, Copy)]
struct CrashLoop {
    mark: u32,
    left: u32,
}

const MARK: u32 = 0x4C4F_4F50; // "LOOP"

#[unsafe(link_section = ".uninit.bench_crash")]
static mut CRASHES: MaybeUninit<CrashLoop> = MaybeUninit::uninit();

fn crashes_left() -> u32 {
    // SAFETY: plain integers, valid with any content; only the main executor uses them
    let crashes = unsafe { (&raw const CRASHES).cast::<CrashLoop>().read_volatile() };
    if crashes.mark == MARK && crashes.left <= u32::from(BOOT_LOOP_LIMIT) {
        crashes.left
    } else {
        0
    }
}

fn set_crashes_left(left: u32) {
    let crashes = CrashLoop { mark: MARK, left };
    // SAFETY: as in crashes_left
    unsafe {
        (&raw mut CRASHES)
            .cast::<CrashLoop>()
            .write_volatile(crashes)
    };
}

/// Part of a deliberate crash loop: this start crashes too. Called once the hub is up. The count ends by itself, so an
/// image that was asked to crash runs again afterwards.
pub fn crash_if_asked() {
    let left = crashes_left();
    if left > 0 {
        set_crashes_left(left - 1);
        defmt::panic!("bench: crash loop, {=u32} more", left - 1);
    }
}

/// Waits for the crash loop command. A healthy start ends the page's count, so all [`BOOT_LOOP_LIMIT`] starts after
/// this crash have to fail.
#[embassy_executor::task]
pub async fn crash_task() {
    CRASH_NOW.wait().await;
    // the answer leaves first
    Timer::after_millis(50).await;
    set_crashes_left(u32::from(BOOT_LOOP_LIMIT));
    defmt::panic!("bench: crash loop asked for");
}

/// How this start goes on.
#[derive(Clone, Copy)]
pub struct Start {
    pub word: BootWord,
    /// Too many failed starts: bring the hub up, then [`rescue`].
    pub is_rescue: bool,
}

/// Behind the boot page: it has decided and started the watchdog.
#[cfg(feature = "boot-page")]
pub fn early() -> Start {
    Start {
        word: crate::boot::page_word(),
        is_rescue: false,
    }
}

#[cfg(not(feature = "boot-page"))]
pub use without_page::early;

/// Image 1 does what the boot page does for image 2, with the same decision ([`decide`]) and the same boot word. Two
/// things differ: there is no header or CRC to check, and a boot loop goes to the ROM bootloader only after the hub is
/// up, as the page cannot do.
#[cfg(not(feature = "boot-page"))]
mod without_page {
    use super::Start;
    use cortex_m::peripheral::SCB;
    use embassy_stm32::pac;
    use portwright_board::boot::{
        BootWord, Entered, Entry, ImageCheck, Next, ROM_BOOTLOADER, TAMP_BKP_BOOT, decide, watchdog,
    };

    struct NoHeader;

    impl ImageCheck for NoHeader {
        fn is_header_right(&mut self) -> bool {
            true
        }
        fn is_image_right(&mut self) -> bool {
            true
        }
    }

    /// The registers that tell a reset from the ROM's jump.
    fn entered() -> Entered {
        // SAFETY: plain reads of core registers
        let (vtor, nvic_iser) = unsafe {
            (
                (*SCB::PTR).vtor.read(),
                (*cortex_m::peripheral::NVIC::PTR).iser[0].read(),
            )
        };
        Entered {
            rcc_cfgr: pac::RCC.cfgr().read().0,
            rcc_apbenr1: pac::RCC.apbenr1().read().0,
            vtor,
            nvic_iser,
        }
    }

    fn own_vectors() -> u32 {
        unsafe extern "C" {
            static __vector_table: u32;
        }
        &raw const __vector_table as u32
    }

    /// Runs `f` with the backup registers writable, then puts the bits back: the ROM expects them as after a reset.
    fn with_backup_registers<R>(f: impl FnOnce() -> R) -> R {
        let (rcc, pwr) = (pac::RCC, pac::PWR);
        let clocks = rcc.apbenr1().read();
        rcc.apbenr1().modify(|w| {
            w.set_pwren(true);
            w.set_rtcapben(true);
        });
        // the clocks are on before the first access
        let _ = rcc.apbenr1().read();
        let dbp = pwr.cr1().read().dbp();
        pwr.cr1().modify(|w| w.set_dbp(true));
        let result = f();
        pwr.cr1().modify(|w| w.set_dbp(dbp));
        rcc.apbenr1().write_value(clocks);
        result
    }

    /// Writes the word and says whether the register holds it.
    fn store(word: BootWord) -> bool {
        let register = TAMP_BKP_BOOT as *mut u32;
        // SAFETY: TAMP_BKP4R, clocked and writable in with_backup_registers
        unsafe {
            register.write_volatile(word.word());
            register.read_volatile() == word.word()
        }
    }

    /// First thing in `main`: decides between this image and the ROM bootloader.
    pub fn early() -> Start {
        let entry = if entered().from_reset(own_vectors()) {
            Entry::Reset
        } else {
            Entry::Jump
        };
        let mut is_held = true;
        let (before, mut decision) = with_backup_registers(|| {
            // SAFETY: as in store
            let before =
                BootWord::from_word(unsafe { (TAMP_BKP_BOOT as *const u32).read_volatile() });
            let decision = decide(entry, before, &mut NoHeader);
            is_held = store(decision.word);
            (before, decision)
        });
        if decision.next == Next::ResetOnce {
            if is_held {
                SCB::sys_reset();
            }
            // a reset would come back here for ever
            decision = with_backup_registers(|| {
                let decision = decide(Entry::Reset, before, &mut NoHeader);
                store(decision.word);
                decision
            });
        }
        if decision.next == Next::Rom && before.rom_request {
            // SAFETY: right after a reset, the clocks of the backup registers put back
            unsafe { jump_to_rom() }
        }
        start_watchdog();
        Start {
            word: decision.word,
            is_rescue: decision.next == Next::Rom,
        }
    }

    /// Starts the IWDG with the boot page's period, fed by the release's `boot::feed_task`.
    fn start_watchdog() {
        // SAFETY: the IWDG's registers, which nothing else uses yet
        unsafe {
            let key = watchdog::IWDG_KR as *mut u32;
            key.write_volatile(watchdog::KEY_START);
            key.write_volatile(watchdog::KEY_ACCESS);
            (watchdog::IWDG_PR as *mut u32).write_volatile(watchdog::PRESCALER);
            key.write_volatile(watchdog::KEY_FEED);
        }
    }

    /// # Safety
    ///
    /// Only right after reset: clocks, PLL and NVIC as the reset left them.
    unsafe fn jump_to_rom() -> ! {
        // SAFETY: the ROM's vector table; it sets up the rest
        unsafe {
            (*SCB::PTR).vtor.write(ROM_BOOTLOADER);
            cortex_m::asm::bootload(ROM_BOOTLOADER as *const u32)
        }
    }
}

/// The hub is up now: asks for the ROM bootloader and resets.
pub fn rescue(word: BootWord) -> ! {
    error!("boot loop: hub up, reset into the ROM bootloader");
    crate::boot::keep_word(BootWord {
        rom_request: true,
        ..word
    });
    cortex_m::peripheral::SCB::sys_reset()
}
