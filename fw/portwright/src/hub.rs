//! USB hub U301 (USB251xB) bring-up and brown-out recovery (FW-18), from the former `examples/usb_serial.rs` (FW-5). The hub
//! is strapped for SMBus configuration (hw_b153a.md §6): out of reset it waits for its config over I2C and an
//! attach command, and the MCU's own USB sits behind it on hub port 1, so nothing enumerates on the host until
//! this has run. Config and attach go through the `usb251xb` crate (typed registers, port swap, VID/PID
//! readback, FW-6) instead of the raw bytes written in the FW-5 bring-up.
//!
//! Two board variants (Main, 2-port USB2512B; Plus, 4-port USB2514B, not decided/built yet) share this
//! bring-up. Reading which one is fitted from the hub's own power-on-default PID register (HUB-5) does not work
//! on this hub's SMBus-slave strap — [`Hub::read_power_on_defaults`]'s doc has the detail — so the signal used
//! instead is a board strap on PA10 (SBU_TO_USB, U901's S): [`read_board_variant_strap`], R902 fitted only on
//! Plus (hw_b153a.md §9/§11). [`bring_up`] reads it once, before anything else drives PA10, and keeps the
//! result in `Hub::variant` for every [`configure`](Hub::configure)/[`recover`](Hub::recover) afterward; it is
//! also kept in [`BOARD_VARIANT`] and exposed read-only over WireWeaver (`device.variant`,
//! FW-11 hw_info).
//!
//! The hub and the MCU share `+3V3_DCDC` (hw_b153a.md §3). A hard turn-on load on the header's switched VBUS
//! (Q102, FW-14) sags that rail enough to reset the hub but not the MCU: the hub comes back
//! powered but unconfigured and un-attached, and only redoing this bring-up gets it back. [`watchdog_task`]
//! notices the loss two ways: `src/ww/mod.rs` calls [`request_recovery`] when the composite USB device (on hub port
//! 1) drops out of the configured state after having reached it once — the hub's own reset bounces that port
//!    along with the rest of the chip, so this fires within a USB frame or two of the brown-out — and a periodic
//!    I2C probe backstops it for a brown-out that, for some reason, does not bounce the MCU's own port.
//!
//! An MCU reset leaves the hub alone where the reset line lets it (FW-46): RTC_OUT1 holds it on rev A, a pull-up on
//! rev B. [`bring_up`] then reads the hub's config back ([`portwright_board::hub::check`]) and keeps the hub when it
//! holds what this firmware writes and is attached, so a DUT on a downstream port keeps its USB link through a
//! firmware update, a crash or a reboot; only the MCU's own device on port 1 re-enumerates. Anything else (another
//! firmware's config, a hub that lost its config) gets the reset pulse and the config as after a power cycle.
//!
//! Rev B: the hub boots in its strap mode, a USB2514B (Plus), with no I2C (notes_b153b.md N8). Its bus is PC14 /
//! PC15, bit-banged and shared with the TCA6408, which is not built yet (FW-52): [`Hub`] has no bus there, so
//! there is nothing to configure, read back or probe, `debug.hub_read` / `hub_write` answer `Unsupported`, and only
//! `hub.recover` resets the hub. PB10 / PB14 and PA10, rev A's bus and strap, are rev B's SBU1_GPIO_OD, SBU1_DIR
//! and RCPT_CC2: not touched.

use core::cell::RefCell;
use core::sync::atomic::{AtomicU8, Ordering};

use crate::board;
use cnt::cnt;
use defmt::{debug, info, warn};
use embassy_futures::select::{Either4, select4};
use embassy_stm32::Peri;
#[cfg(feature = "rev_a")]
use embassy_stm32::gpio::{Flex, Pull};
#[cfg(not(feature = "rev_a"))]
use embassy_stm32::gpio::{Level, OutputOpenDrain};
use embassy_stm32::gpio::{Output, Speed};
use embassy_stm32::i2c::{I2c, Master};
use embassy_stm32::mode::Blocking;
#[cfg(feature = "rev_a")]
use embassy_stm32::pac;
#[cfg(feature = "rev_a")]
use embassy_stm32::peripherals::PA10;
use embassy_stm32::peripherals::PC13;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use portwright_api::{BoardVariant, HubLoss, HubState};
#[cfg(feature = "rev_a")]
use portwright_board::hub::board_variant_from_strap;
use portwright_board::hub::{Check, HubLife, RecoveryStep, check, hub_config, recovery_step};
use usb251xb::Usb251xb;
use usb251xb::register::{DEVICE_ADDR, REG_CONFIG_BYTE_1, REG_VENDOR_ID_LSB};

