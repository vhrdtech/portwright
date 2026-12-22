//! The internal bus on PC14 (SCL) / PC15 (SDA) and the TCA6408A I/O expander U202 on it (FW-96, notes_b153b.md N8, N9,
//! N12). The rules and the transfers are `portwright_board::expander`, unit-tested on the host; this module owns the
//! pins, among them the hub's RESET_N, and runs the one task that uses the bus.
//!
//! `src/power.rs` says what the header's VBUS_SW, the relay and the plug's data switch shall do and calls [`changed`];
//! [`expander_task`] does the transfer. No request waits for the bus: while the expander does not answer, switching
//! something on is refused ([`ExpanderDown`]), and a loss of the bus later switches it off (`power::expander_lost`).
//!
//! The header's voltage guard goes through here. From the ADC update that trips it (about 15 ms after the over-voltage
//! at most) to VBUS_HDR_EN low:
//! - 0.3 ms, the first write of a transfer, or 0.7 ms when a poll of ~FLT is in progress;
//! - 1.4 ms while the hub's reset rises: RESET_N goes low again for the transfer;
//! - 14 ms on a failing bus: 7 ms at most for all tries, of a poll that began just before and of the switch-off, then
//!   the MCU resets, which resets the expander.
//!
//! These count bus time: other tasks of the thread executor and interrupts add to it.

use core::cell::Cell;
use core::mem::MaybeUninit;

use cnt::cnt;
use defmt::{error, info, warn};
use embassy_futures::select::{Either3, select3};
use embassy_stm32::gpio::{Level, Output, OutputOpenDrain, Speed};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::signal::Signal;
use embassy_time::{Instant, Timer};
use portwright_board::expander::{
    Board, Expander, ExpanderError, Outcome, Outputs, SbuOpenDrain, SbuOutputs,
};
use portwright_board::soft_i2c::Lines;

use crate::{board, power, vio};

/// HCLK cycles of half a bit clock: 5 us at 64 MHz, 100 kHz. The pin accesses make it slower, never faster.
const HALF_PERIOD_CYCLES: u32 = crate::HCLK_HZ / 200_000;

/// The pins of the internal bus and the hub's reset.
struct Pins {
    /// PC14 and PC15 may only sink: open drain, 2 MHz, 30 pF (notes_b153b.md N9).
    scl: OutputOpenDrain<'static>,
    sda: OutputOpenDrain<'static>,
    /// HUB_I2C_EN, PF0: the supply of the bus pull-ups.
    supply: Output<'static>,
    /// ~HUB_RESET, PC13: R310 1K to RESET_N, R303 100K up. May only sink.
    nrst: OutputOpenDrain<'static>,
}

impl Lines for Pins {
    fn set_scl(&mut self, released: bool) {
        self.scl.set_level(Level::from(released));
    }
    fn set_sda(&mut self, released: bool) {
        self.sda.set_level(Level::from(released));
    }
    fn scl_is_high(&self) -> bool {
        self.scl.is_high()
    }
    fn sda_is_high(&self) -> bool {
        self.sda.is_high()
    }
    fn half_period(&mut self) {
        cortex_m::asm::delay(HALF_PERIOD_CYCLES);
    }
}

impl Board for Pins {
    fn set_bus_supply(&mut self, on: bool) {
        self.supply.set_level(Level::from(on));
    }
    fn hold_hub_reset(&mut self, held: bool) {
        self.nrst.set_level(Level::from(!held));
    }
    fn hub_reset_is_high(&self) -> bool {
        self.nrst.is_high()
    }
    fn now_us(&self) -> u32 {
        Instant::now().as_micros() as u32 // wraps, as the trait allows
    }
}

/// The owner of the bus, for [`expander_task`].
pub struct Bus(Expander<Pins>);

/// The I/O expander does not answer.
#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
pub struct ExpanderDown;

/// The state other tasks see.
#[derive(Clone, Copy)]
struct Shared {
    /// The expander answers.
    up: bool,
    /// ~FLT low at the last reading.
    fault: bool,
    /// What the SBU path shall do ([`set_sbu`]).
    sbu: SbuOutputs,
    /// The path leaves the LSF0102 to `adc.read`.
    adc_may_open: bool,
    /// What VIO's discharge switch shall do ([`set_vio_discharge`]).
    vio_discharge: bool,
    /// `adc.read` wants the SBU lines on its inputs ([`sense_sbu`]).
    sbu_sense: bool,
    /// The outputs the expander confirmed, `None` while it does not answer.
    held: Option<Outputs>,
    /// When it confirmed SBU_OD_EN, ms since boot.
    sbu_open_ms: Option<u32>,
    /// The last reset was [`force_reset`]'s.
    after_forced_reset: bool,
}

