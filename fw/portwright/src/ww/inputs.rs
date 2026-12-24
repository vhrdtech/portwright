//! `inputs`: button and slide switch (`Inputs`, API-13), as `src/button.rs` reads them.

use super::clients::{Servers, open_answer, owner_or_usb};
use super::{Context, ServerState};
use crate::button;
use cnt::cnt;
use portwright_api::{ButtonAction, Cause};
use portwright_board::shortcut::{Action, UnknownAction};
use wire_weaver::prelude::*;

/// Events of `inputs.events` sent per turn of the server task.
const INPUT_EVENTS_PER_TURN: usize = portwright_board::button::EDGES_MAX;

impl ServerState {
    // portwright_api::Inputs at inputs

    pub(super) fn get_inputs_button(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::ButtonState, CommonError<'_, Cause>> {
        match button::button() {
            Some(state) => Value(state),
            // no reading yet, or a voltage that fits no state
            None => GetError(CommonError::Timeout),
        }
    }

    pub(super) fn get_inputs_switch(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::SwitchPosition, CommonError<'_, Cause>> {
        match button::switch() {
            Some(position) => Value(position),
            // as the button, and while the button is held since boot
            None => GetError(CommonError::Timeout),
        }
    }

    pub(super) fn inputs_events(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        open_answer(self.owners.inputs_events.allows(self.active))
    }

    pub(super) fn close_inputs_events(&mut self, _cx: &mut Context<'_, impl EventOut>) {}

    pub(super) fn stream_inputs_events(&mut self) -> &mut ww_stream::tx::Counted {
        if self.owners.inputs_events.allows(self.active) {
            &mut self.inputs_events
        } else {
            &mut self.unopened
        }
    }

    /// Sends the edges waiting to the client that has `inputs.events` open; with none they count as lost.
    pub(super) async fn inputs_pump(&mut self, servers: &mut Servers) {
        for _ in 0..INPUT_EVENTS_PER_TURN {
            let Some((edge, lost)) = button::take_edge() else {
                return;
            };
            if lost > 0 {
                self.inputs_events.lost(u64::from(lost));
            }
            let Some(head) = self.inputs_events.head(1, Some(edge.time())) else {
                continue;
            };
            let client = owner_or_usb(&self.owners.inputs_events);
            let stream = super::server_impl::stream_data_ser().inputs();
            let event = edge.to_api();
            let mut ser = |buf: &mut [u8]| Ok(stream.events(&head, &event, buf)?.len());
            let item = Some((&mut self.inputs_events, &head));
            if servers.send_event(client, item, &mut ser).await.is_err() {
                cnt!(input_send_errors: u32);
            }
        }
        // more may wait: go on in the next turn
        crate::ww::OBSERVE.wake();
    }

    pub(super) fn set_inputs_button_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ButtonAction,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        match Action::from_api(value) {
            Ok(action) => {
                button::set_action(action);
                Set
            }
            Err(e) => SetError(unknown_action(e)),
        }
    }

    pub(super) fn get_inputs_button_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ButtonAction, wire_weaver::CommonError<'_, Cause>> {
        Value(button::action().map_or(ButtonAction::Off, Action::to_api))
    }
}

/// The answer to an action of a newer host.
pub(super) fn unknown_action(UnknownAction: UnknownAction) -> CommonError<'static, Cause> {
    CommonError::InvalidArgument {
        arg: ww_si::Index::new(0),
        reason: Detail::text("unknown button action"),
    }
}
