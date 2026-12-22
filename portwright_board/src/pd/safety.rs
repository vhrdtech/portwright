//! The PD rules no role may break, whatever a host asks for (FW-58). Every PD role of the firmware checks them before
//! it requests, offers or closes a switch.
//!
//! - [`check_request`]: never request above [`REQUEST_MAX_MV`]. The VBUS path is rated 20 V: the SMF22A TVS stands
//!   off 22 V, U601's OVP is 24 V and the AOZ1375 is a 20 V part (hw_b153a.md §3), so EPR stays messaging only.
//! - [`u601_may_close`]: U601 stays open while the partners on both sides may source, so two supplies never meet.
//! - [`check_offer`]: Portwright makes no voltage of its own, so an offer on the plug never exceeds what the
//!   receptacle has: its voltage must be the receptacle's, its current within what the receptacle gives.
//! - [`check_plug`]: a device that already feeds the plug above the receptacle gets no offer (FW-112).

use super::VSAFE5V_MAX_MV;

/// The highest voltage any sink role requests, mV: SPR's 20 V.
pub const REQUEST_MAX_MV: i32 = 20_000;
/// The lowest share of a fixed PDO's voltage the receptacle may have and still carry the offer, percent: USB 2.0's
/// 4.40 V at the device end of a cable for 5 V, the same share for other voltages.
pub const RECEPTACLE_MIN_PERCENT: i32 = 88;
/// The highest share above a fixed PDO's voltage, percent, for PDOs above 5 V: vSrcNew's +5 % (USB PD 3.2 Tab. 7.24).
/// A 5 V PDO takes vSafe5V's [`VSAFE5V_MAX_MV`] instead.
pub const RECEPTACLE_MAX_PERCENT: i32 = 105;

/// A request, offer or switch the rules forbid.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Unsafe {
    /// A request above [`REQUEST_MAX_MV`], or not a positive voltage.
    RequestVoltage { mv: i32 },
    /// The receptacle is above what the offer allows: the DUT would get more than it was offered.
    ReceptacleAbove { receptacle_mv: i32 },
    /// The receptacle is below the offer: Portwright cannot give what it would offer.
    ReceptacleBelow { receptacle_mv: i32 },
    /// The offer's current is above what the receptacle gives.
    Current { max_ma: i32 },
    /// The partners on both sides may source: U601 stays open.
    BothSource,
    /// Plug VBUS is above the receptacle's: U601 would feed the computer.
    PlugAbove,
}

/// Whether the partner on one side may put a voltage on its VBUS.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub enum Partner {
    /// Nothing there, or a sink (Rd seen, a sink role in a contract).
    NoSource,
    /// A source, or a partner that may become one: a DRP, a computer, a charger, a role not known yet.
    MaySource,
}

/// A sink role's request of `mv` (a fixed PDO's voltage, or the output voltage of a PPS or AVS request).
pub fn check_request(mv: i32) -> Result<(), Unsafe> {
    if mv > 0 && mv <= REQUEST_MAX_MV {
        Ok(())
    } else {
        Err(Unsafe::RequestVoltage { mv })
    }
}

/// U601 (receptacle VBUS to plug VBUS) may close: never while the partners on both sides may source.
pub fn u601_may_close(host: Partner, plug: Partner) -> Result<(), Unsafe> {
    if host == Partner::MaySource && plug == Partner::MaySource {
        Err(Unsafe::BothSource)
    } else {
        Ok(())
    }
}

/// What the receptacle has to give the plug through U601.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Receptacle {
    /// Receptacle VBUS as measured, mV.
    pub vbus_mv: i32,
    /// The current the receptacle's source gives, mA, when known (its Rp, or a contract on UCPD1). `None` while
    /// it is not: the offer's own limit applies.
    pub max_ma: Option<i32>,
}

