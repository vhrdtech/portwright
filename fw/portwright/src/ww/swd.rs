//! `swd`: SWD-host mode and CMSIS-DAP session (`Swd`, API-17).

use super::{Context, ServerState};
use crate::swd;
use cnt::cnt;
use defmt::{info, warn};
use portwright_api::Cause;
use portwright_api::SwdMode;
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Swd at swd

    pub(super) fn set_swd_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        mode: SwdMode,
    ) -> SetResult<CommonError<'_, Cause>> {
        // a mode from a newer host: refuse it, keep the current one
        if let SwdMode::Unknown(n) = mode {
            warn!("swd mode {} unknown, refused", n);
            cnt!(swd_mode_unknown: u32);
            return SetError(CommonError::InvalidArgument {
                arg: ww_si::Index::new(0),
                reason: Detail::Typed(Cause::UnknownMode),
            });
        }
        info!("swd mode set");
        swd::set_mode(mode);
        Set
    }

    pub(super) fn get_swd_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<SwdMode, CommonError<'_, Cause>> {
        Value(swd::mode())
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
