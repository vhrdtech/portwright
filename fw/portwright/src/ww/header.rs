//! `header`: J701 VBUS_SW switch and the relay (`Header`, API-11), who has H1 / H2 (API-16).

use super::{Context, ServerState};
use crate::power::{self, Which};
use portwright_api::Cause;
use portwright_api::{PinMode, PowerError};
use portwright_board::header;
use portwright_board::pins::{Change, Holder};
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Header at header

    pub(super) fn get_header_vbus_sw(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusState, CommonError<'_, Cause>> {
        Value(power::state(Which::Header))
    }

    pub(super) async fn set_header_vbus_sw_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::VbusMode,
    ) -> SetResult<wire_weaver::Error<'_, PowerError, Cause>> {
        // the guard refuses without a reading
        let _ = super::meter::readings().await;
        match power::set_header_mode(value) {
            Ok(()) => {
                crate::ww::OBSERVE.mark_changed_header_vbus_sw_mode();
                crate::ww::OBSERVE.mark_changed_header_vbus_sw();
                Set
            }
            Err(e) => SetError(super::plug::power_refused(e)),
        }
    }

    pub(super) async fn get_header_vbus_sw_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusMode, wire_weaver::Error<'_, PowerError, Cause>> {
        Value(power::mode(Which::Header))
    }

    pub(super) fn set_header_relay(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: bool,
    ) -> SetResult<CommonError<'_, Cause>> {
        if let Err(e) = power::set_relay(value) {
            return SetError(super::plug::expander_down(e));
        }
        crate::ww::OBSERVE.mark_changed_header_relay();
        Set
    }

    pub(super) fn get_header_relay(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<bool, CommonError<'_, Cause>> {
        Value(power::relay())
    }

    pub(super) fn get_header_io_function(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::HeaderFunction, CommonError<'_, Cause>> {
        Value(crate::pins::header_function())
    }

    // `i2c[1]` or an SWD session here ends, or the GPIO bank's H1 / H2 go analog, and `uart[1]` starts again with its
    // last line setting.
    pub(super) async fn header_release_io(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<()> {
        cnt::cnt!(header_release_io_calls: u32);
        crate::i2c::release(portwright_board::i2c::Bus::Header).await;
        crate::swd::release(portwright_api::SwdPort::Header).await;
        if crate::pins::holds(Holder::HeaderGpioH1H2) {
            let analog = Change::Mode {
                mode: PinMode::Analog,
                level: None,
            };
            for p in [header::H1, header::H2] {
                if crate::pins::set_held(p, analog, Holder::HeaderGpioH1H2).is_err() {
                    cnt::cnt!(header_release_gpio_refused: u32, warn);
                }
            }
        }
        Ready(())
    }
}