static SHARED: Mutex<CriticalSectionRawMutex, Cell<Shared>> = Mutex::new(Cell::new(Shared {
    up: false,
    fault: false,
    sbu: SbuOutputs::SAFE,
    adc_may_open: false,
    vio_discharge: Outputs::SAFE.vio_discharge,
    sbu_sense: false,
    held: None,
    sbu_open_ms: None,
    after_forced_reset: false,
}));

/// The wanted outputs changed.
static CHANGED: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// [`reset_hub`] asks for a reset pulse.
static HUB_RESET: Signal<CriticalSectionRawMutex, ()> = Signal::new();
/// The pulse ended.
static HUB_RELEASED: Signal<CriticalSectionRawMutex, ()> = Signal::new();

fn update(f: impl FnOnce(&mut Shared)) {
    SHARED.lock(|s| {
        let mut shared = s.get();
        f(&mut shared);
        s.set(shared);
    });
}

/// Refuses while the expander does not answer: what every request that switches something on it on asks first.
pub fn check_up() -> Result<(), ExpanderDown> {
    if SHARED.lock(Cell::get).up {
        Ok(())
    } else {
        cnt!(expander_requests_refused: u32);
        Err(ExpanderDown)
    }
}

/// The last reset switched off an expander that stopped answering ([`force_reset`]).
pub fn after_forced_reset() -> bool {
    SHARED.lock(Cell::get).after_forced_reset
}

/// ~FLT low at the last reading: U601 or a TPD6S300A reports a fault.
pub fn fault() -> bool {
    SHARED.lock(Cell::get).fault
}

/// `power::outputs` changed: [`expander_task`] brings the expander to it.
pub fn changed() {
    CHANGED.signal(());
}

/// Changes what the expander shall do, and wakes its task when that differs.
fn want(f: impl FnOnce(&mut Shared)) {
    let before = wanted();
    update(f);
    if wanted() != before {
        changed();
    }
}

/// Sets SBU_TO_USB, SBU_OD_EN and SBU_PU_EN, the SBU path's own (`src/sbu_path.rs`), and whether `adc.read` may open
/// the LSF0102 besides.
pub fn set_sbu(sbu: SbuOutputs, adc_may_open: bool) {
    want(|s| {
        s.sbu = sbu;
        s.adc_may_open = adc_may_open;
    });
}

/// The SBU path's outputs as the expander confirmed them, `None` while it does not answer.
pub fn sbu_outputs() -> Option<SbuOutputs> {
    SHARED.lock(Cell::get).held.map(|held| held.sbu)
}

/// Sets VIO_DISCH, VIO's own. It goes back on when the expander stops answering.
pub fn set_vio_discharge(on: bool) {
    want(|s| s.vio_discharge = on);
}

/// VIO_DISCH as the expander confirmed it, `None` while it does not answer.
pub fn vio_discharge() -> Option<bool> {
    SHARED.lock(Cell::get).held.map(|held| held.vio_discharge)
}

/// Opens the LSF0102 between the SBU lines and the ADC's pins, or gives it back. The SBU path comes first: it says
/// when this counts ([`set_sbu`]).
pub fn sense_sbu(on: bool) {
    want(|s| s.sbu_sense = on);
}

/// Since when the LSF0102 is open, ms since boot.
#[cfg(feature = "adc-api")]
pub fn sbu_open_ms() -> Option<u32> {
    SHARED.lock(Cell::get).sbu_open_ms
}

fn wanted() -> Outputs {
    let shared = SHARED.lock(Cell::get);
    let mut sbu = shared.sbu;
    if shared.sbu_sense && shared.adc_may_open {
        sbu.open_drain = SbuOpenDrain::Enabled;
    }
    let power = power::outputs();
    Outputs {
        relay: power.relay,
        header_vbus: power.header_vbus,
        data_cut: power.data_cut,
        vio_discharge: shared.vio_discharge,
        sbu,
    }
}

/// Takes the pins, the bus switched off. `warm`: the last reset was not a power-on or brown-out, the pull-up kept
/// RESET_N high and the hub running (FW-46). Otherwise the hub gets its reset pulse here, with the bus low as its strap
/// mode wants, and is released on return.
pub async fn start(r: board::HubBoardResources, warm: bool) -> Bus {
    count_forced_reset();
    let nrst = if warm { Level::High } else { Level::Low };
    let pins = Pins {
        supply: Output::new(r.i2c_en, Level::Low, Speed::Low),
        scl: OutputOpenDrain::new(r.scl, Level::Low, Speed::Low),
        sda: OutputOpenDrain::new(r.sda, Level::Low, Speed::Low),
        nrst: OutputOpenDrain::new(r.nrst, nrst, Speed::Low),
    };
    let mut bus = Expander::new(pins, !warm);
    // no transfer while the hub is held: nothing is switched on yet
    while bus.holds_hub() {
        let step = bus.step(Outputs::SAFE);
        if bus.holds_hub() {
            Timer::after_micros(step.again_us.into()).await;
        }
    }
    Bus(bus)
}

