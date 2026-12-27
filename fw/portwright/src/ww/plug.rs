//! `plug`: plug VBUS, data switch, orientation, CC (`Plug`, API-11), and the PD source `plug.pd` (API-30, `src/pd.rs`).

use super::{Context, ServerState};
use crate::expander::ExpanderDown;
use crate::power::{self, CycleMethod, PowerRefused, UsbCycleRefused, Which};
use crate::{pd, swd, ucpd};
use defmt::info;
use portwright_api::Cause;
use portwright_api::{DataPath, PdCaps, PdCapsError, PdSourceError, PowerError};
use portwright_board::pd::session::Report;
use portwright_board::pins::Denied;
use portwright_board::power::{
    CYCLE_OFF_RANGE_US, PULSE_OFF_RANGE_US, Refusal, Timed, cycle_error,
};
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Plug at plug

    pub(super) fn get_plug_vbus(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusState, CommonError<'_, Cause>> {
        Value(power::state(Which::Plug))
    }

    pub(super) async fn set_plug_vbus_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::VbusMode,
    ) -> SetResult<wire_weaver::Error<'_, PowerError, Cause>> {
        // the guard refuses without a reading
        let _ = super::meter::readings().await;
        match power::write_plug_mode(value) {
            Ok(()) => Set,
            Err(e) => SetError(refusal(e.into())),
        }
    }

    pub(super) async fn get_plug_vbus_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusMode, wire_weaver::Error<'_, PowerError, Cause>> {
        Value(power::mode(Which::Plug))
    }

    pub(super) fn set_plug_vbus_off_after(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: Option<ww_si::Millis<u32>>,
    ) -> SetResult<wire_weaver::Error<'_, PowerError, Cause>> {
        match power::set_plug_off_after(value) {
            Ok(()) => Set,
            Err(e) => SetError(e.into()),
        }
    }

    pub(super) fn get_plug_vbus_off_after(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<Option<ww_si::Millis<u32>>, wire_weaver::Error<'_, PowerError, Cause>> {
        Value(power::plug_off_after())
    }

    // deferred (`method_model` in mod.rs): answered by server_task with the result from power::take_cycle_done
    pub(super) async fn plug_vbus_cycle(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        off: ww_si::Second,
        release_sbu: bool,
        after: Option<ww_si::Second>,
    ) -> RpcResult<Result<portwright_api::VbusState, wire_weaver::Error<'_, PowerError, Cause>>>
    {
        if pd::holds_vbus() {
            return Ready(Err(PowerError::PdHoldsVbus.into()));
        }
        let started = match Timed::cycle(&off, after.as_ref()) {
            Ok(t) => {
                power::start_timed(CycleMethod::VbusCycle, t, release_sbu, cx.reply_to()).await
            }
            Err(e) => Err(e),
        };
        match started {
            Ok(()) => Deferred,
            Err(e) => Ready(Err(refusal(cycle_error(e, CYCLE_OFF_RANGE_US)))),
        }
    }

    // deferred like plug_vbus_cycle
    pub(super) async fn plug_vbus_pulse(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        off: ww_si::Second,
        after: Option<ww_si::Second>,
    ) -> RpcResult<Result<portwright_api::VbusPulse, wire_weaver::Error<'_, PowerError, Cause>>>
    {
        if pd::holds_vbus() {
            return Ready(Err(PowerError::PdHoldsVbus.into()));
        }
        let started = match Timed::pulse(&off, after.as_ref()) {
            Ok(t) => power::start_timed(CycleMethod::VbusPulse, t, false, cx.reply_to()).await,
            Err(e) => Err(e),
        };
        match started {
            Ok(()) => Deferred,
            Err(e) => Ready(Err(refusal(cycle_error(e, PULSE_OFF_RANGE_US)))),
        }
    }

    // deferred like plug_vbus_cycle: answered by server_task with the result from power::take_cycle_done
    pub(super) async fn plug_usb_cycle(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        off: ww_si::Second,
        with_vbus: bool,
    ) -> RpcResult<Result<portwright_api::VbusState, wire_weaver::Error<'_, PowerError, Cause>>>
    {
        if with_vbus && pd::holds_vbus() {
            return Ready(Err(PowerError::PdHoldsVbus.into()));
        }
        match power::start_usb_cycle(&off, with_vbus, cx.reply_to()).await {
            Ok(()) => {
                crate::ww::OBSERVE.mark_changed_plug_data();
                if with_vbus {
                    crate::ww::OBSERVE.mark_changed_plug_vbus();
                }
                Deferred
            }
            Err(UsbCycleRefused::Cycle(e)) => {
                Ready(Err(refusal(cycle_error(e, CYCLE_OFF_RANGE_US))))
            }
            Err(UsbCycleRefused::Expander) => Ready(Err(power_refused(PowerRefused::Expander))),
        }
    }

    pub(super) fn set_plug_data(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: DataPath,
    ) -> SetResult<CommonError<'_, Cause>> {
        match power::set_data(value) {
            Ok(()) => Set,
            Err(e) => SetError(expander_down(e)),
        }
    }

    pub(super) fn get_plug_data(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<DataPath, CommonError<'_, Cause>> {
        Value(power::data())
    }

    pub(super) fn set_plug_orientation(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        orientation: portwright_api::Orientation,
    ) -> SetResult<CommonError<'_, Cause>> {
        // only SWD uses it so far (FW-15): from its next DAP_Connect, not for a session already connected
        info!("plug orientation set");
        swd::set_orientation(orientation);
        crate::ww::OBSERVE.mark_changed_plug_orientation();
        Set
    }

    pub(super) fn get_plug_orientation(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::Orientation, CommonError<'_, Cause>> {
        Value(swd::orientation())
    }

    pub(super) fn get_plug_cc(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::CcState, CommonError<'_, Cause>> {
        Value(ucpd::plug_cc())
    }
}

