//! `sbu`: owner of the plug SBU lines, V_SBU, pull-ups, release (`Sbu`, API-14).

use portwright_api::Cause;
use super::ServerState;
use crate::{hub, pins, sbu_uart, swd};
use cnt::cnt;
use defmt::info;
use embassy_stm32::pac;
use embassy_stm32::pac::gpio::vals;
use portwright_api::BoardVariant;
use portwright_board::pins::{Holder, supported};
use wire_weaver::prelude::*;

/// VSBU_SEL, PD3: high sets V_SBU to 3.3 V, low to 1.8 V (hw_b153a.md §8). The SWD host sets it high at boot.
const VSBU_SEL: usize = 3;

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

    pub(super) fn get_sbu_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, CommonError<'_, Cause>> {
        // rev B's SBU level is VIO (notes_b153b.md N13), not set by this firmware yet (FW-81, FW-97)
        if pins::REV != portwright_board::Revision::A {
            return GetError(CommonError::Unsupported);
        }
        let high = pac::GPIOD.odr().read().odr(VSBU_SEL) == vals::Odr::High;
        Value(ww_si::Volt::milli(if high { 3300 } else { 1800 }))
    }

    pub(super) fn set_sbu_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: bool,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        match pins::set_sbu_pullups(value) {
            Ok(()) => Set,
            Err(d) => SetError(super::debug::common_error(d)),
        }
    }

    pub(super) fn get_sbu_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<bool, wire_weaver::CommonError<'_, Cause>> {
        Value(pins::sbu_pullups())
    }

    // Plus only: U901 puts the plug SBU lines on hub port 4.
    pub(super) fn sbu_route_usb(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        enabled: bool,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        if hub::board_variant() != BoardVariant::Plus || !supported(Holder::SbuUsb, pins::REV) {
            return Ready(Err(CommonError::Unsupported));
        }
        Ready(
            pins::route_sbu_usb(enabled).map_err(|by| CommonError::InUse {
                by: Detail::Typed(Cause::Holder(by)),
            }),
        )
    }
}
