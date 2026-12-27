//! The pins of the CAN ports and what they may drive (FW-36): one thread-mode task per port, which tells the driver the
//! mode in effect.
//!
//! A port drives TX only while [`Permit::check`] allows it: a usable clock, and on the plug a target with power whose
//! level is not below VIO, as for `uart[0]`. A mode that drives is refused when that is not so within [`START`]. When
//! it stops being so later the port listens, and drives again once it may.
//!
//! On the plug the line stops first and the controller is told after; to drive, the path comes first and the
//! controller, recessive until then, after.

use cnt::cnt;
use core::cell::RefCell;
use embassy_futures::select::{Either, select};
use embassy_sync::blocking_mutex::Mutex as BlockingMutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::mutex::Mutex;
use embassy_sync::signal::Signal;
use embassy_time::{Duration, Instant, Timer};
use portwright_api::{Cause, McuPin, Orientation};
use portwright_board::can::trim::Clock;
use portwright_board::can::{self as rules, HwConfig, Permit, Port, Silenced};
use portwright_board::pins::{Holder, MODE_ALTERNATE, PinWrite, holder_pins};
use portwright_board::sbu::path::{Direction, Lines, Route};
use portwright_board::sbu::{self, Drive, UartGuard};
use portwright_board::vio::target::LevelCheck;
use wire_weaver::prelude::{CommonError, Detail};
use ww_can_bus::Mode;

use super::driver::{self, Command, Reply};
use super::{COUNT, trim};
use crate::sbu_path::{self, Source};
use crate::sbu_uart::{idle_levels, plug_vbus};
use crate::{pins, target, vio, ww};

type Error = CommonError<'static, Cause>;

/// How long a mode that drives may wait for the clock, the target's power and its level.
const START: Duration = Duration::from_millis(1_000);
/// Between two looks at what a driving port needs; `uart[0]` lets go of a target that lost its power as fast.
const DRIVING_POLL: Duration = Duration::from_millis(5);
/// Between two looks of a port that waits to drive.
const WAITING_POLL: Duration = Duration::from_millis(20);
/// FDCAN1 on PB8 / PB9 and FDCAN2 on PB1 / PB5 (DS13560 rev 5, tables 13 and 14).
const AF_FDCAN: u8 = 3;
/// RX low threshold of the MCU's 3.3 V side: the header's level shifter passes VIO, and nothing pulls it up further.
const HEADER_VIO_MIN_MV: u16 = 3_000;
/// Slew rate of the header's TX: enough for 5 Mbit/s.
const HEADER_TX_SPEED: u8 = 1;
/// SBU1 receives, SBU2 sends.
const DRIVING: Route = Route::PushPull(Lines {
    sbu1: Direction::Receive,
    sbu2: Direction::Transmit,
});

static REQUESTS: [Channel<CriticalSectionRawMutex, HwConfig, 1>; COUNT] =
    [const { Channel::new() }; COUNT];
static ANSWERS: [Signal<CriticalSectionRawMutex, Result<(), Error>>; COUNT] =
    [const { Signal::new() }; COUNT];
/// Why a port that was asked to drive only listens now.
static SILENCED: [BlockingMutex<CriticalSectionRawMutex, RefCell<Option<Error>>>; COUNT] =
    [const { BlockingMutex::new(RefCell::new(None)) }; COUNT];
static ASKING: [Mutex<CriticalSectionRawMutex, ()>; COUNT] = [const { Mutex::new(()) }; COUNT];

/// Sets `port` up as `hw` says, or leaves it off with the cause. Mode `Off` gives the pins back.
pub async fn configure(port: Port, hw: HwConfig) -> Result<(), Error> {
    let i = port as usize;
    let _asking = ASKING[i].lock().await;
    REQUESTS[i].send(hw).await;
    ANSWERS[i].wait().await
}

/// Why `port` only listens while it was asked to drive.
pub fn silenced(port: Port) -> Option<Error> {
    SILENCED[port as usize].lock(|s| s.borrow().clone())
}

/// Observers of `status` hear of a change.
fn set_silenced(port: Port, why: Option<Error>) {
    let is_new = SILENCED[port as usize].lock(|s| {
        let is_new = *s.borrow() != why;
        *s.borrow_mut() = why;
        is_new
    });
    if is_new {
        ww::OBSERVE.wake();
    }
}