/// How long to wait after releasing the hub from reset before talking to it over I2C. 0: tried 0/5/100/1000 ms
/// on a B153A (14 Oct 2026) and all four read [`Hub::read_power_on_defaults`] back as all-zero, so there is no
/// settle time that makes a difference here — see that function's doc for what the all-zero read means. The
/// config write itself (register block_write) has always landed with no delay at all, pre- and post-HUB-5.
const HUB_RESET_RELEASE_SETTLE_MS: u64 = 0;

/// How long to wait after enabling PA10's pull-up before sampling the board-variant strap
/// ([`read_board_variant_strap`]): 1 ms, the first value tried, generous for a plain resistor divider (R902 vs
/// the MCU's own pull-up) with nothing deliberately filtering it.
#[cfg(feature = "rev_a")]
const BOARD_VARIANT_STRAP_SETTLE_MS: u64 = 1;

/// Reads the board-variant strap on PA10 (SBU_TO_USB, U901's S, hw_b153a.md §9/§11): R902, a 10K pull-down to
/// GND, is fitted only on Plus, so the net reads low there against the MCU's own ~40k pull-up winning on Main,
/// where nothing else pulls on it. [`board_variant_from_strap`] does that mapping; this function
/// only does the GPIO/register side of reading it.
///
/// PA10 doubles as UCPD1's DBCC2 dead-battery pin, which otherwise holds an internal pull-down on it (active
/// out of any reset, independent of whether firmware ever touches UCPD1) that would read as Plus on both
/// variants — `SYSCFG.cfgr1().ucpd1_strobe` has to be set first to release it. Leaves PA10 driven low on
/// return, its normal state (SBU routed to the MCU) until `sbu.route_usb` changes it (`crate::pins::route_sbu_usb`).
#[cfg(feature = "rev_a")]
async fn read_board_variant_strap(pa10: Peri<'static, PA10>) -> BoardVariant {
    pac::SYSCFG.cfgr1().modify(|w| w.set_ucpd1_strobe(true));
    let mut pa10 = Flex::new(pa10);
    pa10.set_as_input(Pull::Up);
    Timer::after_millis(BOARD_VARIANT_STRAP_SETTLE_MS).await;
    let high = pa10.is_high();
    let variant = board_variant_from_strap(high);
    info!(
        "board variant strap (PA10): {} -> {}",
        if high { "high" } else { "low" },
        if high { "Main" } else { "Plus" }
    );
    pa10.set_as_output(Speed::Low);
    pa10.set_low();
    // Kept for the life of the firmware: dropping it would put PA10 back to analog.
    core::mem::forget(pa10);
    variant
}

/// Board variant [`bring_up`] reads from the PA10 strap (module doc), shared with `src/ww/device.rs` for the
/// read-only `device.variant` WireWeaver property (FW-11 hw_info). A plain atomic rather than a
/// [`Signal`]/[`embassy_sync::mutex::Mutex`]: readers only ever want the latest value, never to wait for a
/// change. Holds [`VARIANT_UNKNOWN`], [`VARIANT_MAIN`] or [`VARIANT_PLUS`] ([`BoardVariant`] has a field in its
/// future-version variant, so no `as u8`).
static BOARD_VARIANT: AtomicU8 = AtomicU8::new(VARIANT_UNKNOWN);
const VARIANT_UNKNOWN: u8 = 0;
const VARIANT_MAIN: u8 = 1;
const VARIANT_PLUS: u8 = 2;

fn set_board_variant(variant: BoardVariant) {
    let v = match variant {
        BoardVariant::Main => VARIANT_MAIN,
        BoardVariant::Plus => VARIANT_PLUS,
        BoardVariant::Unknown | BoardVariant::Other(_) => VARIANT_UNKNOWN,
    };
    BOARD_VARIANT.store(v, Ordering::Relaxed);
}

/// Board variant [`bring_up`] read from the PA10 strap, [`BoardVariant::Unknown`] before it has run.
pub fn board_variant() -> BoardVariant {
    match BOARD_VARIANT.load(Ordering::Relaxed) {
        VARIANT_MAIN => BoardVariant::Main,
        VARIANT_PLUS => BoardVariant::Plus,
        _ => BoardVariant::Unknown,
    }
}

