//! What a press of the button does on the device itself: `inputs.button_action` (API-13).
//!
//! [`press`] decides from what the plug is at that moment; the firmware and the mock take the [`Step`] through the code
//! of the matching API call, so its checks count for a press too: the voltage limit, the reverse guard, a lost I/O
//! expander, the PD source. Two rules are the button's own:
//!
//! - A latched switch ([`VbusState::Fault`], [`VbusState::Tripped`]) refuses a press. A call re-arms it; a person at the
//!   button cannot see why it went off.
//! - [`ButtonAction::ToggleVbus`] switches on only what a press switched off. Every other write of `plug.vbus_mode`
//!   makes the mode a press put away void, so a `ForceOff` of the computer stands.
//!
//! While a cycle runs, of VBUS or data, every press is refused: the cycle ends as it was asked to.

use portwright_api::{
    ActionOutcome, ButtonAction, Cause, DataPath, PowerError, VbusMode, VbusState,
};

use crate::power::{CYCLE_OFF_RANGE_US, CycleError, ModeError, Refusal, Timed, cycle_error};

/// The cycle of [`ButtonAction::CycleVbus`]: 500 ms off, as `pw power cycle` does without `--off`.
pub const CYCLE: Timed = Timed {
    after_us: 0,
    off_us: 500_000,
};

/// What a press can do: the [`ButtonAction`]s this firmware knows, without `Off`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    ToggleVbus,
    CycleVbus,
    ToggleData,
}

/// A [`ButtonAction`] of a newer host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UnknownAction;

impl Action {
    /// `None` for `Off`.
    pub fn from_api(action: ButtonAction) -> Result<Option<Self>, UnknownAction> {
        Ok(match action {
            ButtonAction::Off => None,
            ButtonAction::ToggleVbus => Some(Self::ToggleVbus),
            ButtonAction::CycleVbus => Some(Self::CycleVbus),
            ButtonAction::ToggleData => Some(Self::ToggleData),
            _ => return Err(UnknownAction),
        })
    }

    pub const fn to_api(self) -> ButtonAction {
        match self {
            Self::ToggleVbus => ButtonAction::ToggleVbus,
            Self::CycleVbus => ButtonAction::CycleVbus,
            Self::ToggleData => ButtonAction::ToggleData,
        }
    }
}

/// The plug at the moment of a press.
#[derive(Clone, Copy, Debug)]
pub struct Plug<'a> {
    /// `plug.vbus_mode`.
    pub mode: &'a VbusMode,
    /// `plug.vbus`.
    pub vbus: VbusState,
    /// `plug.data`.
    pub data: DataPath,
    /// The mode the last [`Step::PutAway`] ended, unless the mode was written since.
    pub put_away: Option<&'a VbusMode>,
    /// A cycle or pulse runs, or its answer still waits.
    pub cycling: bool,
    /// The PD source drives plug VBUS.
    pub pd_holds: bool,
}

/// What a press does.
#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    /// `plug.vbus_mode` to `ForceOff`. Once done, the mode it had is the one put away.
    PutAway,
    /// `plug.vbus_mode` to this mode. A refused one stays put away: the next press tries again.
    BringBack(VbusMode),
    /// `plug.vbus_cycle` with these edges.
    Cycle(Timed),
    /// `plug.data` to this path.
    Data(DataPath),
}

/// Why a press did nothing. Small, as it waits in the queue of `inputs.events`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    /// The mode didn't switch on.
    Mode(ModeError),
    /// The cycle didn't start, or one runs.
    Cycle(CycleError),
    /// The PD source drives plug VBUS.
    PdHoldsVbus,
    /// The switch latched off.
    Latched,
    /// The I/O expander does not answer.
    ExpanderDown,
}

impl From<ModeError> for Refused {
    fn from(e: ModeError) -> Self {
        Self::Mode(e)
    }
}

impl From<CycleError> for Refused {
    fn from(e: CycleError) -> Self {
        Self::Cycle(e)
    }
}

