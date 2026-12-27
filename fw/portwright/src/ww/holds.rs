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
//! What a person chose for a level (`lifecycle.choices`, FW-127) is kept in the settings store under
//! [`crate::settings::HOLD_CHOICES`]. `ww_lifecycle_device` checks each choice against the API when it is read back.
//!
//! Without the feature `holds` the server is generated with `holds = false`: it has no table and checks nothing before a
//! handler. A hold is refused with `OperationNotSupported`, and every level is open, as no level requires a hold. As the
//! API declares no `start` value, that server has no `write_start_values` to call.

#[cfg(feature = "holds")]
pub(crate) use table::HOLDS;
#[cfg(feature = "holds")]
pub(super) use table::Held;

/// What the servers of the clients have beside the link: the table of holds, or nothing.
#[cfg(feature = "holds")]
pub(crate) type Requests = ww_device::lifecycle::WithHolds<ww_device::timed::NoTimed>;
#[cfg(not(feature = "holds"))]
pub(crate) type Requests = ww_device::timed::NoTimed;

#[cfg(feature = "holds")]
mod table {
    use cnt::cnt;
    use defmt::{info, warn};
    use portwright_api::Cause;
    use wire_weaver::lifecycle::{Gate, Levels};
    use wire_weaver::prelude::*;
    use ww_device::lifecycle::{Holds, VALUES_LEN};
    use ww_device::{Clock, EmbassyClock};
    use ww_lifecycle::{
        ChoiceError, HoldTime, LastAction, LevelChoices, OpenHold, PathId, WithoutHost,
    };
    use ww_lifecycle_device::HeldLevels;

    use super::super::clients::CLIENTS;
    use super::super::server_impl::PLACES;
    use super::super::{Context, OBSERVE, ServerState};

    /// What `lifecycle` shows of the holds, and what a person chose for each level.
    pub(in crate::ww) type Held = HeldLevels<PLACES, VALUES_LEN, CLIENTS>;

    /// The holds of the dongle, for the servers of all clients.
    pub(crate) static HOLDS: Holds<PLACES, VALUES_LEN, CLIENTS> = Holds::new();

    impl ServerState {
        /// What the generated server asks before a handler that changes something runs.
        pub(in crate::ww) fn lifecycle_gate(&self) -> &Gate {
            HOLDS.gate()
        }

        /// Tells `lifecycle` the levels by which it names a hold, and applies what a person chose for them. Before a
        /// server runs, so that a choice counts for the first hold.
        ///
        /// What the API doesn't allow, or no longer, has no effect. A record that is damaged or not known leaves every
        /// level as the API declares it: it goes off with its program.
        pub(in crate::ww) async fn load_held(&mut self) {
            let levels = Levels::levels(self);
            match self.held.load(levels, self.store).await {
                Ok(report) if report.unreadable.is_none() && report.stats.bad_fields == 0 => {
                    info!("holds: choices {}", report);
                }
                Ok(report) => {
                    cnt!(hold_choices_bad: u32, warn);
                    warn!("holds: choices not usable, as declared: {}", report);
                }
                Err(e) => {
                    cnt!(hold_choices_bad: u32, warn);
                    warn!("holds: choices not read, as declared: {}", e);
                }
            }
        }

        /// Forgets what a person chose for the levels: `lifecycle.reset_levels`, and part of `device.settings.reset`.
        pub(in crate::ww) async fn reset_held(
            &mut self,
        ) -> Result<(), CommonError<'static, Cause>> {
            let reset = self.held.reset_levels(self.store).await;
            self.held_written(reset.is_ok());
            reset.map_err(CommonError::with_detail_type)
        }

        /// After a write of the choices: the store may erase ahead, or the write failed.
        fn held_written(&mut self, is_written: bool) {
            if is_written {
                self.settings_maintain = true;
            } else {
                cnt!(settings_write_errors: u32, warn);
            }
        }

        /// Marks what a hold or a choice changed since the last turn for the clients that observe `lifecycle`.
        pub(in crate::ww) fn mark_held(&mut self) {
            let changed = self.held.poll();
            if changed.last_action {
                OBSERVE.mark_changed_lifecycle_last_action();
            }
            if changed.open_holds {
                OBSERVE.mark_changed_lifecycle_open_holds();
            }
            if changed.levels {
                OBSERVE.mark_changed_lifecycle_levels();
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

        pub(in crate::ww) fn get_lifecycle_levels(
            &mut self,
            _cx: &mut Context<'_, impl EventOut>,
        ) -> GetResult<LevelChoices<'_>, CommonError<'_, Cause>> {
            self.held.levels()
        }

        pub(in crate::ww) async fn lifecycle_set_level(
            &mut self,
            _cx: &mut Context<'_, impl EventOut>,
            level: RefVec<'_, PathId>,
            time: Option<HoldTime>,
            without_host: WithoutHost,
        ) -> RpcResult<Result<(), wire_weaver::Error<'_, ChoiceError, Cause>>> {
            let set = self.held.set_level(self.store, &level, time, without_host);
            Ready(match set.await {
                Ok(()) => {
                    self.held_written(true);
                    Ok(())
                }
                // refused: nothing was written
                Err(wire_weaver::Error::Api(e)) => Err(wire_weaver::Error::Api(e)),
                Err(wire_weaver::Error::Common(e)) => {
                    if matches!(e, CommonError::Fault { .. }) {
                        self.held_written(false);
                    }
                    Err(wire_weaver::Error::Common(e.with_detail_type()))
                }
            })
        }

        pub(in crate::ww) async fn lifecycle_reset_levels(
            &mut self,
            _cx: &mut Context<'_, impl EventOut>,
        ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
            Ready(self.reset_held().await)
        }
    }
}