/// How often [`watchdog_task`] probes the hub over I2C when nothing has told it to recover sooner.
const POLL_INTERVAL_MS: u64 = 200;

static RECOVERY_REQUEST: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// `hub.recover` (API-17): [`watchdog_task`] redoes the bring-up without reading the hub back first.
static HOST_RECOVERY: Signal<CriticalSectionRawMutex, ()> = Signal::new();

/// How long after `hub.recover` was asked [`watchdog_task`] resets the hub: the answer leaves the USB link first,
/// the reset drops it for ~2 s.
const HOST_RECOVERY_DELAY_MS: u64 = 100;

/// The hub's phase and recoveries since boot, `hub.state`.
static LIFE: Mutex<CriticalSectionRawMutex, RefCell<HubLife>> =
    Mutex::new(RefCell::new(HubLife::new()));

/// Steps [`LIFE`] and tells the observers of `hub.state`.
fn step(f: impl FnOnce(&mut HubLife)) {
    LIFE.lock(|life| f(&mut life.borrow_mut()));
    crate::ww::OBSERVE.mark_changed_hub_state();
}

/// `hub.state` (API-17).
pub fn state() -> HubState {
    LIFE.lock(|life| life.borrow().state())
}

/// `hub.recover` (API-17): the bring-up is redone shortly, after the answer has left.
pub fn request_host_recovery() {
    HOST_RECOVERY.signal(());
}

/// Tells [`watchdog_task`] the hub needs its bring-up redone, without waiting for the next I2C poll. Called from
/// `src/ww/mod.rs`'s USB handler when the composite device loses the configured state after having reached it, which
/// happens whenever the hub itself gets reset (it carries the MCU's own USB on port 1).
pub fn request_recovery() {
    RECOVERY_REQUEST.signal(());
}

/// The hub's RESET_N on PC13 (B153A rework, hw_b153a.md §6; rev B's schematic has it there too).
///
/// Rev A (feature `rev_a`): R304 pulls it low, so every MCU reset would hold the hub in reset, and the ROM
/// bootloader (FW-12) would sit on a dead USB path. It is driven from RTC_OUT1 instead of the GPIO: RTC_CR (in the
/// backup domain) keeps the level through a system reset, the hub stays attached through the reset into the ROM and
/// the reset after the ROM's leave (`portwright_board::boot::rtc_cr_hub`, values tested on B153A 21 Oct 2026). A power
/// cycle resets the backup domain: PC13 back to the pull-down, as before. Rev B: R303 100K up and R310 1K from PC13
/// (notes_b153b.md N8), which hold the hub running through a reset; the GPIO sinks it, open drain.
struct ResetPin {
    #[cfg(not(feature = "rev_a"))]
    pin: OutputOpenDrain<'static>,
}

impl ResetPin {
    /// Takes the reset line as the last reset left it and says whether the hub kept running through it (FW-46);
    /// holds it in reset otherwise. `warm`: the last reset was not a power-on or brown-out.
    fn new(pc13: Peri<'static, PC13>, warm: bool) -> (Self, bool) {
        #[cfg(feature = "rev_a")]
        {
            // RTC_OUT1 overrides the GPIO while RTC_CR.OSEL selects it: the pin stays in its reset state
            let _ = pc13;
            let mut pin = ResetPin {};
            let running = warm && portwright_board::boot::rtc_runs_hub(pac::RTC.cr().read().0);
            if !running {
                pin.set(false);
            }
            (pin, running)
        }
        #[cfg(not(feature = "rev_a"))]
        {
            // the pull-up kept it high through the reset, a power-on reset started the hub unconfigured
            let level = if warm { Level::High } else { Level::Low };
            let pin = OutputOpenDrain::new(pc13, level, Speed::Low);
            (ResetPin { pin }, warm)
        }
    }

    /// Low (hub in reset) or high (`run`).
    fn set(&mut self, run: bool) {
        #[cfg(feature = "rev_a")]
        {
            // RTC and backup domain clocked and writable since init::init
            let rtc = pac::RTC;
            rtc.wpr().write_value(pac::rtc::regs::Wpr(0xCA));
            rtc.wpr().write_value(pac::rtc::regs::Wpr(0x53));
            rtc.cr()
                .modify(|w| w.0 = portwright_board::boot::rtc_cr_hub(w.0, run));
            // any wrong key locks again
            rtc.wpr().write_value(pac::rtc::regs::Wpr(0xFF));
        }
        #[cfg(not(feature = "rev_a"))]
        self.pin
            .set_level(if run { Level::High } else { Level::Low });
    }
}