/// Takes `port` off the bus and its pins, when it has them.
pub async fn stop(port: Port) {
    if pins::holds(holder(port)) && configure(port, HwConfig::OFF).await.is_err() {
        cnt!(can_off_errors: u32, warn);
    }
}

const fn holder(port: Port) -> Holder {
    match port {
        Port::Plug => Holder::PlugCan,
        Port::Header => Holder::HeaderCan,
    }
}

#[embassy_executor::task(pool_size = COUNT)]
pub async fn port_task(port: Port) {
    let (requests, answers) = (&REQUESTS[port as usize], &ANSWERS[port as usize]);
    let mut session = Session::new(port);
    loop {
        let asked = match session.poll_after() {
            None => requests.receive().await,
            Some(after) => match select(requests.receive(), Timer::after(after)).await {
                Either::First(hw) => hw,
                Either::Second(()) => {
                    set_silenced(port, session.look().await.err());
                    continue;
                }
            },
        };
        let changed = session.change(asked).await;
        // it drives as asked, or it is off
        set_silenced(port, None);
        answers.signal(changed);
    }
}

struct Session {
    port: Port,
    hw: HwConfig,
    /// The mode the driver is in.
    mode: Mode,
    /// Whose power and level the plug's lines wait for.
    guard: UartGuard,
    level: LevelCheck,
    polled: Instant,
}

impl Session {
    fn new(port: Port) -> Self {
        Self {
            port,
            hw: HwConfig::OFF,
            mode: Mode::Off,
            guard: UartGuard::new(Orientation::Normal, true, None),
            level: LevelCheck::default(),
            polled: Instant::MIN,
        }
    }

    /// When to look again; a mode that never drives needs no look.
    fn poll_after(&self) -> Option<Duration> {
        rules::mode_drives(self.hw.mode).then_some(if rules::mode_drives(self.mode) {
            DRIVING_POLL
        } else {
            WAITING_POLL
        })
    }

    async fn change(&mut self, hw: HwConfig) -> Result<(), Error> {
        // the frames on their way go out before the line goes quiet
        if self.mode != Mode::Off && self.run(Mode::Off).await.is_err() {
            cnt!(can_off_errors: u32, warn);
        }
        self.quiet();
        let result = self.start(hw).await;
        if result.is_err() {
            self.off().await;
        }
        result
    }

    async fn start(&mut self, hw: HwConfig) -> Result<(), Error> {
        if !rules::mode_uses_pins(hw.mode) {
            // off the pins before the loopback starts
            self.off().await;
            self.hw = hw;
            return self.run(hw.mode).await;
        }
        self.hw = hw;
        if !pins::holds(holder(self.port)) {
            pins::claim(holder(self.port)).map_err(ww::common_error)?;
        }
        vio::check_on()?;
        match self.port {
            Port::Plug => {
                self.guard = UartGuard::new(Orientation::Normal, true, None);
                self.level = LevelCheck::default();
                self.polled = Instant::now();
                self.receive_on_plug();
                self.quiet();
                sbu_path::ready().await?;
            }
            Port::Header => {
                if vio::line_mv() < HEADER_VIO_MIN_MV {
                    return Err(wrong_state(Cause::Vio));
                }
                header_pins();
            }
        }
        // listens meanwhile
        self.run(rules::effective(
            hw.mode,
            Permit {
                clock: Clock::Lost,
                target_powered: false,
            },
        ))
        .await?;
        if !rules::mode_drives(hw.mode) {
            return Ok(());
        }
        let deadline = Instant::now() + START;
        while let Err(why) = self.look().await {
            if Instant::now() >= deadline {
                return Err(why);
            }
            Timer::after(WAITING_POLL).await;
        }
        Ok(())
    }

    /// Brings the port to the mode it may run in now; `Err` says why it only listens.
    async fn look(&mut self) -> Result<(), Error> {
        let permit = self.permit().await;
        let refused = permit.and_then(|p| {
            p.check(self.hw.mode).map_err(|s| match s {
                Silenced::Clock => wrong_state(Cause::CanClock),
                Silenced::TargetUnpowered => CommonError::NoPower {
                    rail: Detail::Typed(Cause::PlugVbus),
                },
            })
        });
        let mode = if refused.is_ok() {
            self.hw.mode
        } else {
            Mode::ListenOnly
        };
        if mode == self.mode {
            return refused;
        }
        if refused.is_ok() {
            if self.port == Port::Plug {
                sbu_path::set_route(Holder::PlugCan, DRIVING, Source::Alternate(AF_FDCAN));
                if let Err(e) = sbu_path::ready().await {
                    self.quiet();
                    return Err(e);
                }
            }
        } else {
            cnt!(can_silenced: u32);
            self.quiet();
        }
        self.run(mode).await?;
        ww::OBSERVE.wake();
        refused
    }

