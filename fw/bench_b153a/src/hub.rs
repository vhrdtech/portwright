//! Rev A's USB hub U301 (USB2512B): the driver of `rev-a-final` without its rev B half. The hub is strapped for SMBus
//! configuration (hw_b153a.md §6): out of reset it waits for its config over I2C and an attach command, and the MCU's
//! own USB sits behind it on hub port 1. So nothing enumerates until [`bring_up`] has run, the ROM bootloader included.
//!
//! The hub and the MCU share `+3V3_DCDC`: [`watchdog_task`] redoes the bring-up after a dip that reset only the hub.
//! Its decisions are `portwright_board::hub`'s, the same as the release's.

use core::cell::RefCell;
use core::sync::atomic::{AtomicU8, Ordering};

use crate::board;
use cnt::cnt;
use defmt::{debug, info, warn};
use embassy_futures::select::{Either4, select4};
use embassy_stm32::Peri;
use embassy_stm32::gpio::{Flex, Pull};
use embassy_stm32::gpio::{Level, Output, Speed};
use embassy_stm32::i2c::{I2c, Master};
use embassy_stm32::mode::Blocking;
use embassy_stm32::pac;
use embassy_stm32::peripherals::PA10;
use embassy_stm32::peripherals::PC13;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use portwright_api::{BoardVariant, HubLoss, HubState};
use portwright_board::hub::{
    Check, HubLife, RecoveryStep, check, hub_config, recovery_step, smbus_write,
};
use usb251xb::Usb251xb;
use usb251xb::register::{DEVICE_ADDR, REG_VENDOR_ID_LSB};

/// How long PA10's pull-up gets before the strap is read.
const BOARD_VARIANT_STRAP_SETTLE_MS: u64 = 1;

