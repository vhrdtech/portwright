//! `vio`: the signal level of the plug SBU lines and the header lines H1..H3 (`Vio`, FW-81).
//!
//! The DAC drive (PA4, the op-amp follower, the charge pump on PA6 and `VIO_DISCH`) is not in this firmware yet
//! (FW-81): VIO_SP and CP_PWM stay at their pull-downs, so VIO is not up, and every `vio` property answers
//! `Unsupported`.

use super::{Context, ServerState};
use portwright_api::Cause;
use portwright_api::{VioError, VioRange};
use wire_weaver::prelude::*;

// TODO(FW-81): `portwright_board::vio::Supply::Dac` once the firmware drives the DAC.
impl ServerState {
    // portwright_api::Vio at vio

    pub(super) fn set_vio_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _value: ww_si::Volt,
    ) -> SetResult<wire_weaver::Error<'_, VioError, Cause>> {
        SetError(wire_weaver::Error::Common(CommonError::Unsupported))
    }

    pub(super) fn get_vio_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, wire_weaver::Error<'_, VioError, Cause>> {
        GetError(wire_weaver::Error::Common(CommonError::Unsupported))
    }

    pub(super) fn get_vio_range(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<VioRange, CommonError<'_, Cause>> {
        GetError(CommonError::Unsupported)
    }
}