/// A reset pulse for the hub; returns once RESET_N is released.
pub async fn reset_hub() {
    HUB_RELEASED.reset();
    HUB_RESET.signal(());
    HUB_RELEASED.wait().await;
}

/// The owner of the bus: brings the expander's outputs to [`wanted`] when they change, polls ~FLT in between
/// (`portwright_board::expander::FAULT_POLL_US`) and gives the hub its reset pulses. A step blocks for 0.4 ms (poll) or
/// 1 ms (change), 7 ms at most when every try fails.
#[embassy_executor::task]
pub async fn expander_task(bus: Bus) {
    let Bus(mut bus) = bus;
    let mut again_us = 0;
    // the outage is in the log: once, not at every retry
    let mut outage_logged = false;
    loop {
        let next = Timer::after_micros(u64::from(again_us));
        if let Either3::Third(()) = select3(next, CHANGED.wait(), HUB_RESET.wait()).await {
            bus.reset_hub();
        }
        let held = bus.holds_hub();
        let step = bus.step(wanted());
        again_us = step.again_us;
        for _ in 0..step.errors {
            cnt!(expander_bus_errors: u32);
        }
        if held && !bus.holds_hub() {
            HUB_RELEASED.signal(());
        }
        let (up, fault, held) = (bus.is_up(), bus.fault(), bus.held());
        update(|s| {
            s.up = up;
            s.fault = fault;
            s.held = held;
            let open = held.is_some_and(|h| h.sbu.open_drain == SbuOpenDrain::Enabled);
            s.sbu_open_ms = match s.sbu_open_ms {
                _ if !open => None,
                Some(since) => Some(since),
                None => Some(Instant::now().as_millis() as u32),
            };
        });
        // VIO and the SBU path go off with the expander, and on once it did its part
        vio::poll();
        match step.outcome {
            Outcome::Waiting | Outcome::Settled => {}
            Outcome::Found => {
                outage_logged = false;
                info!("I/O expander: answers, every output off");
            }
            Outcome::Down(e) => {
                cnt!(expander_down_retries: u32);
                if !outage_logged {
                    outage_logged = true;
                    warn!("I/O expander: {}, retrying", e);
                }
            }
            Outcome::Lost(e) => {
                outage_logged = !up;
                lost(e);
            }
            Outcome::Stuck(e) => {
                error!("I/O expander: {} with a switch on, resetting", e);
                force_reset()
            }
        }
    }
}

/// The bus failed and every output is off: what was on is reported off.
fn lost(e: ExpanderError) {
    cnt!(expander_lost: u32, warn);
    warn!("I/O expander: {}, every output off", e);
    update(|s| s.sbu_sense = false);
    power::expander_lost();
}

/// [`FORCED_RESET`] after a [`force_reset`].
const FORCED: u32 = 0x5202_0FF5;

/// Tells the next boot that the last reset was [`force_reset`]'s. RAM that a reset keeps and a power cycle does not.
#[unsafe(link_section = ".uninit.FORCED_RESET")]
static mut FORCED_RESET: MaybeUninit<u32> = MaybeUninit::uninit();

/// Resets the MCU: NRST resets the expander too, whose outputs go to their pulls, off. Nothing is on after it, VIO
/// neither ([`after_forced_reset`]), so a bus that stays broken does not come here again.
fn force_reset() -> ! {
    // SAFETY: only this task and `start`, which ran before it, touch the word
    unsafe { (&raw mut FORCED_RESET).write(MaybeUninit::new(FORCED)) };
    cortex_m::asm::dsb();
    cortex_m::peripheral::SCB::sys_reset()
}

/// Counts a [`force_reset`] at the next boot and notes it for [`after_forced_reset`].
fn count_forced_reset() {
    // SAFETY: as in `force_reset`; any bit pattern is a u32, and a volatile read of RAM a reset kept is what this wants
    let word = unsafe { (&raw const FORCED_RESET).cast::<u32>().read_volatile() };
    if word == FORCED {
        // SAFETY: as above
        unsafe { (&raw mut FORCED_RESET).write(MaybeUninit::new(0)) };
        update(|s| s.after_forced_reset = true);
        cnt!(expander_forced_resets: u32, warn);
        warn!("the last reset switched off an I/O expander that stopped answering");
    }
}
