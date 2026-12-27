//! The SWD session of a debugger on SBU (CORE-22) or the header (FW-116), under the firmware's rules.

use portwright_api::{Cause, HeaderFunction, Hertz, Orientation, SbuFunction, SwdPort, SwdSession};
use portwright_board::header;
use portwright_board::pins::{Denied, Holder};
use portwright_board::sbu::path::Status;
use portwright_board::sbu::turn;
use portwright_dap::silence::{Silence, TICK_MS, Target};
use wire_weaver::CommonError;

use super::{MockState, common_error};

/// The debugger's silence in a session of [`MockState::swd_connect`], on the scene clock.
#[derive(Debug, Clone)]
pub struct HostSilence {
    silence: Silence,
    /// Since the last packet or tick.
    since_us: u64,
}

impl MockState {
    /// Whether a session runs.
    pub fn swd_connected(&self) -> bool {
        matches!(self.swd_session, SwdSession::Connected { .. })
    }

    /// `swd.port`: where the next session starts. Refused while one runs, unless it is there already.
    pub(super) fn set_swd_port(
        &mut self,
        port: SwdPort,
    ) -> Result<(), CommonError<'static, Cause>> {
        if matches!(port, SwdPort::Unknown(_)) {
            return Err(common_error(Denied::Invalid {
                arg: 0,
                reason: Cause::UnknownMode,
            }));
        }
        if port != self.settings.swd_port && self.swd_connected() {
            return Err(common_error(Denied::InUse(match self.swd_session_port {
                SwdPort::Header => Holder::HeaderSwd,
                _ => Holder::Swd,
            })));
        }
        self.settings.swd_port = port;
        Ok(())
    }

    /// A debugger's `DAP_Connect` at `asked_hz`, under the firmware's rules: the lines of `swd.port` need VIO and
    /// nothing else on them; on the plug the CC is driven unless another function has it; the clock is capped to what
    /// the lines carry. A session that still ran ends first.
    ///
    /// # Errors
    ///
    /// `NoPower` with `Cause::Vio`, `Refused` without the I/O expander (plug), `InUse` with the holder of the lines.
    pub fn swd_connect(&mut self, asked_hz: u32) -> Result<(), CommonError<'static, Cause>> {
        if self.swd_connected() {
            self.swd_disconnect();
        }
        let port = self.settings.swd_port;
        self.swd_session_port = port;
        let (target, orientation) = if port == SwdPort::Header {
            self.swd_take_header()?;
            (Target::Header, Orientation::Normal)
        } else {
            self.swd_take_plug()?;
            // the scenes' cables are in the normal way, and the target's SWCLK pull-down says so
            let orientation = match self.orientation {
                Orientation::Swapped => Orientation::Swapped,
                Orientation::Auto | Orientation::Normal => Orientation::Normal,
            };
            (Target::Plug, orientation)
        };
        self.swd_session = SwdSession::Connected {
            clock: Hertz::base(turn::swclk_hz(port, asked_hz, self.vio_mv).get()),
            orientation,
        };
        self.swd_silence = Some(HostSilence {
            silence: Silence::new(target, self.gives_plug_vbus()),
            since_us: 0,
        });
        Ok(())
    }

    fn swd_take_header(&mut self) -> Result<(), CommonError<'static, Cause>> {
        if self.line_mv() == 0 {
            return Err(super::server::no_vio());
        }
        let before = header::function(&self.claims);
        header::take(&mut self.claims, Holder::HeaderSwd)
            .map_err(|by| common_error(Denied::InUse(by)))?;
        self.header_bus_follows(Some(before));
        Ok(())
    }

    fn swd_take_plug(&mut self) -> Result<(), CommonError<'static, Cause>> {
        self.check_sbu_supplies()?;
        self.take_sbu(SbuFunction::Swd)?;
        if let Err(e) = self.check_sbu_path() {
            self.swd_disconnect();
            return Err(e);
        }
        if self.claims_now().claim(Holder::SwdCc).is_ok() {
            let _held = self.claims.claim(Holder::SwdCc);
        }
        Ok(())
    }

    /// `DAP_Disconnect`: the lines go Hi-Z and the plug CC is free; H1 / H2 go back to `uart[1]`.
    pub fn swd_disconnect(&mut self) {
        self.swd_session = SwdSession::Idle;
        self.swd_silence = None;
        self.claims.release(Holder::HeaderSwdReset);
        if header::function(&self.claims) == HeaderFunction::Swd
            && header::give_back(&mut self.claims)
        {
            self.header_bus_follows(Some(HeaderFunction::Swd));
        }
        if self.sbu_function == SbuFunction::Swd {
            self.sbu_function = SbuFunction::Off;
        }
        self.claims.release(Holder::SwdCc);
        self.follow_sbu();
    }

    /// The debugger's first use of the target's reset (`DAP_SWJ_Pins`, `DAP_ResetTarget`): the session takes H3 on the
    /// header and keeps it. `false` where there is no reset line: on the plug, or while another function has H3.
    pub fn swd_take_reset(&mut self) -> bool {
        self.swd_connected()
            && self.swd_session_port == SwdPort::Header
            && self.claims.claim(Holder::HeaderSwdReset).is_ok()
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
        if self.swd_session_port == SwdPort::Header {
            return self.swd_connected() && self.line_mv() != 0;
        }
        self.sbu_function == SbuFunction::Swd && self.follow_sbu() == Status::Ready
    }
}
