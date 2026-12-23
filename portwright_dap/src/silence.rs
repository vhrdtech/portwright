//! When a silent host counts as gone (FW-71).
//!
//! A debugger that is killed sends no `DAP_Disconnect`, and USB tells the device nothing: a host sends no request when
//! a program closes an interface that has one alternate setting. Silence is the only sign, and a weak one: the gdb
//! servers of probe-rs and pyOCD send nothing while the target is halted. So a session ends by silence only where it
//! can do harm, which is where it drives the CC and SWD lines of a target without power:
//! - while Portwright gives plug VBUS the target has power, and no silence ends the session;
//! - once that VBUS is off, [`UNPOWERED_TICKS`] of silence end it. Only silence with VBUS off counts, so a cycle with a
//!   shorter off time never ends a session, and a host that polls or reads RTT keeps it for any off time;
//! - a target that never got plug VBUS in the session has a supply of its own, or none: [`SELF_POWERED_TICKS`].
//!
//! On the header ([`Target::Header`]) no CC is driven, and both lines are low between two commands, so a silent session
//! feeds nothing into the target. Plug VBUS may be another device's there, so its going off says nothing about the
//! target: it neither keeps the session nor sets the short limit. Only [`SELF_POWERED_TICKS`] applies, so that a dead
//! debugger gives H1 / H2 back.

/// How often [`Silence::tick`] is called, ms.
pub const TICK_MS: u32 = 500;
/// 5 s.
pub const UNPOWERED_TICKS: u16 = (5_000 / TICK_MS) as u16;
/// 30 min.
pub const SELF_POWERED_TICKS: u16 = (30 * 60 * 1_000 / TICK_MS) as u16;

/// Where the target of the session is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    Plug,
    Header,
}

/// The silence of the host in one session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Silence {
    target: Target,
    /// Since the last packet, with plug VBUS off.
    ticks: u16,
    /// Portwright gave the target plug VBUS in this session.
    powered: bool,
}

impl Silence {
    /// A session starts, with plug VBUS given or not.
    pub const fn new(target: Target, gives_vbus: bool) -> Self {
        Self {
            target,
            ticks: 0,
            powered: gives_vbus,
        }
    }

    /// The host sent something. A host that polls faster than the ticks leaves it to this to see plug VBUS.
    pub fn packet(&mut self, gives_vbus: bool) {
        self.ticks = 0;
        self.powered |= gives_vbus;
    }

    /// [`TICK_MS`] passed without a packet. Whether the host counts as gone: more ticks than the limit, as the first one
    /// can come right after VBUS went off.
    pub fn tick(&mut self, gives_vbus: bool) -> bool {
        if gives_vbus && self.target == Target::Plug {
            *self = Self::new(self.target, true);
            return false;
        }
        self.ticks = self.ticks.saturating_add(1);
        self.ticks
            > if self.powered && self.target == Target::Plug {
                UNPOWERED_TICKS
            } else {
                SELF_POWERED_TICKS
            }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ticks with VBUS off until the session ends.
    fn ends_after(mut s: Silence) -> u32 {
        (1..).find(|_| s.tick(false)).unwrap()
    }

    #[test]
    fn a_powered_target_keeps_its_session_however_long_the_host_is_silent() {
        let mut s = Silence::new(Target::Plug, true);
        let day = 24 * 3_600 * 1_000 / TICK_MS;
        assert!((0..day).all(|_| !s.tick(true)));
        assert_eq!(ends_after(s), 11, "the silence before does not count");
    }

    #[test]
    fn an_off_time_below_5_s_never_ends_a_session() {
        // the ticks that fit into it, one of them right after VBUS went off
        let ticks = 4_999 / TICK_MS + 1;
        let mut s = Silence::new(Target::Plug, true);
        for _ in 0..100 {
            assert!((0..ticks).all(|_| !s.tick(false)));
            assert!(!s.tick(true));
        }
    }

    #[test]
    fn a_host_that_sends_keeps_the_session_with_vbus_off() {
        let mut s = Silence::new(Target::Plug, true);
        for _ in 0..100 {
            assert!((0..UNPOWERED_TICKS).all(|_| !s.tick(false)));
            s.packet(false);
        }
        assert_eq!(ends_after(s), 11);
    }

    #[test]
    fn a_target_with_its_own_supply_gets_30_minutes() {
        assert_eq!(ends_after(Silence::new(Target::Plug, false)), 3_601);
        let mut s = Silence::new(Target::Plug, false);
        s.packet(false);
        assert_eq!(ends_after(s), 3_601);
    }

    #[test]
    fn plug_vbus_in_the_session_makes_it_a_powered_target() {
        let mut s = Silence::new(Target::Plug, false);
        assert!(!s.tick(true));
        assert_eq!(ends_after(s), 11);

        // a host that polls all the time leaves no tick
        let mut s = Silence::new(Target::Plug, false);
        s.packet(true);
        s.packet(false);
        assert_eq!(ends_after(s), 11);
    }

    #[test]
    fn a_header_session_gets_30_minutes_whatever_plug_vbus_did() {
        assert_eq!(ends_after(Silence::new(Target::Header, false)), 3_601);
        // another device on the plug has VBUS all the time, or loses it
        let mut s = Silence::new(Target::Header, true);
        assert!((0..SELF_POWERED_TICKS).all(|_| !s.tick(true)));
        assert!(s.tick(true), "VBUS on the plug keeps no header session");
        assert_eq!(ends_after(Silence::new(Target::Header, true)), 3_601);
    }
}
