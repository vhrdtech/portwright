//! `sbu`: owner of the plug SBU lines, V_SBU, pull-ups, release (`Sbu`, API-14).

use super::{Context, ServerState};
use crate::{pins, sbu_path, vio};
use cnt::cnt;
use defmt::info;
use portwright_api::Cause;
use portwright_board::power::volt;
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Sbu at sbu

    pub(super) fn get_sbu_function(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::SbuFunction, CommonError<'_, Cause>> {
        Value(pins::sbu_function())
    }

    // Every function on SBU stops, then the lines go Hi-Z and nobody holds them.
    pub(super) async fn sbu_release(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<()> {
        info!("sbu release");
        cnt!(sbu_release_calls: u32);
        sbu_path::release_all().await;
        Ready(())
    }

    // the SBU level is VIO (notes_b153b.md N13), set through `vio.level`
    pub(super) fn get_sbu_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, CommonError<'_, Cause>> {
        match vio::level() {
            Ok(mv) => Value(volt(mv.into())),
            Err(e) => GetError(e),
        }
    }

    pub(super) fn set_sbu_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: bool,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        match sbu_path::set_pull_ups(value) {
            Ok(()) => SetResult::Set,
            Err(e) => SetError(e),
        }
    }

    pub(super) fn get_sbu_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<bool, wire_weaver::CommonError<'_, Cause>> {
        Value(sbu_path::pull_ups())
    }

    pub(super) fn sbu_route_usb(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        enabled: bool,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Ready(sbu_path::route_usb(enabled))
    }
}