impl ServerState {
    // portwright_api::PlugPd at plug.pd

    pub(super) async fn set_plug_pd_source(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::PdSource,
    ) -> SetResult<wire_weaver::Error<'_, PdSourceError, Cause>> {
        let _ = super::meter::readings().await;
        match pd::set(&value) {
            Ok(()) => Set,
            Err(pd::SetError::InUse(by)) => SetError(match by.named() {
                Some(by) => PdSourceError::InUse { by }.into(),
                None => wire_weaver::Error::Common(super::common_error(Denied::InUse(by))),
            }),
            Err(pd::SetError::PdSink) => SetError(PdSourceError::PdSink.into()),
            Err(pd::SetError::Invalid(e)) => SetError(PdSourceError::from(e).into()),
            Err(pd::SetError::Unsafe(e)) => SetError(PdSourceError::from(e).into()),
            Err(pd::SetError::NoMeasurement) => SetError(PdSourceError::NoMeasurement.into()),
            Err(pd::SetError::Unsupported) => {
                SetError(wire_weaver::Error::Common(CommonError::Unsupported))
            }
        }
    }

    pub(super) async fn get_plug_pd_source(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::PdSource, wire_weaver::Error<'_, PdSourceError, Cause>> {
        Value(pd::setting())
    }

    // deferred: answered by server_task with the result from pd::caps::take_done
    pub(super) fn plug_pd_caps(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        wait: ww_si::Second,
    ) -> RpcResult<Result<PdCaps<'_>, wire_weaver::Error<'_, PdCapsError, Cause>>> {
        match pd::caps::start(&wait, cx.reply_to()) {
            Ok(()) => Deferred,
            Err(e) => Ready(Err(e.into())),
        }
    }

    pub(super) fn get_plug_pd_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::PdState, CommonError<'_, Cause>> {
        Value(pd::phase().to_api())
    }
}

/// The answer of a deferred `plug.pd.caps`.
pub(super) fn caps_result(
    report: &Report,
) -> Result<PdCaps<'_>, wire_weaver::Error<'static, PdCapsError, Cause>> {
    Ok(PdCaps {
        rp: report.rp,
        vbus: report.vbus(),
        revision: report.revision,
        objects: MaxLen::new_unchecked(RefVec::Slice {
            slice: report.objects(),
        }),
        end: report.end()?,
    })
}

/// The answer of a deferred `plug.vbus_pulse`: the state and the edges as TIM2 saw them.
pub(super) fn pulse_result(
    done: &power::CycleDone,
) -> Result<portwright_api::VbusPulse, wire_weaver::Error<'static, PowerError, Cause>> {
    cycle_result(done.result).map(|state| portwright_api::VbusPulse {
        state,
        off: portwright_board::power::second_us(done.off_us),
        late: portwright_board::power::second_us(done.late_us),
    })
}

/// The answer of a deferred `plug.vbus_cycle` or `plug.usb_cycle`.
pub(super) fn cycle_result(
    result: Result<portwright_api::VbusState, PowerRefused>,
) -> Result<portwright_api::VbusState, wire_weaver::Error<'static, PowerError, Cause>> {
    result.map_err(power_refused)
}

/// The error of a refused mode or a failed cycle.
pub(super) fn power_refused(e: PowerRefused) -> wire_weaver::Error<'static, PowerError, Cause> {
    match e {
        PowerRefused::Mode(e) => refusal(e.into()),
        PowerRefused::Expander => wire_weaver::Error::Common(expander_down(ExpanderDown)),
    }
}

/// The API's error for what the board logic refused.
pub(super) fn refusal(e: Refusal) -> wire_weaver::Error<'static, PowerError, Cause> {
    match e {
        Refusal::Power(e) => e.into(),
        Refusal::Refused(cause) => wire_weaver::Error::Common(CommonError::Refused {
            reason: Detail::Typed(cause),
        }),
    }
}

/// The error of everything on the I/O expander while it does not answer.
pub(crate) fn expander_down(ExpanderDown: ExpanderDown) -> CommonError<'static, Cause> {
    CommonError::Refused {
        reason: Detail::Typed(Cause::ExpanderBus),
    }
}