/// Owns the hub's reset pin and I2C bus for the life of the firmware, so [`watchdog_task`] can redo the
/// bring-up without re-touching PA4 (the SDA pull-up supply, driven high for good by [`bring_up`]). The bus
/// itself stays a plain [`I2c`]: [`dev`](Hub::dev) wraps `&mut` it in a fresh [`Usb251xb`] per call instead of
/// the driver owning it outright.
pub struct Hub {
    nrst: ResetPin,
    /// `None` on rev B: the hub runs in its strap mode (module doc).
    i2c: Option<I2c<'static, Blocking, Master>>,
    /// Read once from the PA10 strap in [`bring_up`], reused by every [`configure`](Hub::configure) /
    /// [`recover`](Hub::recover): the fitted hub does not change at runtime, so there is nothing to re-read.
    variant: BoardVariant,
    /// Kept through the reset without a readback yet ([`Keep::Unverified`]).
    unverified: bool,
}

impl Hub {
    fn dev(&mut self) -> Option<Usb251xb<&mut I2c<'static, Blocking, Master>>> {
        self.i2c.as_mut().map(Usb251xb::new)
    }

    /// Reads VID/PID/DID (registers 0x00-0x05) and CFG1-3 (0x06-0x08) before anything has been written to the
    /// hub, meant to catch the values straight out of reset (HUB-5). In practice (B153A, 14 Oct 2026, every
    /// delay in [`HUB_RESET_RELEASE_SETTLE_MS`] from 0 to 1000 ms) this reads all-zero every time, unlike
    /// [`log_vid_pid_after_config`](Hub::log_vid_pid_after_config)'s readback right after the config write,
    /// which correctly echoes what was just written. So in this hub's SMBus-slave strap (hw_b153a.md §6),
    /// these registers hold whatever was last written over SMBus, not a factory/silicon default — there is no
    /// PID signal here to read before configuring, matching hw_b153a.md §9's existing caution ("the hub ID
    /// read over SMBus is not reliable, defaults read 0 on rev A"). Board variant instead comes from
    /// [`read_board_variant_strap`]; this read stays only as a logged diagnostic (so the all-zero result is
    /// visible rather than silently assumed), not as a detection signal.
    fn read_power_on_defaults(&mut self) {
        let Some(mut dev) = self.dev() else {
            return;
        };
        let mut id_buf = [0u8; 1 + 6];
        let mut cfg_buf = [0u8; 1 + 3];
        let id = dev.read_register(REG_VENDOR_ID_LSB, &mut id_buf);
        let cfg = dev.read_register(REG_CONFIG_BYTE_1, &mut cfg_buf);
        match (id, cfg) {
            (Ok(_), Ok(_)) => info!(
                "hub power-on defaults: VID {:x} PID {:x} DID {:x} CFG {:x} {:x} {:x}",
                u16::from_le_bytes([id_buf[1], id_buf[2]]),
                u16::from_le_bytes([id_buf[3], id_buf[4]]),
                u16::from_le_bytes([id_buf[5], id_buf[6]]),
                cfg_buf[1],
                cfg_buf[2],
                cfg_buf[3]
            ),
            (id, cfg) => warn!(
                "hub power-on defaults: VID/PID/DID {:?}, CFG1-3 {:?}",
                id, cfg
            ),
        }
    }

    /// Reads back VID/PID right after the config write, labelled accordingly: unlike
    /// [`read_power_on_defaults`](Hub::read_power_on_defaults), this only ever echoes the value just written
    /// (HUB-5's original readback, kept as a sanity check that the write landed).
    fn log_vid_pid_after_config(&mut self) {
        let Some(mut dev) = self.dev() else {
            return;
        };
        let mut buf = [0u8; 1 + 4];
        match dev.read_register(REG_VENDOR_ID_LSB, &mut buf) {
            Ok(_) => info!(
                "hub VID/PID readback (after config write): {:x}/{:x}",
                u16::from_le_bytes([buf[1], buf[2]]),
                u16::from_le_bytes([buf[3], buf[4]])
            ),
            Err(e) => warn!("hub VID/PID readback (after config write): {:?}", e),
        }
    }

    /// Configures the hub for `self.variant` and attaches it upstream. Without a bus the hub attaches by itself.
    fn configure(&mut self) {
        step(HubLife::configuring);
        if self.i2c.is_none() {
            info!("hub: strap mode, attaches by itself");
            step(HubLife::attached);
            return;
        }
        self.read_power_on_defaults();
        let variant = self.variant;
        if let Some(Err(e)) = self.dev().map(|mut d| d.configure(&hub_config(variant))) {
            warn!("hub config: {:?}", e);
        }
        self.log_vid_pid_after_config();
        let Some(mut dev) = self.dev() else {
            return;
        };
        match dev.attach() {
            Ok(()) => {
                info!("hub attached");
                step(HubLife::attached);
            }
            Err(e) => warn!("hub attach: {:?}", e),
        }
    }

    /// Reset pulse, config, attach.
    async fn reset_and_configure(&mut self) {
        step(HubLife::reset);
        self.nrst.set(false);
        Timer::after_millis(1).await;
        self.nrst.set(true);
        Timer::after_millis(HUB_RESET_RELEASE_SETTLE_MS).await;
        self.configure();
    }

    /// The bring-up sequence again: reset pulse, config, attach. The board variant does not need re-reading
    /// (module doc): `self.variant` carries over from [`bring_up`].
    async fn recover(&mut self, why: &str, cause: HubLoss) {
        warn!("hub: lost ({=str}), redoing bring-up", why);
        step(|life| life.lost(cause));
        self.reset_and_configure().await;
    }

    /// Reads back what [`configure`](Hub::configure) writes and the attach bit ([`check`]). A hub without a bus has
    /// nothing to read back: it keeps what its straps gave it.
    fn check(&mut self) -> Check {
        let config = hub_config(self.variant);
        let Some(mut dev) = self.dev() else {
            return Check::Kept;
        };
        let mut buf = [0u8; 1 + 32];
        check(&config, |register, data| {
            let buf = &mut buf[..1 + data.len()];
            if let Err(e) = dev.read_register(register, buf) {
                debug!("hub read {=u8:x}: {}", register, e);
                return Err(e);
            }
            data.copy_from_slice(&buf[1..]);
            Ok::<_, usb251xb::Error<_>>(())
        })
    }

    /// A hub that kept running through the MCU reset (FW-46): [`Keep::Kept`] when it holds this firmware's config
    /// and is attached. An all-zero read may be a hub that attached just before the reset (HUB-5): asked again for
    /// up to [`ATTACH_GRACE`]. No answer is a hub the host suspended (Linux does as soon as no device below it is
    /// active, B153A 21 Oct 2026, the MCU's own one gone with the reset) or one busy with the host (FW-41): it
    /// has attached, so some firmware configured it; [`Keep::Unverified`] until it answers.
    async fn keep(&mut self) -> Keep {
        let start = Instant::now();
        loop {
            let found = self.check();
            match found {
                Check::Kept => {
                    kept();
                    return Keep::Kept;
                }
                Check::NoAnswer => {
                    info!("hub: no answer (suspended or busy), kept until it does");
                    return Keep::Unverified;
                }
                Check::Unconfigured if start.elapsed() < ATTACH_GRACE => {
                    debug!("hub check: {}, again", found);
                    Timer::after_millis(KEEP_RETRY_MS).await;
                }
                _ => {
                    cnt!(hub_kept_reconfigured: u32);
                    warn!("hub check: {}, reset and configure", found);
                    return Keep::Reconfigure;
                }
            }
        }
    }

    /// Reads VID/PID back to tell a hub that lost its config from one that is just busy (FW-41). A hub that
    /// browned out comes back waiting for its config over SMBus, like out of reset: it answers, and its ID
    /// registers read all-zero ([`read_power_on_defaults`](Hub::read_power_on_defaults)). A configured hub answers
    /// with the IDs written by [`configure`](Hub::configure). While the hub's own microcontroller is busy with the
    /// host (attach, enumeration) it NAKs its address for a while: that is no loss. Counting a NAK as one (the
    /// zero-length write used before) reset the hub once or twice after every boot, and every 0.6 s for good while
    /// the MCU's own device was off the bus (B153A, 19-20 Oct 2026).
    fn probe(&mut self) -> Probe {
        let Some(mut dev) = self.dev() else {
            return Probe::Configured;
        };
        let mut buf = [0u8; 1 + 4];
        match dev.read_register(REG_VENDOR_ID_LSB, &mut buf) {
            Ok(_) if buf[1..] == [0; 4] => Probe::Unconfigured,
            Ok(_) => Probe::Configured,
            Err(_) => Probe::Busy,
        }
    }
}

