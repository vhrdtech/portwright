//! `plug`: plug VBUS, data switch, orientation, CC (`Plug`, API-11), and the PD source `plug.pd` (API-30, `src/pd.rs`).

use super::ServerState;
use crate::power::{self, CycleMethod, Which};
use crate::{pd, swd};
use defmt::info;
use portwright_api::{DataPath, PowerError};
use portwright_board::pd::OfferError;
use portwright_board::power::{CycleError, ModeError, Timed};
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Plug at plug

    pub(super) fn get_plug_vbus(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusState, CommonError<'_>> {
        Value(power::state(Which::Plug))
    }

    pub(super) fn set_plug_vbus_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::VbusMode,
    ) -> SetResult<CommonError<'_>> {
        if pd::holds_vbus() {
            return SetError(PD_HOLDS_VBUS);
        }
        let res = power::set_mode(Which::Plug, value);
        // a refused write changes nothing; a write that went through may have re-armed a tripped switch
        if res.is_ok() {
            self.mark_changed_plug_vbus_mode();
            self.mark_changed_plug_vbus();
        }
        match res {
            Ok(()) => Set,
            Err(e) => SetError(mode_error(e)),
        }
    }

    pub(super) fn get_plug_vbus_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusMode, CommonError<'_>> {
        Value(power::mode(Which::Plug))
    }

    // deferred (`method_model` in mod.rs): answered by server_task with the result from power::take_cycle_done
    pub(super) async fn plug_vbus_cycle(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        off: ww_si::Second,
        release_sbu: bool,
        after: Option<ww_si::Second>,
    ) -> RpcResult<Result<portwright_api::VbusState, wire_weaver::Error<'_, PowerError>>> {
        if pd::holds_vbus() {
            return Ready(Err(wire_weaver::Error::Common(PD_HOLDS_VBUS)));
        }
        let started = match Timed::cycle(&off, after.as_ref()) {
            Ok(t) => {
                power::start_timed(CycleMethod::VbusCycle, t, release_sbu, cx.reply_to()).await
            }
            Err(e) => Err(e),
        };
        match started {
            Ok(()) => Deferred,
            Err(e) => Ready(Err(wire_weaver::Error::Common(cycle_error(
                e,
                CYCLE_OFF_RANGE,
            )))),
        }
    }

    // deferred like plug_vbus_cycle
    pub(super) async fn plug_vbus_pulse(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        off: ww_si::Second,
        after: Option<ww_si::Second>,
    ) -> RpcResult<Result<portwright_api::VbusPulse, wire_weaver::Error<'_, PowerError>>> {
        if pd::holds_vbus() {
            return Ready(Err(wire_weaver::Error::Common(PD_HOLDS_VBUS)));
        }
        let started = match Timed::pulse(&off, after.as_ref()) {
            Ok(t) => power::start_timed(CycleMethod::VbusPulse, t, false, cx.reply_to()).await,
            Err(e) => Err(e),
        };
        match started {
            Ok(()) => Deferred,
            Err(e) => Ready(Err(wire_weaver::Error::Common(cycle_error(
                e,
                PULSE_OFF_RANGE,
            )))),
        }
    }

    // deferred like plug_vbus_cycle: answered by server_task with the result from power::take_cycle_done
    pub(super) async fn plug_usb_cycle(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        off: ww_si::Second,
        with_vbus: bool,
    ) -> RpcResult<Result<portwright_api::VbusState, wire_weaver::Error<'_, PowerError>>> {
        if with_vbus && pd::holds_vbus() {
            return Ready(Err(wire_weaver::Error::Common(PD_HOLDS_VBUS)));
        }
        match power::start_usb_cycle(&off, with_vbus, cx.reply_to()).await {
            Ok(()) => {
                self.mark_changed_plug_data();
                if with_vbus {
                    self.mark_changed_plug_vbus();
                }
                Deferred
            }
            Err(e) => Ready(Err(wire_weaver::Error::Common(cycle_error(
                e,
                CYCLE_OFF_RANGE,
            )))),
        }
    }

    pub(super) fn set_plug_data(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: DataPath,
    ) -> SetResult<CommonError<'_>> {
        power::set_data(value);
        self.mark_changed_plug_data();
        Set
    }

    pub(super) fn get_plug_data(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<DataPath, CommonError<'_>> {
        Value(power::data())
    }

    pub(super) fn set_plug_orientation(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        orientation: portwright_api::Orientation,
    ) -> SetResult<CommonError<'_>> {
        // only SWD uses it so far (FW-15): from its next DAP_Connect, not for a session already connected
        info!("plug orientation set");
        swd::set_orientation(orientation);
        self.mark_changed_plug_orientation();
        Set
    }

    pub(super) fn get_plug_orientation(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::Orientation, CommonError<'_>> {
        Value(swd::orientation())
    }

    pub(super) fn get_plug_cc(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::CcState, CommonError<'_>> {
        Unimplemented.into()
    }
}

/// `plug.vbus_mode` and `vbus_cycle` while the PD source runs.
const PD_HOLDS_VBUS: CommonError<'static> = CommonError::Refused {
    reason: MaxLen::new_unchecked("the PD source drives plug VBUS (plug.pd)"),
};

impl ServerState {
    // portwright_api::PlugPd at plug.pd