    /// What the port may do now; on the plug `Err` while the target's level is not known or below VIO.
    async fn permit(&mut self) -> Result<Permit, Error> {
        let clock = trim::clock();
        if self.port == Port::Header {
            return Ok(Permit {
                clock,
                target_powered: true,
            });
        }
        let vio_mv = vio::line_mv();
        let vbus = plug_vbus();
        let is_driving = rules::mode_drives(self.mode);
        self.level.look(target::now_ms(), vbus);
        let levels = if is_driving { None } else { idle_levels() };
        let elapsed_ms = self.polled.elapsed().as_millis() as u32;
        self.polled += Duration::from_millis(u64::from(elapsed_ms));
        let target_powered = matches!(self.guard.poll(elapsed_ms, vbus, levels), Drive::Line(_));
        let permit = Permit {
            clock,
            target_powered,
        };
        if !target_powered {
            self.level.forget();
            return Ok(permit);
        }
        if !is_driving && self.level.is_due(target::now_ms(), vio_mv, false) {
            // measured on the quiet route
            if let Some(state) = target::at_vio(vio_mv).await {
                self.level.measured(target::now_ms(), vio_mv, state);
            }
        }
        if self.level.passed(vio_mv) {
            Ok(permit)
        } else {
            Err(if vio_mv == 0 {
                CommonError::NoPower {
                    rail: Detail::Typed(Cause::Vio),
                }
            } else {
                wrong_state(Cause::TargetLevel)
            })
        }
    }

    /// Tells the driver.
    async fn run(&mut self, mode: Mode) -> Result<(), Error> {
        self.mode = mode;
        match driver::command(self.port, Command::Configure(self.hw, mode)).await {
            Reply::Done => Ok(()),
            Reply::Failed | Reply::NotBusOff | Reply::Aborted(_) => {
                cnt!(can_driver_refusals: u32, warn);
                self.mode = Mode::Off;
                Err(CommonError::Refused {
                    reason: Detail::Typed(Cause::CanTiming),
                })
            }
        }
    }

    /// Nothing drives the plug's lines: pull-downs hold them, both translators receive.
    fn quiet(&self) {
        if self.port == Port::Plug && pins::holds(Holder::PlugCan) {
            crate::sbu_uart::pull_down();
            sbu_path::set_route(
                Holder::PlugCan,
                Route::OpenDrain,
                Source::Alternate(AF_FDCAN),
            );
        }
    }

    /// PB8 is FDCAN1's receiver on either route. The pull-up counts while VIO is off.
    fn receive_on_plug(&self) {
        sbu_path::write_pin(sbu::SBU1_PP, receiver());
    }

    async fn off(&mut self) {
        self.hw = HwConfig::OFF;
        if self.mode != Mode::Off && self.run(Mode::Off).await.is_err() {
            cnt!(can_off_errors: u32, warn);
        }
        match self.port {
            Port::Plug => sbu_path::release(Holder::PlugCan),
            Port::Header if pins::holds(Holder::HeaderCan) => {
                pins::set_analog(holder_pins(Holder::HeaderCan));
                pins::release(Holder::HeaderCan);
            }
            Port::Header => {}
        }
    }
}

fn wrong_state(reason: Cause) -> Error {
    CommonError::WrongState {
        reason: Detail::Typed(reason),
    }
}

fn receiver() -> PinWrite {
    PinWrite {
        output: None,
        open_drain: false,
        pull: 1,
        af: Some(AF_FDCAN),
        mode: MODE_ALTERNATE,
    }
}

/// H0 sends, H3 receives; the controller holds H0 recessive until it is in a mode that sends.
fn header_pins() {
    const PINS: [McuPin; 2] = [
        holder_pins(Holder::HeaderCan)[0],
        holder_pins(Holder::HeaderCan)[1],
    ];
    let [tx, rx] = PINS;
    pins::write(rx, receiver());
    if pins::set_speed(tx, HEADER_TX_SPEED, Holder::HeaderCan).is_err() {
        cnt!(can_pin_errors: u32, warn);
    }
    pins::write(
        tx,
        PinWrite {
            pull: 0,
            ..receiver()
        },
    );
}
