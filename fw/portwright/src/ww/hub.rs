//! `hub`: hub state and recovery (`Hub`, API-17).

use super::{Context, ServerState};
use portwright_api::Cause;
use wire_weaver::prelude::*;

impl ServerState {
    // portwright_api::Hub at hub

    pub(super) fn get_hub_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::HubState, CommonError<'_, Cause>> {
        Value(crate::hub::state())
    }

    pub(super) fn hub_recover(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<()> {
        crate::hub::request_host_recovery();
        Ready(())
    }
}