/// Reads the board-variant strap on PA10 (SBU_TO_USB, hw_b153a.md §9): R902, 10K down, is fitted only on Plus. UCPD1's
/// dead-battery pull-down on the same pin has to be strobed off first. Leaves PA10 low: SBU stays off the USB switch.
async fn read_board_variant_strap(pa10: Peri<'static, PA10>) -> BoardVariant {
    pac::SYSCFG.cfgr1().modify(|w| w.set_ucpd1_strobe(true));
    let mut pa10 = Flex::new(pa10);
    pa10.set_as_input(Pull::Up);
    Timer::after_millis(BOARD_VARIANT_STRAP_SETTLE_MS).await;
    let high = pa10.is_high();
    let variant = if high {
        BoardVariant::Main
    } else {
        BoardVariant::Plus
    };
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

/// What [`bring_up`] read from the PA10 strap.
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

/// The hub's RESET_N on PC13 (hw_b153a.md §6). R304 pulls it low, so every MCU reset would hold the hub in reset, and
/// the ROM bootloader would sit on a dead USB path. RTC_OUT1 drives it instead of the GPIO: RTC_CR is in the backup
/// domain and keeps the level through a system reset. A power cycle resets it: PC13 is back to the pull-down.
struct ResetPin;

impl ResetPin {
    /// Takes the line as the last reset left it and says whether the hub kept running through it; holds the hub in
    /// reset otherwise.
    fn new(_pc13: Peri<'static, PC13>, warm: bool) -> (Self, bool) {
        // RTC_OUT1 overrides the GPIO while RTC_CR.OSEL selects it: the pin stays in its reset state
        let mut pin = ResetPin;
        let running = warm && rtc_runs_hub(pac::RTC.cr().read().0);
        if !running {
            pin.set(false);
        }
        (pin, running)
    }

    /// Low (hub in reset) or high (`run`).
    fn set(&mut self, run: bool) {
        // RTC and backup domain clocked and writable since init::init
        let rtc = pac::RTC;
        rtc.wpr().write_value(pac::rtc::regs::Wpr(0xCA));
        rtc.wpr().write_value(pac::rtc::regs::Wpr(0x53));
        rtc.cr().modify(|w| w.0 = rtc_cr_hub(w.0, run));
        // any wrong key locks again
        rtc.wpr().write_value(pac::rtc::regs::Wpr(0xFF));
    }
}

/// The RTC_CR bits that decide RTC_OUT1: OUT2EN, TAMPALRM_TYPE, TAMPALRM_PU, COE, OSEL, POL (RM0444 §30.6.3).
const RTC_CR_OUT: u32 = 1 << 31 | 1 << 30 | 1 << 29 | 1 << 23 | 0b11 << 21 | 1 << 20;
/// Alarm A on RTC_OUT1. No alarm is ever set, so the level is POL's.
const OSEL_ALARM_A: u32 = 0b01 << 21;
const POL: u32 = 1 << 20;

/// RTC_CR with RTC_OUT1 holding the hub's reset line high (`run`) or low.
fn rtc_cr_hub(cr: u32, run: bool) -> u32 {
    (cr & !RTC_CR_OUT) | OSEL_ALARM_A | if run { POL } else { 0 }
}

/// RTC_OUT1 holds the hub's reset line high.
fn rtc_runs_hub(cr: u32) -> bool {
    cr & (0b11 << 21 | 1 << 31) == OSEL_ALARM_A && cr & POL != 0
}

/// Owns the hub's reset pin and I2C bus, so that [`watchdog_task`] can redo the bring-up.
pub struct Hub {
    nrst: ResetPin,
    i2c: I2c<'static, Blocking, Master>,
    /// Read once from the PA10 strap.
    variant: BoardVariant,
    /// Kept through the reset without a readback yet ([`Keep::Unverified`]).
    unverified: bool,
}

impl Hub {
    fn dev(&mut self) -> Usb251xb<&mut I2c<'static, Blocking, Master>> {
        Usb251xb::new(&mut self.i2c)
    }

    /// Configures the hub for `self.variant` and attaches it upstream.
    fn configure(&mut self) {
        step(HubLife::configuring);
        let config = hub_config(self.variant);
        if let Err(e) = self.dev().configure(&config) {
            cnt!(hub_config_errors: u32);
            warn!("hub config: {:?}", e);
        }
        match self.dev().attach() {
            Ok(()) => {
                info!("hub attached");
                step(HubLife::attached);
            }
            Err(e) => {
                cnt!(hub_attach_errors: u32);
                warn!("hub attach: {:?}", e);
            }
        }
    }

    /// Reset pulse, config, attach.
    async fn reset_and_configure(&mut self) {
        step(HubLife::reset);
        self.nrst.set(false);
        Timer::after_millis(1).await;
        self.nrst.set(true);
        self.configure();
    }

    /// The bring-up sequence again.
    async fn recover(&mut self, why: &str, cause: HubLoss) {
        warn!("hub: lost ({=str}), redoing bring-up", why);
        step(|life| life.lost(cause));
        self.reset_and_configure().await;
    }

    /// Reads back what [`configure`](Hub::configure) writes and the attach bit ([`check`]).
    fn check(&mut self) -> Check {
        let config = hub_config(self.variant);
        let mut dev = self.dev();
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

    /// A hub that kept running through the MCU reset (FW-46). An all-zero read may be a hub that attached just before
    /// the reset: asked again for up to [`ATTACH_GRACE`]. No answer is a hub that is suspended or busy with the host:
    /// some firmware configured it, [`Keep::Unverified`] until it answers.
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

    /// Reads VID/PID back: all-zero is a hub that browned out and waits for its config, a NAK is one that is busy with
    /// the host, which is no loss (FW-41).
    fn probe(&mut self) -> Probe {
        let mut dev = self.dev();
        let mut buf = [0u8; 1 + 4];
        match dev.read_register(REG_VENDOR_ID_LSB, &mut buf) {
            Ok(_) if buf[1..] == [0; 4] => Probe::Unconfigured,
            Ok(_) => Probe::Configured,
            Err(_) => Probe::Busy,
        }
    }
}

pub use portwright_board::hub::{SMBUS_BLOCK_MAX, SmbusBlock, SmbusRequest, SmbusTransfer};

/// Why an SMBus request failed.
#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
pub enum SmbusError {
    /// The hub did not acknowledge: busy with the host, or gone.
    Nack,
    Timeout,
    /// Arbitration, bus or overrun error.
    Bus,
    /// Not on this board: today's API names it.
    #[expect(dead_code, reason = "the release's src/ww/debug.rs matches on it")]
    NoBus,
}

/// What [`watchdog_task`] answers to an [`SmbusRequest`] with the same `seq`.
#[derive(Clone)]
pub struct SmbusResponse {
    pub seq: u8,
    pub result: Result<SmbusBlock, SmbusError>,
}

static SMBUS_REQUEST: Signal<CriticalSectionRawMutex, SmbusRequest> = Signal::new();
static SMBUS_RESPONSE: Signal<CriticalSectionRawMutex, SmbusResponse> = Signal::new();

/// How long a `debug` SMBus request may wait for the bus and the hub: a recovery in progress takes a few ms.
const SMBUS_TIMEOUT: Duration = Duration::from_millis(100);

/// Runs `request` on the hub's bus in [`watchdog_task`] and waits for its answer: the read data, or for a write
/// nothing. `Timeout` when the task doesn't answer in [`SMBUS_TIMEOUT`].
///
/// The registers of [`crate::bench`] are answered there, without the bus.
pub async fn smbus(request: SmbusRequest) -> Result<SmbusBlock, SmbusError> {
    if let Some(answer) = crate::bench::call(&request) {
        return answer;
    }
    SMBUS_RESPONSE.reset();
    let seq = request.seq;
    SMBUS_REQUEST.signal(request);
    let deadline = Instant::now() + SMBUS_TIMEOUT;
    loop {
        match embassy_time::with_deadline(deadline, SMBUS_RESPONSE.wait()).await {
            Ok(r) if r.seq == seq => return r.result,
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

/// A request for more than a block: `debug.hub_read` and `hub_write` refuse it first.
impl From<heapless::CapacityError> for SmbusError {
    fn from(_: heapless::CapacityError) -> Self {
        cnt!(hub_smbus_too_long: u32, warn);
        SmbusError::Bus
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
    fn smbus(&mut self, r: &SmbusRequest) -> Result<SmbusBlock, SmbusError> {
        let i2c = &mut self.i2c;
        match &r.transfer {
            SmbusTransfer::Write(block) => {
                i2c.blocking_write(DEVICE_ADDR, &smbus_write(r.reg, block)?)
                    .map_err(smbus_error)?;
                Ok(SmbusBlock::new())
            }
            &SmbusTransfer::Read(len) => {
                // the count byte, then the data
                let mut answer = heapless::Vec::<u8, { 1 + SMBUS_BLOCK_MAX }, u8>::new();
                answer.resize_default(1 + usize::from(len))?;
                i2c.blocking_write_read(DEVICE_ADDR, &[r.reg], &mut answer)
                    .map_err(smbus_error)?;
                let [_count, data @ ..] = answer.as_slice() else {
                    cnt!(hub_smbus_too_short: u32, warn);
                    return Err(SmbusError::Bus);
                };
                Ok(SmbusBlock::from_slice(data)?)
            }
        }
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
    let variant = read_board_variant_strap(r.strap).await;
    set_board_variant(variant);
    let (nrst, running) = ResetPin::new(r.nrst, warm);
    // HUB_I2C_EN feeds the hub bus's SDA pull-up R301: high for good, a drop would leave it floating
    core::mem::forget(Output::new(r.i2c_en, Level::High, Speed::Low));
    let mut hub = Hub {
        nrst,
        i2c: I2c::new_blocking(r.i2c2, r.scl, r.sda, Default::default()),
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
    hub
}

/// Watches for the hub having lost its config and redoes [`Hub::recover`] when it has. The bus is blocking: a poll or a
/// recovery is a handful of short transactions.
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
