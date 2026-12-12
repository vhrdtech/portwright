//! `vio`: the signal level of the plug SBU lines and the header lines H1..H3 (`Vio`, FW-81).
//!
//! Rev A has a fixed 3.3 V: it answers 3.3 V and refuses any other level with `VioError::Fixed`. Rev B's DAC drive
//! (PA4, the op-amp follower, the charge pump on PA6 and `VIO_DISCH`) is not in this firmware yet (FW-81): VIO_SP
//! and CP_PWM stay at their pull-downs, so VIO is not up, and every `vio` property answers `Unsupported`.

use portwright_api::Cause;
use super::ServerState;
use crate::pins;
use cnt::cnt;
use portwright_api::{VioError, VioRange};
use portwright_board::Revision;
use portwright_board::power::volt;
use portwright_board::vio::{FIXED_MV, Supply};
use wire_weaver::prelude::*;

// TODO(FW-81): `Supply::Dac` on rev B once the firmware drives the DAC.
const SUPPLY: Supply = Supply::Fixed;

impl ServerState {
    // portwright_api::Vio at vio

    pub(super) fn set_vio_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Volt,
    ) -> SetResult<wire_weaver::Error<'_, VioError, Cause>> {
        if pins::REV != Revision::A {
            return SetError(wire_weaver::Error::Common(CommonError::Unsupported));
        }
        match SUPPLY.check(&value) {
            Ok(_) => Set,
            Err(e) => {
                cnt!(vio_level_refused: u32);
                SetError(e.into())
            }
        }
    }

    pub(super) fn get_vio_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, wire_weaver::Error<'_, VioError, Cause>> {
        if pins::REV != Revision::A {
            return GetError(wire_weaver::Error::Common(CommonError::Unsupported));
        }
        Value(volt(FIXED_MV.into()))
    }

    pub(super) fn get_vio_range(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<VioRange, CommonError<'_, Cause>> {
        if pins::REV != Revision::A {
            return GetError(CommonError::Unsupported);
        }
        Value(SUPPLY.range())
    }
}
