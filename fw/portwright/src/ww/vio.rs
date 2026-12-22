//! `vio`: the signal level of the plug SBU lines and the header lines H1..H3 (`Vio`, FW-81).
//!
//! `src/vio.rs` drives it. VIO is off after a start, which reads 0 V, unless the setting `vio_at_boot` gives a level;
//! writing 0 V switches it off again. A write returns at once. Until VIO is at the new level a read answers `Busy`;
//! when it does not get there or leaves it, VIO goes off and a read answers `NoPower` (or `Refused` for the I/O
//! expander) until the next write. `detect` finds the target's level (`src/target.rs`, FW-109).

use super::plug::expander_down;
use super::{Context, ServerState};
use crate::{target, vio};
use portwright_api::Cause;
use portwright_api::{TargetLevel, VioError, VioRange};
use portwright_board::power::volt;
use portwright_board::vio::Supply;
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Vio at vio

    pub(super) fn set_vio_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Volt,
    ) -> SetResult<wire_weaver::Error<'_, VioError, Cause>> {
        let level_mv = match Supply::Dac.request(&value) {
            Ok(level_mv) => level_mv,
            Err(e) => return SetError(e.into()),
        };
        match vio::set(level_mv) {
            Ok(()) => Set,
            Err(down) => SetError(wire_weaver::Error::Common(expander_down(down))),
        }
    }

    pub(super) fn get_vio_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, wire_weaver::Error<'_, VioError, Cause>> {
        match vio::level() {
            Ok(mv) => Value(volt(mv.into())),
            Err(e) => GetError(wire_weaver::Error::Common(e)),
        }
    }

    pub(super) fn get_vio_range(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<VioRange, CommonError<'_, Cause>> {
        Value(Supply::Dac.range())
    }

    pub(super) async fn vio_detect(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<TargetLevel, wire_weaver::Error<'_, VioError, Cause>>> {
        match target::detect().await {
            Ok(found) => Ready(Ok(found.report())),
            Err(e) => Ready(Err(wire_weaver::Error::Common(e))),
        }
    }

    pub(super) fn get_vio_target(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<TargetLevel, CommonError<'_, Cause>> {
        Value(target::last().report())
    }
}
