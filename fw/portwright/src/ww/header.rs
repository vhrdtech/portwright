//! `header`: J101 VBUS_SW switch and the relay (`Header`, API-11).

use super::ServerState;
use crate::power::{self, Which};
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Header at header

    pub(super) fn get_header_vbus_sw(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusState, CommonError<'_>> {
        Value(power::state(Which::Header))
    }

    pub(super) fn set_header_vbus_sw_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::VbusMode,
    ) -> SetResult<CommonError<'_>> {
        match power::set_mode(Which::Header, value) {
            Ok(()) => {
                self.mark_changed_header_vbus_sw_mode();
                self.mark_changed_header_vbus_sw();
                Set
            }
            Err(e) => SetError(super::plug::mode_error(e)),
        }
    }

    pub(super) fn get_header_vbus_sw_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusMode, CommonError<'_>> {
        Value(power::mode(Which::Header))
    }

    pub(super) fn set_header_relay(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: bool,
    ) -> SetResult<CommonError<'_>> {
        power::set_relay(value);
        self.mark_changed_header_relay();
        Set
    }

    pub(super) fn get_header_relay(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<bool, CommonError<'_>> {
        Value(power::relay())
    }

    pub(super) fn get_header_io_function(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::HeaderFunction, CommonError<'_>> {
        Value(crate::pins::header_function())
    }

    // `i2c[1]` ends and `uart[1]` starts again with its last line setting.
    pub(super) async fn header_release_io(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<()> {
        cnt::cnt!(header_release_io_calls: u32);
        crate::i2c::release(portwright_board::i2c::Bus::Header).await;
        Ready(())
    }
}
