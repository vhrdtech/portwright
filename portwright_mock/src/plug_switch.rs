//! Writes of plug VBUS and data and the timed cycle, for the API's handlers and for a press of the button (API-13):
//! one path for both, as in the firmware (`fw/portwright/src/power.rs`).

use portwright_api::{DataPath, GuardTrip, PdSource, VbusMode, VbusState};
use portwright_board::power::{CycleError, ModeError, Timed};
use portwright_board::shortcut::{self, Action, Plug, Refused, Step};

use super::{MockState, check_mode, without_trip_delay};

impl MockState {
    /// A write of `plug.vbus_mode`. A refused one changes nothing.
    pub(super) fn write_plug_mode(&mut self, mut mode: VbusMode) -> Result<(), Refused> {
        if self.faults.trip_delay_skipped {
            mode = without_trip_delay(mode);
        }
        if self.pd_holds_vbus() {
            return Err(Refused::PdHoldsVbus);
        }
        check_mode(&mode)?;
        if mode != VbusMode::ForceOff && self.plug_is_sink() {
            return Err(ModeError::DutSupplies.into());
        }
        self.plug_vbus = self.apply_plug(&mode)?;
        self.plug_vbus_mode = mode;
        self.put_away = None;
        if self.plug_vbus_mode == VbusMode::ForceOff {
            self.off_after.clear();
        }
        self.scene_refresh();
        Ok(())
    }

    /// Moves the mock's clock on by `dt_us`. When `plug.vbus_off_after` runs out by then, the PD source ends and the plug
    /// goes off, as the firmware's `time_up` does it.
    pub(super) fn off_after_passes(&mut self, dt_us: u64) {
        self.up_us += dt_us;
        if !self.off_after.take_due(self.up_us) {
            return;
        }
        self.plug_time_ran_out = true;
        if self.pd_holds_vbus() {
            self.pd_set(PdSource::Off)
                .expect("the end of the source is never refused");
        }
        if !matches!(self.plug_vbus, VbusState::Fault | VbusState::Tripped(_)) {
            self.plug_vbus = VbusState::TimeUp;
        }
        self.plug_vbus_mode = VbusMode::ForceOff;
        self.put_away = None;
        self.scene_refresh();
    }

    /// A write of `plug.data`.
    pub(super) fn write_plug_data(&mut self, path: DataPath) -> Result<(), Refused> {
        if self.expander_down && path != DataPath::Connected {
            return Err(Refused::ExpanderDown);
        }
        if !self.faults.switches_stuck {
            self.plug_data = path;
        }
        Ok(())
    }

    /// Whether a cycle of plug VBUS may start.
    pub(super) fn check_cycle(&self) -> Result<(), Refused> {
        if self.pd_holds_vbus() {
            return Err(Refused::PdHoldsVbus);
        }
        if self.plug_is_sink() {
            return Err(CycleError::DutSupplies.into());
        }
        if self.pd_sink_holds() {
            return Err(CycleError::PdSink.into());
        }
        if self.plug_vbus_mode == VbusMode::ForceOff {
            return Err(CycleError::WrongState.into());
        }
        Ok(())
    }

    /// A timed cycle as the firmware runs it (FW-32), once [`Self::check_cycle`] let it: plug VBUS off after
    /// `t.after_us` and, `t.off_us` later, back on through the guard ([`Self::cycle_end`]), both on the scene clock.
    /// Answers the off time, `None` when a latched trip or `plug.vbus_off_after` ended the cycle.
    pub(super) fn run_cycle(
        &mut self,
        t: Timed,
        supply_seen: bool,
    ) -> Result<Option<u32>, ModeError> {
        let was_on = self.plug_vbus == VbusState::On;
        self.scene_advance(u64::from(t.after_us));
        // these end a waiting cycle; the end of the cycle re-arms any other trip or fault
        if was_on
            && matches!(
                self.plug_vbus,
                VbusState::Tripped(
                    GuardTrip::HardwareOverCurrent
                        | GuardTrip::VbusAboveRating
                        | GuardTrip::ReversePower
                )
            )
        {
            return Ok(None);
        }
        if self.plug_vbus_mode == VbusMode::ForceOff {
            return Ok(None);
        }
        self.plug_vbus = VbusState::Off;
        self.scene_advance(u64::from(t.off_us));
        if self.plug_vbus_mode == VbusMode::ForceOff {
            return Ok(None);
        }
        let ended = self.cycle_end(supply_seen);
        self.scene_power_cycled();
        ended?;
        Ok(Some(t.off_us))
    }

    /// Does what a press does with `action` set. Answers how long after the press the outcome is known, ms, with it.
    pub(super) fn press_action(&mut self, action: Action) -> (u32, Result<(), Refused>) {
        let step = shortcut::press(
            action,
            &Plug {
                mode: &self.plug_vbus_mode,
                vbus: self.plug_vbus,
                data: self.plug_data,
                put_away: self.put_away.as_ref(),
                // a cycle of the mock is over when its call answers
                cycling: false,
                pd_holds: self.pd_holds_vbus(),
            },
        );
        let done = match step {
            Err(e) => Err(e),
            Ok(Step::PutAway) => {
                let on = self.plug_vbus_mode.clone();
                self.write_plug_mode(VbusMode::ForceOff)
                    .map(|()| self.put_away = Some(on))
            }
            Ok(Step::BringBack(on)) => self.write_plug_mode(on),
            Ok(Step::Data(path)) => self.write_plug_data(path),
            Ok(Step::Cycle(t)) => {
                if let Err(e) = self.check_cycle() {
                    return (0, Err(e));
                }
                let ended = self.run_cycle(t, true);
                if ended != Ok(None) {
                    self.vbus_cycles += 1;
                }
                return (t.off_us / 1_000, ended.map(|_| ()).map_err(Refused::from));
            }
        };
        (0, done)
    }
}
