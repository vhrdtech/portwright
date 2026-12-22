//! Joints of the plug and the board's own supplies: PLUG-7, PWR.

use std::time::Duration;

use super::{SETTLE, Work, drop_between, yes_no};
use crate::bringup::record::Record;
use crate::hwtest::jig::{Connector, Contact, Node};
use crate::hwtest::{Cx, Halt, RUN_LIMIT_A, VBUS_V, at_most, percent};

/// Contacts of the plug with a test point behind them.
const OPENS: [Contact; 6] = [
    Contact("B2"),
    Contact("B3"),
    Contact("B6"),
    Contact("B7"),
    Contact("B10"),
    Contact("B11"),
];

/// One contact of every net of the plug except ground, which is what the others are held to.
const NETS: [Contact; 17] = [
    Contact("A2"),
    Contact("A3"),
    Contact("A4"),
    Contact("A5"),
    Contact("A6"),
    Contact("A7"),
    Contact("A8"),
    Contact("A10"),
    Contact("A11"),
    Contact("B2"),
    Contact("B3"),
    Contact("B5"),
    Contact("B6"),
    Contact("B7"),
    Contact("B8"),
    Contact("B10"),
    Contact("B11"),
];

pub fn plug_joints(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        for contact in OPENS {
            let name = format!("{}_joint", contact.0.to_lowercase());
            match cx.jig().contact_ohms(contact).await? {
                Some(ohms) => {
                    let source = "verify_b153b.md PLUG-7, opens";
                    cx.within(&name, ohms, "ohm", at_most(10.0), source);
                }
                None => {
                    cx.expect(&name, "open", "joined", "verify_b153b.md PLUG-7, opens");
                }
            }
        }
        for contact in NETS {
            let v = cx.jig().contact_volts(contact).await?;
            let name = format!("{}_alone", contact.0.to_lowercase());
            cx.measured(&name, v, "V");
        }
        Ok(())
    })
}

/// Supply limit of the first power-up, in A.
const FIRST_LIMIT_A: f64 = 0.1;

/// Time the first power-up gets before the current is read.
const FIRST_WAIT: Duration = Duration::from_millis(500);

/// Reads the supply of the receptacle, which must not be at its limit.
async fn input_current(cx: &mut Cx, volts: f64, source: &str) -> Result<(), Halt> {
    let r = cx.jig().supply_reading(Connector::Receptacle).await?;
    cx.measured(&format!("input_current_{volts:.0}v"), r.amps, "A");
    cx.measured(&format!("j401_vbus_{volts:.0}v"), r.volts, "V");
    let name = format!("at_the_current_limit_{volts:.0}v");
    cx.expect(&name, yes_no(r.is_limiting), "no", source);
    Ok(())
}

pub fn first_power(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        cx.supply(Connector::Receptacle, VBUS_V, FIRST_LIMIT_A)
            .await?;
        cx.wait(FIRST_WAIT).await;
        let source = "verify_b153b.md PWR-1, limit of 100 mA";
        input_current(cx, VBUS_V, source).await
    })
}

pub fn rails(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const PWR_2: &str = "verify_b153b.md PWR-2";
        for volts in [VBUS_V, 20.0] {
            cx.supply(Connector::Receptacle, volts, FIRST_LIMIT_A)
                .await?;
            cx.wait(SETTLE).await;
            input_current(cx, volts, PWR_2).await?;
            let name = format!("tp802_{volts:.0}v");
            cx.volts_in(&name, Node::Rail3v8, percent(3.8, 3.0), PWR_2)
                .await?;
            let name = format!("3v3_{volts:.0}v");
            cx.volts_in(&name, Node::Rail3v3, percent(3.3, 2.0), PWR_2)
                .await?;
        }
        Ok(())
    })
}

pub fn input_diodes(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        for (at, vbus, name) in [
            (Connector::Receptacle, Node::ReceptacleVbus, "j401"),
            (Connector::Plug, Node::PlugVbus, "j501"),
        ] {
            cx.power_down().await?;
            cx.supply(at, VBUS_V, RUN_LIMIT_A).await?;
            cx.wait(FIRST_WAIT).await;
            let drop = drop_between(cx, vbus, Node::PowerOr).await?;
            cx.measured(&format!("{name}_diode_drop"), drop, "V");
            // an open diode leaves the board without its supply
            let source = "verify_b153b.md PWR-3 (starts) with PWR-2 (3.3 V)";
            let name = format!("3v3_from_{name}");
            cx.volts_in(&name, Node::Rail3v3, percent(3.3, 2.0), source)
                .await?;
        }
        Ok(())
    })
}
