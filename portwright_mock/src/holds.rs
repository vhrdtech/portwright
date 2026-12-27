//! Holds on `plug`, `vio` and `header` (API-88), and `lifecycle`, which shows them: the same table and the same
//! generated order as in the firmware. Only the lab firmware has them, so on a standard mock a hold is refused with
//! `OperationNotSupported` and `lifecycle` answers `Unimplemented`.

use portwright_api::Cause;
use wire_weaver::lifecycle::{Gate, Levels};
use wire_weaver::prelude::*;
use wire_weaver_client::in_process::TokioClock;
use ww_device::Clock as _;
use ww_device::lifecycle::Holds;
use ww_lifecycle::{LastAction, OpenHold};
use ww_lifecycle_device::ShownHolds;

use super::FirmwareVariant;
use super::server::{MockServer, api_impl};

/// The holds of one mock, and what `lifecycle` shows of them.
pub(crate) struct Held {
    holds: &'static Holds<{ api_impl::PLACES }>,
    shown: ShownHolds<{ api_impl::PLACES }>,
    /// The time by which the server ends a hold
    clock: TokioClock,
}

impl Held {
    /// The server wants the table for `'static`: one a mock, never freed.
    pub(crate) fn new() -> Self {
        let holds: &'static Holds<_> = Box::leak(Box::new(Holds::new()));
        Held {
            holds,
            shown: ShownHolds::new(holds),
            clock: TokioClock::new(),
        }
    }
}

impl MockServer {
    /// Whether this firmware takes holds: the standard one leaves them out.
    fn is_held_left_out(&self) -> bool {
        self.state.firmware_variant != FirmwareVariant::Lab
    }

    /// What the generated server asks before a handler that changes something runs.
    pub(super) fn lifecycle_gate(&self) -> &Gate {
        self.held.holds.gate()
    }

    /// The table of holds for the server on the link, whose clock is `clock`. `lifecycle` knows the levels from here on.
    pub(crate) fn start_holds(
        &mut self,
        clock: TokioClock,
    ) -> &'static Holds<{ api_impl::PLACES }> {
        let levels = Levels::levels(self);
        self.held.shown.set_levels(levels);
        self.held.clock = clock;
        self.held.holds
    }

    /// The levels a program can hold, `None` where the firmware takes no hold.
    pub(crate) fn held_levels(&mut self) -> Option<&mut dyn Levels> {
        if self.is_held_left_out() {
            return None;
        }
        Some(self)
    }

    /// Marks what a hold changed since the last request for the hosts that observe `lifecycle`.
    pub(crate) fn mark_held(&mut self) {
        let changed = self.held.shown.poll();
        if changed.last_action {
            self.mark_changed_lifecycle_last_action();
        }
        if changed.open_holds {
            self.state.hold_changes += 1;
            self.mark_changed_lifecycle_open_holds();
        }
    }

    // ---- ww_lifecycle::LifecycleInfo at lifecycle ----

    pub(super) async fn get_lifecycle_last_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<LastAction<'_>, CommonError<'_, Cause>> {
        if self.is_held_left_out() {
            return GetResult::Unimplemented;
        }
        let now = self.held.clock.now();
        self.held.shown.last_action(now)
    }

    pub(super) async fn get_lifecycle_open_holds(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<RefVec<'_, OpenHold<'_>>, CommonError<'_, Cause>> {
        if self.is_held_left_out() {
            return GetResult::Unimplemented;
        }
        self.held.shown.open_holds()
    }
}