impl From<Refused> for Refusal {
    fn from(e: Refused) -> Self {
        match e {
            Refused::Mode(e) => e.into(),
            Refused::Cycle(e) => cycle_error(e, CYCLE_OFF_RANGE_US),
            Refused::PdHoldsVbus => Self::Power(PowerError::PdHoldsVbus),
            Refused::Latched => Self::Power(PowerError::Latched),
            Refused::ExpanderDown => Self::Refused(Cause::ExpanderBus),
        }
    }
}

/// `result` as the API sends it.
pub fn outcome(result: Result<(), Refused>) -> ActionOutcome {
    match result.map_err(Refusal::from) {
        Ok(()) => ActionOutcome::Done,
        Err(Refusal::Power(e)) => ActionOutcome::Power(e),
        Err(Refusal::Refused(cause)) => ActionOutcome::Refused(cause),
    }
}

/// What a press does with `action` set.
pub fn press(action: Action, plug: &Plug<'_>) -> Result<Step, Refused> {
    if plug.cycling {
        return Err(CycleError::Busy.into());
    }
    if action == Action::ToggleData {
        return Ok(Step::Data(match plug.data {
            DataPath::Cut => DataPath::Connected,
            _ => DataPath::Cut,
        }));
    }
    if plug.pd_holds {
        return Err(Refused::PdHoldsVbus);
    }
    match (plug.vbus, action) {
        (VbusState::On | VbusState::Off | VbusState::TimeUp, Action::CycleVbus) => {
            Ok(Step::Cycle(CYCLE))
        }
        (VbusState::On, _) => Ok(Step::PutAway),
        // a cycle that could not end leaves its mode standing with the switch off: the guard decides again
        (VbusState::Off, _) if *plug.mode != VbusMode::ForceOff => {
            Ok(Step::BringBack(plug.mode.clone()))
        }
        // the time that ran out put no mode away, as a write of `ForceOff` doesn't
        (VbusState::Off | VbusState::TimeUp, _) => match plug.put_away {
            Some(mode) => Ok(Step::BringBack(mode.clone())),
            None => Err(CycleError::WrongState.into()),
        },
        _ => Err(Refused::Latched),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::power::volt;
    use portwright_api::GuardTrip;

    const ON: VbusMode = VbusMode::ForceOn {
        max_voltage: volt(5_500),
    };

    /// A plug with VBUS on in [`ON`] and data connected.
    const PLUG: Plug<'static> = Plug {
        mode: &ON,
        vbus: VbusState::On,
        data: DataPath::Connected,
        put_away: None,
        cycling: false,
        pd_holds: false,
    };

    const OFF: Plug<'static> = Plug {
        mode: &VbusMode::ForceOff,
        vbus: VbusState::Off,
        ..PLUG
    };

    const ACTIONS: [Action; 3] = [Action::ToggleVbus, Action::CycleVbus, Action::ToggleData];

    #[test]
    fn actions_go_to_the_api_and_back() {
        for action in ACTIONS {
            assert_eq!(Action::from_api(action.to_api()), Ok(Some(action)));
        }
        assert_eq!(Action::from_api(ButtonAction::Off), Ok(None));
        assert_eq!(
            Action::from_api(ButtonAction::Unknown(9)),
            Err(UnknownAction)
        );
    }

    #[test]
    fn toggle_vbus_brings_back_only_what_a_press_put_away() {
        let toggle = |plug: &Plug<'_>| press(Action::ToggleVbus, plug);
        assert_eq!(toggle(&PLUG), Ok(Step::PutAway));
        let put_away = Plug {
            put_away: Some(&ON),
            ..OFF
        };
        assert_eq!(toggle(&put_away), Ok(Step::BringBack(ON)));
        assert_eq!(
            toggle(&OFF),
            Err(Refused::Cycle(CycleError::WrongState)),
            "the computer's ForceOff stands"
        );
    }

    #[test]
    fn toggle_vbus_tries_the_mode_a_failed_cycle_left() {
        let left = Plug {
            vbus: VbusState::Off,
            ..PLUG
        };
        assert_eq!(press(Action::ToggleVbus, &left), Ok(Step::BringBack(ON)));
    }

    #[test]
    fn a_latched_switch_refuses_vbus_and_leaves_data() {
        for vbus in [
            VbusState::Fault,
            VbusState::Tripped(GuardTrip::OverCurrent),
            VbusState::Tripped(GuardTrip::ReversePower),
        ] {
            let plug = Plug { vbus, ..PLUG };
            let latched = Err(Refused::Latched);
            assert_eq!(press(Action::ToggleVbus, &plug), latched, "{vbus:?}");
            assert_eq!(press(Action::CycleVbus, &plug), latched, "{vbus:?}");
            assert_eq!(
                press(Action::ToggleData, &plug),
                Ok(Step::Data(DataPath::Cut)),
                "{vbus:?}"
            );
        }
    }

    #[test]
    fn a_running_cycle_refuses_every_press() {
        let plug = Plug {
            cycling: true,
            vbus: VbusState::Off,
            ..PLUG
        };
        for action in ACTIONS {
            assert_eq!(
                press(action, &plug),
                Err(Refused::Cycle(CycleError::Busy)),
                "{action:?}"
            );
        }
    }

    #[test]
    fn a_plug_whose_time_ran_out_is_off_not_latched() {
        let plug = Plug {
            mode: &VbusMode::ForceOff,
            vbus: VbusState::TimeUp,
            ..PLUG
        };
        assert_eq!(
            press(Action::ToggleVbus, &plug),
            Err(Refused::Cycle(CycleError::WrongState))
        );
    }

    #[test]
    fn the_pd_source_keeps_vbus_from_the_button() {
        let plug = Plug {
            pd_holds: true,
            ..PLUG
        };
        let held = Err(Refused::PdHoldsVbus);
        assert_eq!(press(Action::ToggleVbus, &plug), held);
        assert_eq!(press(Action::CycleVbus, &plug), held);
        assert!(matches!(
            press(Action::ToggleData, &plug),
            Ok(Step::Data(_))
        ));
    }

    #[test]
    fn toggle_data_goes_both_ways() {
        let cut = Plug {
            data: DataPath::Cut,
            ..PLUG
        };
        assert_eq!(
            press(Action::ToggleData, &cut),
            Ok(Step::Data(DataPath::Connected))
        );
    }

    #[test]
    fn the_cycle_is_one_the_call_takes() {
        let off = crate::power::second_us(CYCLE.off_us);
        assert_eq!(Timed::cycle(&off, None), Ok(CYCLE));
    }

    #[test]
    fn a_refusal_is_told_as_the_call_tells_it() {
        assert_eq!(outcome(Ok(())), ActionOutcome::Done);
        for (refused, told) in [
            (
                Refused::Cycle(CycleError::WrongState),
                ActionOutcome::Power(PowerError::ForceOff),
            ),
            (
                Refused::Cycle(CycleError::Busy),
                ActionOutcome::Power(PowerError::CycleRunning),
            ),
            (
                Refused::Mode(ModeError::OverVoltage { measured_mv: 9_000 }),
                ActionOutcome::Power(PowerError::OverVoltage {
                    measured: volt(9_000),
                }),
            ),
            (
                Refused::Mode(ModeError::DutSupplies),
                ActionOutcome::Refused(Cause::PlugVbus),
            ),
            (
                Refused::Mode(ModeError::PdSink),
                ActionOutcome::Refused(Cause::PdSink),
            ),
            (
                Refused::Cycle(CycleError::PdSink),
                ActionOutcome::Refused(Cause::PdSink),
            ),
            (Refused::Latched, ActionOutcome::Power(PowerError::Latched)),
            (
                Refused::ExpanderDown,
                ActionOutcome::Refused(Cause::ExpanderBus),
            ),
        ] {
            assert_eq!(outcome(Err(refused)), told, "{refused:?}");
        }
    }
}
