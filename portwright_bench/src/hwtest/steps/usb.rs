//! The hub, the receptacle's CC and SWD, and the plug's CC: HUB, RCPT, PLUG-1 to PLUG-4.

use std::time::Duration;

use portwright_core::api::{CcRole, DataPath, PdSource, UcpdPort};
use portwright_core::{debug, pd};

use super::{SETTLE, TRACE_EVERY, Work, through_1k, yes_no};
use crate::bringup::record::Record;
use crate::bringup::speed_at;
use crate::hwtest::jig::{
    CcEnd, CcPin, Connector, Drive, Line, Node, PlugPin, RpLevel, Trace, UsbPlace,
};
use crate::hwtest::{Cx, Halt, RUN_LIMIT_A, VBUS_V, at_most, percent};

/// USB 2.0 high speed in Mbit/s.
const HIGH_SPEED: f64 = 480.0;

pub fn hub(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const HUB_1: &str = "verify_b153b.md HUB-1";
        let state = cx.board()?.hub().state().await?;
        cx.expect("phase", format!("{:?}", state.phase), "Attached", HUB_1);
        let speed = speed_at(&cx.usb().await?, &cx.hub_path()?)?;
        let want = Some(HIGH_SPEED);
        cx.within("hub_speed", speed, "Mbit/s", (want, want), HUB_1);
        Ok(())
    })
}

/// The jig's USB device at `place` must show up at `path` with high speed and give back what it gets.
async fn port_works(cx: &mut Cx, place: UsbPlace, path: &str, name: &str) -> Result<(), Halt> {
    const HUB_2: &str = "verify_b153b.md HUB-2";
    const ECHO_BYTES: usize = 1 << 20;
    cx.jig().usb_device(place).await?;
    let there = cx.wait_at(path, true).await?.is_some();
    if cx.expect(&format!("{name}_listed"), yes_no(there), "yes", HUB_2) {
        let speed = speed_at(&cx.usb().await?, path)?;
        let want = Some(HIGH_SPEED);
        let value = format!("{name}_speed");
        cx.within(&value, speed, "Mbit/s", (want, want), HUB_2);
        let right = cx.jig().usb_echo(ECHO_BYTES).await? as f64;
        let all = Some(ECHO_BYTES as f64);
        let value = format!("{name}_echo");
        cx.within(&value, right, "bytes", (all, all), HUB_2);
    }
    // the next place must not find this one still listed
    cx.jig().usb_device(UsbPlace::Nowhere).await?;
    cx.wait_at(path, false).await?;
    Ok(())
}

pub fn hub_ports(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        let hub = cx.hub_path()?;
        let own = cx.board()?.entry().path.clone();
        let own = speed_at(&cx.usb().await?, &own)?;
        cx.measured("port_1_speed", own, "Mbit/s");
        port_works(cx, UsbPlace::Plug, &format!("{hub}.2"), "port_2").await?;
        port_works(cx, UsbPlace::Header, &format!("{hub}.3"), "port_3").await?;
        cx.board()?.sbu().route_usb(true).await?;
        port_works(cx, UsbPlace::Sbu, &format!("{hub}.4"), "port_4").await
    })
}

pub fn data_cut(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const HUB_3: &str = "verify_b153b.md HUB-3";
        let port = format!("{}.2", cx.hub_path()?);
        for (name, place, path, is_there) in [
            ("plug_connected", UsbPlace::Plug, None, true),
            ("plug_cut", UsbPlace::Plug, Some(DataPath::Cut), false),
            ("pads_cut", UsbPlace::CutPads, None, true),
            (
                "pads_connected",
                UsbPlace::CutPads,
                Some(DataPath::Connected),
                false,
            ),
            ("plug_connected_again", UsbPlace::Plug, None, true),
        ] {
            if let Some(path) = path {
                cx.board()?.plug().set_data(path).await?;
            } else {
                cx.jig().usb_device(place).await?;
            }
            let seen = cx.wait_at(&port, is_there).await?.is_some();
            cx.expect(name, yes_no(seen), yes_no(is_there), HUB_3);
        }
        Ok(())
    })
}

/// The device under test powers the board: a plain source on the plug.
async fn supply_from_plug(cx: &Cx) -> Result<(), Halt> {
    let rp = CcEnd::Rp(RpLevel::Default);
    cx.jig().cc(Connector::Plug, CcPin::Cc1, rp).await?;
    cx.supply(Connector::Plug, VBUS_V, RUN_LIMIT_A).await
}

