//! Both UCPDs stay off: rev A has 5K1 Rd resistors on the receptacle's CC lines ([`crate::board::hold`]).

use portwright_api::{Cause, CcRole, UcpdPort, UcpdState};
use portwright_board::pins::Denied;

pub fn state(_port: UcpdPort) -> UcpdState {
    UcpdState {
        cr: 0,
        sr: 0,
        cc1: 0,
        cc2: 0,
    }
}

pub fn set_role(port: UcpdPort, role: CcRole) -> Result<UcpdState, Denied> {
    match role {
        CcRole::Off => Ok(state(port)),
        _ => Err(Denied::Refused(Cause::ExpanderBus)),
    }
}

pub fn safe_state() {}