/// Most data bytes of one SMBus block read or write (`debug.hub_read` / `hub_write`).
pub const SMBUS_BLOCK_MAX: usize = 32;

/// A `debug.hub_read` / `hub_write` for [`watchdog_task`], which owns the bus (API-18).
#[derive(Clone, Copy)]
pub struct SmbusRequest {
    pub seq: u8,
    pub write: bool,
    pub reg: u8,
    /// Bytes to read, or the bytes in `data` to write.
    pub len: u8,
    pub data: [u8; SMBUS_BLOCK_MAX],
}

/// Why an SMBus request failed.
#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
pub enum SmbusError {
    /// The hub did not acknowledge: busy with the host, or gone.
    Nack,
    Timeout,
    /// Arbitration, bus or overrun error.
    Bus,
    /// The board has no bus to the hub in this firmware (rev B, FW-52).
    NoBus,
}

/// What [`watchdog_task`] answers to an [`SmbusRequest`] with the same `seq`.
#[derive(Clone, Copy)]
pub struct SmbusResponse {
    pub seq: u8,
    pub result: Result<[u8; SMBUS_BLOCK_MAX], SmbusError>,
}

static SMBUS_REQUEST: Signal<CriticalSectionRawMutex, SmbusRequest> = Signal::new();
static SMBUS_RESPONSE: Signal<CriticalSectionRawMutex, SmbusResponse> = Signal::new();

