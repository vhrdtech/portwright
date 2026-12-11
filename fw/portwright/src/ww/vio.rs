//! `vio`: the signal level of the plug SBU lines and the header lines H1..H3 (`Vio`, FW-81).
//!
//! Rev A has a fixed 3.3 V. Rev B's DAC drive (PA4, the op-amp follower, the charge pump and `VIO_DISCH`) is not in
//! this firmware yet, so both answer 3.3 V and refuse any other level with `VioError::Fixed`.

use super::ServerState;
use cnt::cnt;
use portwright_api::{VioError, VioRange};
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
    ) -> SetResult<wire_weaver::Error<'_, VioError>> {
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
    ) -> GetResult<ww_si::Volt, wire_weaver::Error<'_, VioError>> {
        Value(volt(FIXED_MV.into()))
    }

    pub(super) fn get_vio_range(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<VioRange, CommonError<'_>> {
        Value(SUPPLY.range())
    }
}