pub fn hub_vbus(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const HUB_4: &str = "verify_b153b.md HUB-4";
        let node = Node::HubVbusSense;
        let at_5v = (Some(2.4), Some(2.6));
        cx.volts_in("tp301_5v", node, at_5v, HUB_4).await?;
        cx.supply(Connector::Receptacle, 20.0, RUN_LIMIT_A).await?;
        cx.wait(SETTLE).await;
        cx.volts_in("tp301_20v", node, at_most(3.7), HUB_4).await?;
        cx.power_down().await?;
        supply_from_plug(cx).await?;
        cx.wait(SETTLE).await;
        cx.volts_in("tp301_plug_only", node, at_most(0.3), HUB_4)
            .await?;
        Ok(())
    })
}

/// How long a reset line that rose above `high` first was low, and how many samples after it were low again.
fn rise(samples: &[f64], high: f64) -> Option<(usize, usize)> {
    let first = samples.iter().position(|v| *v > high)?;
    let low_again = samples[first..].iter().filter(|v| **v <= high).count();
    Some((first, low_again))
}

pub fn hub_reset(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const HUB_5: &str = "verify_b153b.md HUB-5";
        const HIGH_V: f64 = 2.0;
        let trace = Trace {
            node: Node::HubReset,
            trigger: Node::Rail3v3,
            // 3.3 V less the 2 % of PWR-2: the rail is there
            trigger_volts: 3.234,
            every: TRACE_EVERY,
            samples: 500,
        };
        cx.jig().trace_start(trace).await?;
        cx.supply_as_host().await?;
        cx.wait(SETTLE).await;
        let samples = cx.jig().trace_read().await?;
        match rise(&samples, HIGH_V) {
            Some((first, low_again)) => {
                let ms = first as f64 * TRACE_EVERY.as_secs_f64() * 1e3;
                let range = (Some(15.0), Some(30.0));
                cx.within("tp302_high_after", ms, "ms", range, HUB_5);
                let none = (None, Some(0.0));
                let n = low_again as f64;
                cx.within("tp302_low_again", n, "samples", none, HUB_5);
            }
            None => {
                cx.expect("tp302_rises", "no", "yes", HUB_5);
            }
        }
        Ok(())
    })
}

pub fn receptacle_cc(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const RCPT_1: &str = "verify_b153b.md RCPT-1";
        let port = UcpdPort::Ucpd1;
        cx.board()?.debug().ucpd_role(port, CcRole::Rd).await?;
        for (pin, name) in [(CcPin::Cc1, "cc1"), (CcPin::Cc2, "cc2")] {
            for (level, state) in [
                (RpLevel::Default, "vRd-USB"),
                (RpLevel::A1_5, "vRd-1.5"),
                (RpLevel::A3_0, "vRd-3.0"),
            ] {
                let end = CcEnd::Rp(level);
                cx.jig().cc(Connector::Receptacle, pin, end).await?;
                cx.wait(SETTLE).await;
                let read = debug::ucpd(&cx.board()?.debug().ucpd(port).await?);
                let (used, other) = match pin {
                    CcPin::Cc1 => (read.cc1, read.cc2),
                    CcPin::Cc2 => (read.cc2, read.cc1),
                };
                cx.expect(&format!("{name}_{level:?}"), used, state, RCPT_1);
                let value = format!("{name}_{level:?}_other");
                cx.expect(&value, other, "vRa", RCPT_1);
            }
        }
        cx.supply_as_host().await
    })
}

pub fn receptacle_volts(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        for volts in [VBUS_V, 9.0, 15.0, 20.0] {
            cx.supply(Connector::Receptacle, volts, RUN_LIMIT_A).await?;
            cx.wait(SETTLE).await;
            let meter = cx.jig().volts(Node::ReceptacleVbus).await?;
            let own = cx.board()?.meter().reading().await?.vbus_in.to_f64();
            cx.measured(&format!("j401_vbus_{volts:.0}v"), meter, "V");
            cx.measured(&format!("board_reads_{volts:.0}v"), own, "V");
            let percent = (own / meter - 1.0) * 100.0;
            cx.measured(&format!("error_{volts:.0}v"), percent, "%");
        }
        cx.supply_as_host().await
    })
}

pub fn receptacle_swd(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const RCPT_3: &str = "verify_b153b.md RCPT-3";
        let id = cx.jig().swd_idcode().await?;
        cx.expect("answers", yes_no(id.is_some()), "yes", RCPT_3);
        if let Some(id) = id {
            cx.noted("idcode", format!("{id:#010x}"));
        }
        Ok(())
    })
}

/// Rd of a sink, in ohm.
const RD_OHM: f64 = 5_100.0;

