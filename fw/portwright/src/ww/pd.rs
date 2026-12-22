//! `pd_log` (FW-58): the PD log of both ports, sent from the ring `src/pd.rs` fills.

use wire_weaver::prelude::*;

use super::clients::{Servers, open_answer, owner_or_usb};
use super::{Context, ServerState};
use crate::pd;
use portwright_api::Cause;

/// Records of `pd_log` sent per turn of the server task.
const PD_RECORDS_PER_TURN: usize = 8;

impl ServerState {
    pub(super) fn pd_log(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        open_answer(self.owners.pd_log.allows(self.active))
    }

    pub(super) fn close_pd_log(&mut self, _cx: &mut Context<'_, impl EventOut>) {}

    pub(super) fn stream_pd_log(&mut self) -> &mut ww_stream::tx::Counted {
        if self.owners.pd_log.allows(self.active) {
            &mut self.pd_log
        } else {
            &mut self.unopened
        }
    }

    /// Sends the records the PD ports logged, a few per turn; with no host they count as lost, so a host that opens
    /// the stream later sees how many it missed.
    pub(super) async fn pd_pump(&mut self, servers: &mut Servers) {
        let mut budget = PD_RECORDS_PER_TURN;
        while let Some((record, lost)) = pd::take_record() {
            if lost > 0 {
                self.pd_log.lost(u64::from(lost));
            }
            let item = record.to_api();
            let t = item.time;
            let mut out = servers.out(owner_or_usb(&self.owners.pd_log));
            if super::server_impl::stream_data_ser()
                .pd_log_send(&mut self.pd_log, &item, 1, Some(t), &mut out)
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
