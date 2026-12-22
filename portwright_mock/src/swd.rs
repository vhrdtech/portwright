//! The SWD session of a debugger on SBU (CORE-22), under the firmware's rules.

use portwright_api::{Cause, Hertz, Orientation, SbuFunction, SwdSession};
use portwright_board::pins::Holder;
use portwright_board::sbu::path::Status;
use portwright_board::sbu::turn;
use wire_weaver::CommonError;

use super::MockState;

impl MockState {
    /// A debugger's `DAP_Connect` at `asked_hz`, under the firmware's rules: the lines need VIO and nothing else on
    /// them; the plug CC is driven unless another function has it; the clock is capped to what the lines carry.
    ///
    /// # Errors
    ///
    /// `NoPower` with `Cause::Vio`, `Refused` without the I/O expander, `InUse` with the holder of the lines.
    pub fn swd_connect(&mut self, asked_hz: u32) -> Result<(), CommonError<'static, Cause>> {
        self.check_sbu_supplies()?;
        self.take_sbu(SbuFunction::Swd)?;
        if let Err(e) = self.check_sbu_path() {
            self.swd_disconnect();
            return Err(e);
        }
        if self.claims_now().claim(Holder::SwdCc).is_ok() {
            let _held = self.claims.claim(Holder::SwdCc);
        }
        self.swd_session = SwdSession::Connected {
            clock: Hertz::base(turn::swclk_hz(asked_hz, self.vio_mv)),
            orientation: match self.orientation {
                Orientation::Swapped => Orientation::Swapped,
                // the scenes' cables are in the normal way, and the target's SWCLK pull-down says so
                Orientation::Auto | Orientation::Normal => Orientation::Normal,
            },
        };
        Ok(())
    }

    /// `DAP_Disconnect`: the lines go Hi-Z and the plug CC is free.
    pub fn swd_disconnect(&mut self) {
        self.sbu_function = SbuFunction::Off;
        self.swd_session = SwdSession::Idle;
        self.claims.release(Holder::SwdCc);
        self.follow_sbu();
    }

    /// The session drives the plug CC as the source of a debug accessory.
    pub fn swd_drives_cc(&self) -> bool {
        self.claims.holds_any(Holder::SwdCc)
    }

    /// The SWCLK of the session, after the cap; `None` without one.
    pub fn swd_clock_hz(&self) -> Option<u32> {
        match &self.swd_session {
            SwdSession::Connected { clock, .. } => Some(clock.to_f64() as u32),
            _ => None,
        }
    }

    /// A session whose lines are connected.
    pub fn swd_ready(&mut self) -> bool {
        self.sbu_function == SbuFunction::Swd && self.follow_sbu() == Status::Ready
    }
}