/// `line` must have `ohms` to ground give or take 10 %, or nothing when `ohms` is `None`.
async fn pulls_down(
    cx: &mut Cx,
    name: &str,
    pin: PlugPin,
    ohms: Option<f64>,
    source: &str,
) -> Result<(), Halt> {
    match (cx.jig().ohms(Line::Plug(pin)).await?, ohms) {
        (Some(read), Some(want)) => {
            cx.within(name, read, "ohm", percent(want, 10.0), source);
        }
        (read, want) => {
            let text = |r: Option<f64>| r.map_or("open".to_owned(), |r| format!("{r:.0} ohm"));
            cx.expect(name, text(read), &text(want), source);
        }
    }
    Ok(())
}

pub fn dead_battery(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const PLUG_1: &str = "verify_b153b.md PLUG-1";
        pulls_down(cx, "a5_rd", PlugPin::A5, Some(RD_OHM), PLUG_1).await?;
        pulls_down(cx, "b5", PlugPin::B5, None, PLUG_1).await?;
        supply_from_plug(cx).await?;
        cx.wait(Duration::from_millis(500)).await;
        let source = "verify_b153b.md PLUG-1 (starts) with PWR-2 (3.3 V)";
        cx.volts_in("3v3", Node::Rail3v3, percent(3.3, 2.0), source)
            .await?;
        Ok(())
    })
}

pub fn plug_cc(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const PLUG_2: &str = "verify_b153b.md PLUG-2";
        let port = UcpdPort::Ucpd2;
        let before = debug::ucpd(&cx.board()?.debug().ucpd(port).await?).role;
        cx.board()?.debug().ucpd_role(port, CcRole::Rd).await?;
        cx.wait(SETTLE).await;
        pulls_down(cx, "a5_sink", PlugPin::A5, Some(RD_OHM), PLUG_2).await?;
        pulls_down(cx, "b5_sink", PlugPin::B5, None, PLUG_2).await?;
        cx.board()?.debug().ucpd_role(port, CcRole::Rp3A0).await?;
        cx.wait(SETTLE).await;
        let ua = cx.jig().short_ua(Line::Plug(PlugPin::A5)).await?;
        cx.within("a5_source_3a", ua, "uA", percent(330.0, 8.0), PLUG_2);
        pulls_down(cx, "b5_source", PlugPin::B5, None, PLUG_2).await?;
        let before = before.unwrap_or(CcRole::Off);
        cx.board()?.debug().ucpd_role(port, before).await?;
        Ok(())
    })
}

pub fn plug_ra(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const PLUG_3: &str = "verify_b153b.md PLUG-3";
        let b5 = Line::Plug(PlugPin::B5);
        cx.jig().drive(Line::RaEnable, through_1k(3.3)).await?;
        cx.wait(SETTLE).await;
        let on = cx.jig().ohms(b5).await?;
        cx.expect("b5_has_ra", yes_no(on.is_some()), "yes", PLUG_3);
        if let Some(ohms) = on {
            cx.measured("b5_ra", ohms, "ohm");
        }
        cx.jig().drive(Line::RaEnable, Drive::Open).await?;
        cx.wait(SETTLE).await;
        pulls_down(cx, "b5_without_ra", PlugPin::B5, None, PLUG_3).await
    })
}

pub fn pd_source(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const PLUG_4: &str = "verify_b153b.md PLUG-4";
        const SOURCE_A: f64 = 3.0;
        let (at, pin) = (Connector::Plug, CcPin::Cc1);
        let source = pd::source(SOURCE_A, None);
        cx.board()?.plug().set_pd_source(source).await?;
        cx.jig().cc(at, pin, CcEnd::PdSink).await?;
        cx.wait(Duration::from_secs(2)).await;
        match cx.jig().pd_contract_volts().await? {
            Some(volts) => {
                let want = Some(VBUS_V);
                cx.within("contract", volts, "V", (want, want), PLUG_4);
            }
            None => {
                cx.expect("contract", "none", "5 V", PLUG_4);
            }
        }
        cx.volts("plug_vbus", Node::PlugVbus).await?;
        cx.jig().cc(at, pin, CcEnd::Open).await?;
        cx.board()?.plug().set_pd_source(PdSource::Off).await?;
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reset_rises_once() {
        assert_eq!(rise(&[0.0, 1.0, 2.1, 3.0], 2.0), Some((2, 0)));
    }

    #[test]
    fn a_glitch_before_the_rise_shows() {
        let glitch = [0.0, 2.5, 0.0, 0.0, 3.0];
        assert_eq!(rise(&glitch, 2.0), Some((1, 2)));
        assert_eq!(rise(&[0.0, 1.0], 2.0), None, "never high");
    }
}
