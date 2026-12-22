//! What a measurement of the target's signal level says, in words (FW-109): the names scripts read and the sentence
//! for the user, the same in the CLI and the Python module.

use portwright_api::{TargetLevel, TargetState};

/// The name of a state in JSON and Python: `found`, `below_vio`, ...
pub fn state_name(state: TargetState) -> &'static str {
    match state {
        TargetState::NotMeasured => "not_measured",
        TargetState::Found => "found",
        TargetState::Silent => "silent",
        TargetState::Changing => "changing",
        TargetState::Unusual => "unusual",
        TargetState::Differ => "differ",
        TargetState::BelowVio => "below_vio",
        _ => "unknown",
    }
}

/// What was found, or why no level was, as one sentence without a full stop.
pub fn describe(target: &TargetLevel) -> String {
    let lines = format!(
        "SBU1 is at {:.2} V and SBU2 at {:.2} V",
        target.sbu1.to_f64(),
        target.sbu2.to_f64()
    );
    match (target.state, &target.level) {
        (TargetState::NotMeasured, _) => "the target's level was not measured".to_owned(),
        (TargetState::Found, Some(level)) => format!("the target is at {:.1} V", level.to_f64()),
        (TargetState::Silent, _) => {
            "nothing holds SBU1 or SBU2 high: the target has no power, or it is silent".to_owned()
        }
        (TargetState::Changing, _) => "SBU1 and SBU2 do not get steady".to_owned(),
        (TargetState::Unusual, _) => format!("{lines}, which is no standard level"),
        (TargetState::Differ, _) => format!("{lines}: two different levels"),
        (TargetState::BelowVio, _) => format!("the target's level is below VIO: {lines}"),
        _ => lines,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ww_si::Volt;

    fn target(state: TargetState, level: Option<i32>) -> TargetLevel {
        TargetLevel {
            state,
            level: level.map(Volt::milli),
            sbu1: Volt::milli(20),
            sbu2: Volt::milli(1_810),
        }
    }

    #[test]
    fn the_level_or_the_reason() {
        for (state, level, name, text) in [
            (
                TargetState::Found,
                Some(1_800),
                "found",
                "the target is at 1.8 V",
            ),
            (
                TargetState::BelowVio,
                Some(1_800),
                "below_vio",
                "the target's level is below VIO: SBU1 is at 0.02 V and SBU2 at 1.81 V",
            ),
            (
                TargetState::Unusual,
                None,
                "unusual",
                "SBU1 is at 0.02 V and SBU2 at 1.81 V, which is no standard level",
            ),
        ] {
            assert_eq!(state_name(state), name);
            assert_eq!(describe(&target(state, level)), text);
        }
    }
}