/// How long a `debug` SMBus request may wait for the bus and the hub: a recovery in progress takes a few ms.
const SMBUS_TIMEOUT: Duration = Duration::from_millis(100);

/// Runs `request` on the hub's bus in [`watchdog_task`] and waits for its answer: the read data, or for a write
/// all-zero. `Timeout` when the task doesn't answer in [`SMBUS_TIMEOUT`].
pub async fn smbus(request: SmbusRequest) -> Result<[u8; SMBUS_BLOCK_MAX], SmbusError> {
    SMBUS_RESPONSE.reset();
    SMBUS_REQUEST.signal(request);
    let deadline = Instant::now() + SMBUS_TIMEOUT;
    loop {
        match embassy_time::with_deadline(deadline, SMBUS_RESPONSE.wait()).await {
            Ok(r) if r.seq == request.seq => return r.result,
            // the answer to an earlier request that timed out
            Ok(_) => {
                cnt!(hub_smbus_stale_answers: u32);
            }
            Err(_) => {
                cnt!(hub_smbus_timeouts: u32);
                return Err(SmbusError::Timeout);
            }
        }
    }
}

fn smbus_error(e: embassy_stm32::i2c::Error) -> SmbusError {
    match e {
        embassy_stm32::i2c::Error::Nack => SmbusError::Nack,
        embassy_stm32::i2c::Error::Timeout => SmbusError::Timeout,
        _ => SmbusError::Bus,
    }
}

impl Hub {
    /// An SMBus block read (`[reg]`, then the count byte and `len` bytes) or block write (`[reg, len, data..]`).
    fn smbus(&mut self, r: &SmbusRequest) -> Result<[u8; SMBUS_BLOCK_MAX], SmbusError> {
        let Some(i2c) = self.i2c.as_mut() else {
            return Err(SmbusError::NoBus);
        };
        let len = (r.len as usize).min(SMBUS_BLOCK_MAX);
        let mut out = [0u8; SMBUS_BLOCK_MAX];
        if r.write {
            let mut payload = [0u8; 2 + SMBUS_BLOCK_MAX];
            payload[0] = r.reg;
            payload[1] = len as u8;
            payload[2..2 + len].copy_from_slice(&r.data[..len]);
            i2c.blocking_write(DEVICE_ADDR, &payload[..2 + len])
                .map_err(smbus_error)?;
        } else {
            let mut buf = [0u8; 1 + SMBUS_BLOCK_MAX];
            i2c.blocking_write_read(DEVICE_ADDR, &[r.reg], &mut buf[..1 + len])
                .map_err(smbus_error)?;
            out[..len].copy_from_slice(&buf[1..1 + len]);
        }
        Ok(out)
    }
}

