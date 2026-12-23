//! `swd`: SWD-host mode and CMSIS-DAP session (`Swd`, API-17).

use super::{Context, ServerState};
use crate::swd;
use cnt::cnt;
use defmt::warn;
use portwright_api::Cause;
use portwright_api::{SwdMode, SwdPort};
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Swd at swd

    pub(super) fn set_swd_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        mode: SwdMode,
    ) -> SetResult<CommonError<'_, Cause>> {
        // no SPI reaches both lines through the translators' turn-round
        if mode != SwdMode::BitBang {
            warn!("swd: only the bit-bang mode, refused");
            cnt!(swd_mode_unknown: u32);
            return SetError(CommonError::InvalidArgument {
                arg: ww_si::Index::new(0),
                reason: Detail::Typed(Cause::UnknownMode),
            });
        }
        Set
    }

    pub(super) fn get_swd_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<SwdMode, CommonError<'_, Cause>> {
        Value(SwdMode::BitBang)
    }

    pub(super) async fn set_swd_port(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: SwdPort,
    ) -> SetResult<CommonError<'_, Cause>> {
        if let Err(denied) = swd::set_port(value) {
            cnt!(swd_port_refused: u32);
            return SetError(super::common_error(denied));
        }
        self.user
            .set(super::device::now_ms(), |s| s.swd_port = value);
        match self.persist_settings().await {
            Ok(()) => Set,
            Err(e) => SetError(e),
        }
    }

    pub(super) async fn get_swd_port(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<SwdPort, CommonError<'_, Cause>> {
        Value(swd::port())
    }

    pub(super) fn get_swd_session(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::SwdSession, CommonError<'_, Cause>> {
        Value(match swd::session() {
            None => portwright_api::SwdSession::Idle,
            Some((orientation, clock_hz)) => portwright_api::SwdSession::Connected {
                clock: portwright_api::Hertz::base(clock_hz),
                orientation,
            },
        })
    }
}
