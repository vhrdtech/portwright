//! Plug VBUS, header VBUS, the relay and the data cut: off, and every request to change that is refused.

use portwright_api::{DataPath, PowerError, VbusMode, VbusState};
use portwright_board::power::{CycleError, ModeError, Timed};
use portwright_board::shortcut::{Action, Refused};
use ww_si::{Millis, Second};

use crate::expander::ExpanderDown;
use crate::ww::ReplyTo;

#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
pub enum Which {
    Plug,
    Header,
}

#[derive(Clone, Copy)]
pub enum PowerRefused {
    Mode(ModeError),
    Expander,
}

impl From<ExpanderDown> for PowerRefused {
    fn from(_: ExpanderDown) -> Self {
        Self::Expander
    }
}

#[expect(dead_code, reason = "the release's src/ww matches on it")]
pub enum UsbCycleRefused {
    Cycle(CycleError),
    Expander,
}

#[expect(dead_code, reason = "the release's src/ww matches on it")]
pub enum CycleMethod {
    VbusCycle,
    UsbCycle,
    VbusPulse,
    Button,
}

pub struct CycleDone {
    pub method: CycleMethod,
    pub reply_to: Option<ReplyTo>,
    pub result: Result<VbusState, PowerRefused>,
    pub off_us: u32,
    pub late_us: u32,
}

/// Off is what it is; anything else has no measurement to guard it.
fn only_off(mode: &VbusMode) -> Result<(), ModeError> {
    match mode {
        VbusMode::ForceOff => Ok(()),
        _ => Err(ModeError::NoMeasurement),
    }
}

pub fn write_plug_mode(mode: VbusMode) -> Result<(), Refused> {
    only_off(&mode).map_err(Refused::Mode)
}

pub fn set_plug_mode(mode: VbusMode) -> Result<(), ModeError> {
    only_off(&mode)
}

/// Nothing goes on here, so there is nothing to count for.
pub fn set_plug_off_after(after: Option<Millis<u32>>) -> Result<(), PowerError> {
    match after {
        None => Ok(()),
        Some(_) => Err(PowerError::NoMeasurement),
    }
}

pub fn plug_off_after() -> Option<Millis<u32>> {
    None
}

pub fn set_header_mode(mode: VbusMode) -> Result<(), PowerRefused> {
    only_off(&mode).map_err(PowerRefused::Mode)
}

pub fn mode(_which: Which) -> VbusMode {
    VbusMode::ForceOff
}

pub fn state(_which: Which) -> VbusState {
    VbusState::Off
}

pub fn plug_is_sink() -> bool {
    false
}

pub fn gives_plug_vbus() -> bool {
    false
}

pub fn pd_sink_holds() -> bool {
    false
}

pub fn follow_plug_cc() {}

pub fn on_adc() {}

pub fn check_halt() {}

pub async fn start_timed(
    _method: CycleMethod,
    _times: Timed,
    _release_sbu: bool,
    _reply_to: Option<ReplyTo>,
) -> Result<(), CycleError> {
    Err(CycleError::WrongState)
}

pub fn press(_action: Action) -> Result<bool, Refused> {
    Err(Refused::Cycle(CycleError::WrongState))
}

pub async fn start_usb_cycle(
    _off: &Second,
    _with_vbus: bool,
    _reply_to: Option<ReplyTo>,
) -> Result<(), UsbCycleRefused> {
    Err(UsbCycleRefused::Cycle(CycleError::WrongState))
}

pub async fn wait_event() {
    core::future::pending().await
}

pub fn take_cycle_done() -> Option<CycleDone> {
    None
}

pub fn set_data(path: DataPath) -> Result<(), ExpanderDown> {
    match path {
        DataPath::Connected => Ok(()),
        DataPath::Cut => Err(ExpanderDown),
    }
}

pub fn data() -> DataPath {
    DataPath::Connected
}

pub fn set_relay(closed: bool) -> Result<(), ExpanderDown> {
    if closed { Err(ExpanderDown) } else { Ok(()) }
}

pub fn relay() -> bool {
    false
}

pub fn press_refused_name(_e: Refused) -> defmt::Str {
    defmt::intern!("not on the bench image")
}
