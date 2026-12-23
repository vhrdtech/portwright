//! No SWD host: CMSIS-DAP answers and enumerates as in the release, a connect is refused.

use portwright_api::{Cause, Orientation, SwdPort};
use portwright_board::pins::Denied;
use portwright_dap::dap::{Access, Fault, Gone, Host, Levels, Pace, Swdio};
use portwright_dap::silence;

pub fn set_orientation(_orientation: Orientation) {}

pub fn orientation() -> Orientation {
    Orientation::Auto
}

pub fn port() -> SwdPort {
    SwdPort::Plug
}

pub fn set_port(to: SwdPort) -> Result<(), Denied> {
    match to {
        SwdPort::Plug => Ok(()),
        _ => Err(Denied::Refused(Cause::ExpanderBus)),
    }
}

pub fn reset_port() {}

pub fn session() -> Option<(Orientation, u32)> {
    None
}

pub async fn release(_port: SwdPort) {}

pub fn silence_target() -> silence::Target {
    silence::Target::Plug
}

pub async fn wait_release_request() {
    core::future::pending().await
}

pub fn signal_release_done() {}

pub struct SwdHost;

impl SwdHost {
    pub fn new() -> Self {
        Self
    }

    pub fn begin(&mut self) {}
}

impl Host for SwdHost {
    async fn connect(&mut self) -> bool {
        cnt::cnt!(swd_not_on_bench: u32);
        false
    }

    fn disconnect(&mut self) {}

    fn connected(&self) -> bool {
        false
    }

    fn set_clock(&mut self, _hz: u32) {}

    fn access(&mut self, _access: Access, _data: u32, _idle: u8) -> Result<u32, Fault> {
        Err(Fault::Protocol)
    }

    fn clock_out(&mut self, _word: u32, _bits: u32) -> Result<(), Gone> {
        Err(Gone)
    }

    fn clock_in(&mut self, _bits: u32) -> Result<u32, Gone> {
        Err(Gone)
    }

    fn turn(&mut self, _to: Swdio) {}

    fn take_reset(&mut self) -> bool {
        false
    }

    fn set_levels(&mut self, _swclk: Option<bool>, _swdio: Option<bool>, _nreset: Option<bool>) {}

    fn levels(&self) -> Levels {
        Levels {
            swclk: false,
            swdio: false,
            nreset: true,
        }
    }

    async fn pace(&mut self) -> Pace {
        Pace::Go
    }

    async fn sleep(&mut self, us: u32) -> Pace {
        embassy_time::Timer::after_micros(us.into()).await;
        Pace::Go
    }
}
