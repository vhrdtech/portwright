//! Holds on `plug`, `vio` and `header` (API-88): a program takes one and gives signs of life. When they stop, the server
//! writes the values the API declares for it: the PD source off, then plug VBUS off; VIO off; the relay open.
//!
//! `ww_device` keeps the holds and writes the values through the ordinary handlers. The order matters on the plug:
//! `plug.vbus_mode` is refused while the PD source has plug VBUS. The source is the level below, so it is written first,
//! and its task runs on an interrupt executor ([`crate::pd::start`]): before the handler returns, plug VBUS is off and the
//! source has let go of it.
//!
//! No level has a value for the start: `plug_vbus_at_boot` and `vio_at_boot` say what a start does. So the server
//! doesn't call `on_device_start`. A reset of the MCU switches all three off by itself, so it doesn't call
//! `on_going_down` either.
//!
//! Without the feature `holds` the server has no table: a hold is refused with `OperationNotSupported`.

use wire_weaver::lifecycle::Gate;

use super::ServerState;

#[cfg(feature = "holds")]
pub(crate) use table::HOLDS;
#[cfg(feature = "holds")]
pub(super) use table::Shown;

/// What the servers of the clients have beside the link: the table of holds, or nothing.
#[cfg(feature = "holds")]
pub(crate) type Requests = ww_device::lifecycle::WithHolds<ww_device::timed::NoTimed>;
#[cfg(not(feature = "holds"))]
pub(crate) type Requests = ww_device::timed::NoTimed;

/// Open for good: nothing is ever held.
#[cfg(not(feature = "holds"))]
static GATE: Gate = Gate::new();

impl ServerState {
    /// What the generated server asks before a handler that changes something runs.
    pub(super) fn lifecycle_gate(&self) -> &Gate {
        #[cfg(feature = "holds")]
        return HOLDS.gate();
        #[cfg(not(feature = "holds"))]
        &GATE
    }
}

#[cfg(feature = "holds")]
mod table {
    use portwright_api::Cause;
    use wire_weaver::lifecycle::Levels;
    use wire_weaver::prelude::*;
    use ww_device::lifecycle::{Holds, VALUES_LEN};
    use ww_device::{Clock, EmbassyClock};
    use ww_lifecycle::{LastAction, OpenHold};
    use ww_lifecycle_device::ShownHolds;

    use super::super::clients::CLIENTS;
    use super::super::server_impl::PLACES;
    use super::super::{Context, OBSERVE, ServerState};

    pub(in crate::ww) type Shown = ShownHolds<PLACES, VALUES_LEN, CLIENTS>;

    /// The holds of the dongle, for the servers of all clients.
    pub(crate) static HOLDS: Holds<PLACES, VALUES_LEN, CLIENTS> = Holds::new();

    impl ServerState {
        /// Tells `lifecycle` the levels by which it names a hold. Before a server runs.
        pub(in crate::ww) fn show_levels(&mut self) {
            let levels = Levels::levels(self);
            self.held.set_levels(levels);
        }

        /// Marks what a hold changed since the last turn for the clients that observe `lifecycle`.
        pub(in crate::ww) fn mark_held(&mut self) {
            let changed = self.held.poll();
            if changed.last_action {
                OBSERVE.mark_changed_lifecycle_last_action();
            }
            if changed.open_holds {
                OBSERVE.mark_changed_lifecycle_open_holds();
            }
        }

        // ww_lifecycle::LifecycleInfo at lifecycle

        pub(in crate::ww) fn get_lifecycle_last_action(
            &mut self,
            _cx: &mut Context<'_, impl EventOut>,
        ) -> GetResult<LastAction<'_>, CommonError<'_, Cause>> {
            self.held.last_action(EmbassyClock.now())
        }

        pub(in crate::ww) fn get_lifecycle_open_holds(
            &mut self,
            _cx: &mut Context<'_, impl EventOut>,
        ) -> GetResult<RefVec<'_, OpenHold<'_>>, CommonError<'_, Cause>> {
            self.held.open_holds()
        }
    }
}