/// A kept hub holds this firmware's config and is attached.
fn kept() {
    step(HubLife::attached);
    cnt!(hub_kept: u32);
    info!("hub: kept through the reset, config as written, attached");
}

/// What [`Hub::keep`] decided.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    Kept,
    /// Kept, not read back yet: [`watchdog_task`] checks it once it answers.
    Unverified,
    Reconfigure,
}

/// How long [`watchdog_task`] waits for a [`Keep::Unverified`] hub to answer with this firmware's config before it
/// resets and configures it. The MCU's own device connecting on port 1 wakes a suspended hub (hub remote wakeup),
/// which takes well under a second once USB is up.
const UNVERIFIED_LIMIT: Duration = Duration::from_secs(5);

/// What [`Hub::probe`] found.
#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
enum Probe {
    Configured,
    /// ID registers all-zero: the hub reset and waits for its config.
    Unconfigured,
    /// No answer on I2C: the hub is busy with the host, or gone with its supply.
    Busy,
}

/// The first probe waits this long after boot: the host enumerates the hub and the dongle behind it, the hub NAKs
/// and its ID registers read all-zero meanwhile, which made the watchdog recover a healthy hub 200-400 ms after a
/// cold boot (FW-18, B153A). Later recoveries wait [`ATTACH_GRACE`] only.
const BOOT_GRACE: Duration = Duration::from_secs(3);

/// After an attach the hub reads its ID registers as all-zero for up to ~0.4 s, as if it had lost its config, and
/// NAKs while the host enumerates it (B153A, 20 Oct 2026): [`watchdog_task`] doesn't probe it in this time.
const ATTACH_GRACE: Duration = Duration::from_secs(1);

/// A recovery resets the hub, which drops the MCU's own device out of the configured state some 0.6 s later: a
/// request in this window after an attach is that echo, not a new loss.
const OWN_RESET_ECHO: Duration = Duration::from_secs(2);

/// Further [`Hub::check`] reads [`watchdog_task`] makes on a recovery request that reads [`Check::NoAnswer`]
/// (busy with the host, FW-41) before giving up and recovering (FW-68): short and bounded, so a genuine loss
/// still gets fixed quickly.
const RECOVERY_CHECK_RETRIES: u8 = 3;

/// Spacing between those retries.
const RECOVERY_CHECK_RETRY_MS: u64 = 20;

/// How often [`Hub::keep`] asks again.
const KEEP_RETRY_MS: u64 = 50;

/// Consecutive [`Probe::Unconfigured`] reads before [`watchdog_task`] redoes the bring-up: one stray read does not
/// reset a hub the host is using.
const UNCONFIGURED_READS: u8 = 2;

/// Reads the board-variant strap and keeps the hub when it ran through the last reset with this firmware's config
/// (FW-46, [`Hub::keep`]); else releases it from reset, writes its config and attaches it upstream. `warm`: the last
/// reset was not a power-on or brown-out.
pub async fn bring_up(r: board::HubBoardResources, warm: bool) -> Hub {
    #[cfg(feature = "rev_a")]
    let variant = read_board_variant_strap(r.strap).await;
    // U301 is a USB2514B on every B153B (B153B BOM)
    #[cfg(not(feature = "rev_a"))]
    let variant = BoardVariant::Plus;
    set_board_variant(variant);

    let (nrst, running) = ResetPin::new(r.nrst, warm);
    // HUB_I2C_EN supplies the hub bus pull-ups: on for rev A's I2C config, off for rev B's strap mode (src/board.rs)
    let i2c_en = Output::new(r.i2c_en, board::HUB_I2C_EN_LEVEL, Speed::Low);

    #[cfg(feature = "rev_a")]
    let i2c = Some(I2c::new_blocking(r.i2c2, r.scl, r.sda, Default::default()));
    #[cfg(not(feature = "rev_a"))]
    let i2c = None;
    let mut hub = Hub {
        nrst,
        i2c,
        variant,
        unverified: false,
    };
    match if running {
        hub.keep().await
    } else {
        Keep::Reconfigure
    } {
        Keep::Kept => {}
        Keep::Unverified => hub.unverified = true,
        Keep::Reconfigure => hub.reset_and_configure().await,
    }
    // Kept for the life of the firmware: dropping it would put HUB_I2C_EN back to analog, floating
    core::mem::forget(i2c_en);
    hub
}