    pub(super) fn set_plug_pd_source(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::PdSource,
    ) -> SetResult<CommonError<'_>> {
        match pd::set(&value) {
            Ok(()) => Set,
            Err(pd::SetError::InUse(holder)) => SetError(CommonError::InUse {
                by: MaxLen::new_unchecked(holder.name()),
            }),
            Err(pd::SetError::Invalid(e)) => SetError(CommonError::InvalidArgument {
                arg: ww_si::Index::new(0),
                reason: MaxLen::new_unchecked(match e {
                    OfferError::Current => "max_current: 100 mA..=3 A",
                    OfferError::SenderResponse => "sender_response: 24 ms..=1 s",
                    OfferError::Unknown => "unknown source setting",
                }),
            }),
        }
    }

    pub(super) fn get_plug_pd_source(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::PdSource, CommonError<'_>> {
        Value(pd::setting())
    }

    pub(super) fn get_plug_pd_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::PdState, CommonError<'_>> {
        Value(pd::phase().to_api())
    }

    pub(super) fn plug_pd_messages(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<()> {
        Ready(())
    }

    pub(super) fn close_plug_pd_messages(&mut self, _cx: &mut Context<'_, impl EventOut>) {}

    pub(super) fn stream_plug_pd_messages(&mut self) -> &mut ww_stream::tx::Counted {
        &mut self.pd_messages
    }

    /// Sends the records the PD task logged, a few per turn; with no host they count as lost, so a host that opens
    /// the stream later sees how many it missed.
    pub(super) async fn pd_pump(&mut self, server: &mut super::UsbServer) {
        let mut budget = PD_RECORDS_PER_TURN;
        while let Some((record, lost)) = pd::take_record() {
            if lost > 0 {
                self.pd_messages.lost(u64::from(lost));
            }
            let item = record.to_api();
            let t = item.time;
            let mut out = server.sink();
            if super::server_impl::stream_data_ser()
                .plug()
                .pd()
                .messages_send(&mut self.pd_messages, &item, 1, Some(t), &mut out)
                .await
                .is_err()
            {
                cnt::cnt!(pd_send_errors: u32);
            }
            budget -= 1;
            if budget == 0 {
                // more may be waiting: come back after the requests had their turn
                crate::ww::OBSERVE.wake();
                break;
            }
        }
    }
}

/// Records of `plug.pd.messages` sent per turn of the server task.
const PD_RECORDS_PER_TURN: usize = 8;

/// A refused mode write (`plug.vbus_mode`, `header.vbus_sw_mode`) as the property's error.
pub(super) fn mode_error(e: ModeError) -> CommonError<'static> {
    match e {
        ModeError::Invalid => CommonError::InvalidArgument {
            arg: ww_si::Index::new(0),
            reason: MaxLen::new_unchecked("limits must be positive mV / mA / mW, known mode"),
        },
        ModeError::OverVoltage { .. } => CommonError::Refused {
            reason: MaxLen::new_unchecked("VBUS is over max_voltage"),
        },
        ModeError::NoMeasurement => CommonError::Refused {
            reason: MaxLen::new_unchecked("no VBUS measurement yet"),
        },
        ModeError::CurrentNotMeasured => CommonError::InvalidArgument {
            arg: ww_si::Index::new(0),
            reason: MaxLen::new_unchecked("Auto: this switch's current isn't measured"),
        },
    }
}

/// The off times `plug.vbus_cycle` and `plug.usb_cycle` take, for [`cycle_error`].
const CYCLE_OFF_RANGE: &str = "off: 0..=60 s";
/// The off times `plug.vbus_pulse` takes, for [`cycle_error`].
const PULSE_OFF_RANGE: &str = "off: 10 us..=1 s";

/// A cycle that didn't start (`plug.vbus_cycle`, `plug.usb_cycle`, `plug.vbus_pulse`) as the method's error;
/// `off_range` names the off times the method takes. The reason names the argument; the index is the off time's.
fn cycle_error(e: CycleError, off_range: &'static str) -> CommonError<'static> {
    match e {
        CycleError::WrongState => CommonError::WrongState {
            reason: MaxLen::new_unchecked("vbus_mode is ForceOff"),
        },
        CycleError::Busy => CommonError::Refused {
            reason: MaxLen::new_unchecked("a cycle is running"),
        },
        CycleError::Invalid => CommonError::InvalidArgument {
            arg: ww_si::Index::new(0),
            reason: MaxLen::new_unchecked(off_range),
        },
        CycleError::InvalidAfter => CommonError::InvalidArgument {
            arg: ww_si::Index::new(0),
            reason: MaxLen::new_unchecked("after: 0..=60 s"),
        },
    }
}

/// The answer of a deferred `plug.vbus_pulse`: the state and the edges as TIM2 saw them.
pub(super) fn pulse_result(
    done: &power::CycleDone,
) -> Result<portwright_api::VbusPulse, wire_weaver::Error<'static, PowerError>> {
    cycle_result(done.result).map(|state| portwright_api::VbusPulse {
        state,
        off: portwright_board::power::second_us(done.off_us),
        late: portwright_board::power::second_us(done.late_us),
    })
}

/// The answer of a deferred `plug.vbus_cycle` or `plug.usb_cycle`.
pub(super) fn cycle_result(
    result: Result<portwright_api::VbusState, ModeError>,
) -> Result<portwright_api::VbusState, wire_weaver::Error<'static, PowerError>> {
    result.map_err(|e| match e {
        ModeError::OverVoltage { measured_mv } => PowerError::OverVoltage {
            measured: portwright_board::power::volt(measured_mv),
        }
        .into(),
        e => wire_weaver::Error::Common(mode_error(e)),
    })
}
