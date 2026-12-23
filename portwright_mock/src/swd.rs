//! The SWD session of a debugger on SBU (CORE-22), under the firmware's rules.

use portwright_api::{Cause, Hertz, Orientation, SbuFunction, SwdSession};
use portwright_board::pins::Holder;
use portwright_board::sbu::path::Status;
use portwright_board::sbu::turn;
use portwright_dap::silence::{Silence, TICK_MS};
use wire_weaver::CommonError;

use super::MockState;

/// The debugger's silence in a session of [`MockState::swd_connect`], on the scene clock.
#[derive(Debug, Clone)]
pub struct HostSilence {
    silence: Silence,
    /// Since the last packet or tick.
    since_us: u64,
}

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
        self.swd_silence = Some(HostSilence {
            silence: Silence::new(self.gives_plug_vbus()),
            since_us: 0,
        });
        Ok(())
    }

    /// `DAP_Disconnect`: the lines go Hi-Z and the plug CC is free.
    pub fn swd_disconnect(&mut self) {
        self.sbu_function = SbuFunction::Off;
        self.swd_session = SwdSession::Idle;
        self.swd_silence = None;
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

    /// `dt_us` pass on the scene clock without a packet of the debugger. A session it is silent in for too long ends, as
    /// in the firmware (`portwright_dap::silence`, FW-71).
    pub(super) fn swd_silent_for(&mut self, dt_us: u64) {
        const TICK_US: u64 = TICK_MS as u64 * 1_000;
        let gives_vbus = self.gives_plug_vbus();
        let Some(host) = &mut self.swd_silence else {
            return;
        };
        host.since_us += dt_us;
        if host.since_us < TICK_US {
            return;
        }
        host.since_us -= TICK_US;
        if host.silence.tick(gives_vbus) {
            self.swd_disconnect();
            self.swd_went_silent = true;
        }
    }

    /// Whether a packet of the debugger finds a session whose lines are connected.
    pub fn swd_ready(&mut self) -> bool {
        let gives_vbus = self.gives_plug_vbus();
        if let Some(host) = &mut self.swd_silence {
            host.silence.packet(gives_vbus);
            host.since_us = 0;
        }
        self.sbu_function == SbuFunction::Swd && self.follow_sbu() == Status::Ready
    }
}