/// Watches for the hub having lost its config (module doc) and redoes [`Hub::recover`] when it has. Runs on
/// I2C2, a bus of its own that shares no pins with the SWD-host (`src/swd.rs`, `src/cmsis_dap.rs`): this task
/// cannot contend with the CMSIS-DAP path, and each poll or recovery is a handful of short blocking I2C
/// transactions, not a busy-loop, so it only ever delays other tasks by that long. Blocking I2C (rather than
/// embassy's async I2C2, which would need its own DMA channels and interrupt binding) keeps that true: nothing
/// here contends for a shared executor task while waiting on the bus, so there is nothing async buys.
#[embassy_executor::task]
pub async fn watchdog_task(mut hub: Hub) {
    let mut last = Probe::Configured;
    let mut unconfigured = 0u8;
    let mut attached_at = Instant::now(); // bring_up has just attached it, or kept it
    let mut grace = BOOT_GRACE;
    'poll: loop {
        let (why, cause) = match select4(
            Timer::after_millis(POLL_INTERVAL_MS),
            RECOVERY_REQUEST.wait(),
            SMBUS_REQUEST.wait(),
            HOST_RECOVERY.wait(),
        )
        .await
        {
            // `debug.hub_read` / `hub_write` (API-18): one block transfer, between two probes
            Either4::Third(request) => {
                let result = hub.smbus(&request);
                SMBUS_RESPONSE.signal(SmbusResponse {
                    seq: request.seq,
                    result,
                });
                continue;
            }
            Either4::First(()) if attached_at.elapsed() < grace => continue,
            // kept through the reset, not read back yet (FW-46)
            Either4::First(()) if hub.unverified => match hub.check() {
                Check::Kept => {
                    hub.unverified = false;
                    kept();
                    continue;
                }
                Check::NoAnswer | Check::Unconfigured
                    if attached_at.elapsed() < UNVERIFIED_LIMIT =>
                {
                    continue;
                }
                found => {
                    cnt!(hub_kept_reconfigured: u32);
                    warn!("hub check: {}", found);
                    (
                        "kept through the reset, not this firmware's config",
                        HubLoss::I2cProbe,
                    )
                }
            },
            Either4::First(()) => {
                let probe = hub.probe();
                if probe != last {
                    info!("hub probe: {}", probe);
                    last = probe;
                }
                unconfigured = if probe == Probe::Unconfigured {
                    unconfigured + 1
                } else {
                    0
                };
                if unconfigured < UNCONFIGURED_READS {
                    continue;
                }
                ("ID registers read all-zero", HubLoss::I2cProbe)
            }
            // `hub.recover`: the answer goes out first, then the hub is reset whatever a read-back says
            Either4::Fourth(()) => {
                Timer::after_millis(HOST_RECOVERY_DELAY_MS).await;
                ("requested over WireWeaver", HubLoss::Requested)
            }
            // our own hub reset bounced the MCU's port as well
            Either4::Second(()) if attached_at.elapsed() < OWN_RESET_ECHO => continue,
            // UsbControl::reset (src/ww/mod.rs) fires on any bus reset after the first configuration, not only
            // on the hub itself bouncing: read the hub back first (FW-46's check) and only recover when it
            // confirms the loss, so a host-only reset (bedrock-usb-ch9 bus-reset, `usbreset`, a driver's error
            // recovery) doesn't drop every other downstream port for nothing (FW-68).
            Either4::Second(()) => {
                let mut retries = RECOVERY_CHECK_RETRIES;
                loop {
                    match recovery_step(hub.check(), retries) {
                        RecoveryStep::Kept => {
                            cnt!(usb_reset_hub_kept: u32);
                            info!("hub: kept, the host reset only its own port");
                            continue 'poll;
                        }
                        RecoveryStep::Retry => {
                            retries -= 1;
                            Timer::after_millis(RECOVERY_CHECK_RETRY_MS).await;
                        }
                        RecoveryStep::Recover => {
                            break (
                                "USB device left the configured state",
                                HubLoss::DeviceDropped,
                            );
                        }
                    }
                }
            }
        };
        hub.recover(why, cause).await;
        grace = ATTACH_GRACE;
        hub.unverified = false;
        unconfigured = 0;
        attached_at = Instant::now();
    }
}