/// A fixed PDO of `pdo_mv` at `pdo_ma` may be offered on the plug from `receptacle`.
pub fn check_offer(pdo_mv: i32, pdo_ma: i32, receptacle: Receptacle) -> Result<(), Unsafe> {
    let vbus = receptacle.vbus_mv;
    let max_mv = if pdo_mv <= 5000 {
        VSAFE5V_MAX_MV
    } else {
        pdo_mv / 100 * RECEPTACLE_MAX_PERCENT
    };
    if vbus > max_mv {
        return Err(Unsafe::ReceptacleAbove {
            receptacle_mv: vbus,
        });
    }
    if vbus < pdo_mv / 100 * RECEPTACLE_MIN_PERCENT {
        return Err(Unsafe::ReceptacleBelow {
            receptacle_mv: vbus,
        });
    }
    match receptacle.max_ma {
        Some(max_ma) if pdo_ma > max_ma => Err(Unsafe::Current { max_ma }),
        _ => Ok(()),
    }
}

/// The source may put VBUS on the plug. `plug_above`: what the guard measured, [`crate::power::Sample::plug_above`].
pub fn check_plug(plug_above: bool) -> Result<(), Unsafe> {
    if plug_above {
        Err(Unsafe::PlugAbove)
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn receptacle(vbus_mv: i32, max_ma: Option<i32>) -> Receptacle {
        Receptacle { vbus_mv, max_ma }
    }

    #[test]
    fn requests_stop_at_20v() {
        assert_eq!(check_request(5000), Ok(()));
        assert_eq!(check_request(20_000), Ok(()));
        assert_eq!(
            check_request(20_001),
            Err(Unsafe::RequestVoltage { mv: 20_001 })
        );
        // EPR's 28, 36 and 48 V
        for mv in [28_000, 36_000, 48_000, 0, -5000] {
            assert_eq!(check_request(mv), Err(Unsafe::RequestVoltage { mv }));
        }
    }

    #[test]
    fn u601_never_joins_two_sources() {
        use Partner::{MaySource, NoSource};
        assert_eq!(u601_may_close(MaySource, NoSource), Ok(()));
        assert_eq!(u601_may_close(NoSource, MaySource), Ok(()));
        assert_eq!(u601_may_close(NoSource, NoSource), Ok(()));
        assert_eq!(
            u601_may_close(MaySource, MaySource),
            Err(Unsafe::BothSource)
        );
    }

    #[test]
    fn offer_follows_the_receptacle_voltage() {
        // a computer's 5 V, a weak one at the far end of a cable, vSafe5V's top
        for mv in [5000, 4400, 5500] {
            assert_eq!(check_offer(5000, 3000, receptacle(mv, None)), Ok(()));
        }
        // a 9 V contract on the receptacle: a 5 V offer would put 9 V on the DUT
        assert_eq!(
            check_offer(5000, 500, receptacle(9000, None)),
            Err(Unsafe::ReceptacleAbove {
                receptacle_mv: 9000
            })
        );
        assert_eq!(
            check_offer(5000, 500, receptacle(4399, None)),
            Err(Unsafe::ReceptacleBelow {
                receptacle_mv: 4399
            })
        );
        // 9 V offered from 5 V: Portwright makes no voltage
        assert_eq!(
            check_offer(9000, 500, receptacle(5000, None)),
            Err(Unsafe::ReceptacleBelow {
                receptacle_mv: 5000
            })
        );
        assert_eq!(check_offer(9000, 500, receptacle(9300, None)), Ok(()));
        assert_eq!(
            check_offer(9000, 500, receptacle(9500, None)),
            Err(Unsafe::ReceptacleAbove {
                receptacle_mv: 9500
            })
        );
    }

    #[test]
    fn offer_current_within_the_receptacle() {
        assert_eq!(
            check_offer(5000, 1500, receptacle(5000, Some(1500))),
            Ok(())
        );
        assert_eq!(
            check_offer(5000, 3000, receptacle(5000, Some(1500))),
            Err(Unsafe::Current { max_ma: 1500 })
        );
        // the receptacle's current is not known: the offer's own limit applies
        assert_eq!(check_offer(5000, 3000, receptacle(5000, None)), Ok(()));
    }
}
