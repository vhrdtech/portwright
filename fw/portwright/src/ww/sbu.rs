//! `sbu`: owner of the plug SBU lines, V_SBU, pull-ups, release (`Sbu`, API-14).

use super::{Context, ServerState};
use crate::{pins, sbu_uart, swd};
use cnt::cnt;
use defmt::info;
use portwright_api::Cause;
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Sbu at sbu

    pub(super) fn get_sbu_function(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::SbuFunction, CommonError<'_, Cause>> {
        Value(pins::sbu_function())
    }

    // Every function on SBU stops first (`uart[0]`, the SWD host), then the lines go Hi-Z and nobody holds them.
    pub(super) async fn sbu_release(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<()> {
        info!("sbu release");
        cnt!(sbu_release_calls: u32);
        sbu_uart::stop().await;
        swd::release().await;
        pins::release_sbu();
        Ready(())
    }

    // the SBU level is VIO (notes_b153b.md N13), not set by this firmware yet (FW-81, FW-97)
    pub(super) fn get_sbu_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, CommonError<'_, Cause>> {
        GetError(CommonError::Unsupported)
    }

    // the pull-ups' enable is on the expander (FW-96, FW-97), whose reset state keeps them off
    pub(super) fn set_sbu_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _value: bool,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        SetError(CommonError::Unsupported)
    }

    pub(super) fn get_sbu_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<bool, wire_weaver::CommonError<'_, Cause>> {
        Value(false)
    }

    // U901, which puts the plug SBU lines on hub port 4, is switched by the expander (FW-96, FW-97)
    pub(super) fn sbu_route_usb(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _enabled: bool,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Ready(Err(CommonError::Unsupported))
    }
}
