//! USB hub U301 (USB2514B on every B153B) bring-up and brown-out recovery (FW-18). The MCU's own USB sits behind it on
//! hub port 1, so nothing enumerates on the host until the hub runs.
//!
//! The hub boots in its strap mode and attaches by itself (notes_b153b.md N8). Its SMBus is PC14 / PC15, bit-banged
//! and shared with the TCA6408, which is not built yet (FW-52): [`Hub`] has no bus, so there is nothing to
//! configure, read back or probe, `debug.hub_read` / `hub_write` answer `Unsupported`, and only `hub.recover` resets
//! the hub. The code that configures the hub over SMBus (config and attach through the `usb251xb` crate: typed
//! registers, port swap, VID/PID readback, FW-6) runs once [`Hub::i2c`] is a bus.
//!
//! The hub and the MCU share `+3V3_DCDC`. A hard turn-on load on the header's switched VBUS (FW-14) can sag that rail
//! enough to reset the hub but not the MCU: a hub configured over SMBus comes back powered but unconfigured and
//! un-attached, and only redoing this bring-up gets it back. [`watchdog_task`] notices the loss two ways:
//! `src/ww/mod.rs` calls [`request_recovery`] when the composite USB device (on hub port 1) drops out of the
//! configured state after having reached it once (the hub's own reset bounces that port along with the rest of the
//! chip, so this fires within a USB frame or two of the brown-out), and a periodic I2C probe backstops it for a
//! brown-out that does not bounce the MCU's own port.
//!
//! An MCU reset leaves the hub alone (FW-46): a pull-up holds its reset line high. [`bring_up`] then reads the hub's
//! config back ([`portwright_board::hub::check`]) and keeps the hub when it holds what this firmware writes and is
//! attached, so a DUT on a downstream port keeps its USB link through a firmware update, a crash or a reboot; only
//! the MCU's own device on port 1 re-enumerates. Anything else (another firmware's config, a hub that lost its
//! config) gets the reset pulse and the config as after a power cycle.

use core::cell::RefCell;

use crate::board;
use cnt::cnt;
use defmt::{debug, info, warn};
use embassy_futures::select::{Either4, select4};
use embassy_stm32::Peri;
use embassy_stm32::gpio::{Level, Output, OutputOpenDrain, Speed};
use embassy_stm32::i2c::{I2c, Master};
use embassy_stm32::mode::Blocking;
use embassy_stm32::peripherals::PC13;
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use portwright_api::{BoardVariant, HubLoss, HubState};
use portwright_board::hub::{Check, HubLife, RecoveryStep, check, hub_config, recovery_step};
use usb251xb::Usb251xb;
use usb251xb::register::{DEVICE_ADDR, REG_CONFIG_BYTE_1, REG_VENDOR_ID_LSB};

/// How long to wait after releasing the hub from reset before talking to it over I2C. 0: tried 0/5/100/1000 ms
/// on a B153A (14 Oct 2026) and all four read [`Hub::read_power_on_defaults`] back as all-zero, so there is no
/// settle time that makes a difference here — see that function's doc for what the all-zero read means. The
/// config write itself (register block_write) has always landed with no delay at all, pre- and post-HUB-5.
const HUB_RESET_RELEASE_SETTLE_MS: u64 = 0;

/// The board variant, `device.variant` (FW-11 hw_info): U301 is a USB2514B on every B153B (B153B BOM).
const BOARD_VARIANT: BoardVariant = BoardVariant::Plus;

pub fn board_variant() -> BoardVariant {
    BOARD_VARIANT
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

/// The hub's RESET_N on PC13: R303 100K up and R310 1K from PC13 (notes_b153b.md N8), which hold the hub running through
/// an MCU reset. The GPIO sinks it, open drain.
struct ResetPin {
    pin: OutputOpenDrain<'static>,
}

impl ResetPin {
    /// Takes the reset line as the last reset left it and says whether the hub kept running through it (FW-46);
    /// holds it in reset otherwise. `warm`: the last reset was not a power-on or brown-out.
    fn new(pc13: Peri<'static, PC13>, warm: bool) -> (Self, bool) {
        // the pull-up kept it high through the reset, a power-on reset started the hub unconfigured
        let level = if warm { Level::High } else { Level::Low };
        let pin = OutputOpenDrain::new(pc13, level, Speed::Low);
        (ResetPin { pin }, warm)
    }

    /// Low (hub in reset) or high (`run`).
    fn set(&mut self, run: bool) {
        self.pin
            .set_level(if run { Level::High } else { Level::Low });
    }
}

/// Owns the hub's reset pin and I2C bus for the life of the firmware, so [`watchdog_task`] can redo the
/// bring-up. The bus itself stays a plain [`I2c`]: [`dev`](Hub::dev) wraps `&mut` it in a fresh [`Usb251xb`] per call instead of
/// the driver owning it outright.
pub struct Hub {
    nrst: ResetPin,
    /// `None` until FW-52: the hub runs in its strap mode (module doc).
    i2c: Option<I2c<'static, Blocking, Master>>,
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
    /// PID signal here to read before configuring. This read stays only as a logged diagnostic (so the all-zero result is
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

    /// Configures the hub for [`BOARD_VARIANT`] and attaches it upstream. Without a bus the hub attaches by itself.
    fn configure(&mut self) {
        step(HubLife::configuring);
        if self.i2c.is_none() {
            info!("hub: strap mode, attaches by itself");
            step(HubLife::attached);
            return;
        }
        self.read_power_on_defaults();
        if let Some(Err(e)) = self
            .dev()
            .map(|mut d| d.configure(&hub_config(BOARD_VARIANT)))
        {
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

    /// The bring-up sequence again: reset pulse, config, attach.
    async fn recover(&mut self, why: &str, cause: HubLoss) {
        warn!("hub: lost ({=str}), redoing bring-up", why);
        step(|life| life.lost(cause));
        self.reset_and_configure().await;
    }

    /// Reads back what [`configure`](Hub::configure) writes and the attach bit ([`check`]). A hub without a bus has
    /// nothing to read back: it keeps what its straps gave it.
    fn check(&mut self) -> Check {
        let config = hub_config(BOARD_VARIANT);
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
    /// This firmware has no bus to the hub yet (FW-52).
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

/// Keeps the hub when it ran through the last reset with this firmware's config
/// (FW-46, [`Hub::keep`]); else releases it from reset, writes its config and attaches it upstream. `warm`: the last
/// reset was not a power-on or brown-out.
pub async fn bring_up(r: board::HubBoardResources, warm: bool) -> Hub {
    let (nrst, running) = ResetPin::new(r.nrst, warm);
    // HUB_I2C_EN supplies the hub bus pull-ups: off for the strap mode (src/board.rs)
    let i2c_en = Output::new(r.i2c_en, board::HUB_I2C_EN_LEVEL, Speed::Low);

    let mut hub = Hub {
        nrst,
        i2c: None,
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

/// Watches for the hub having lost its config (module doc) and redoes [`Hub::recover`] when it has. Each poll or
/// recovery is a handful of short blocking I2C transactions, not a busy-loop, so it only delays other tasks by that
/// long.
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
