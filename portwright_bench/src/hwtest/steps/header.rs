//! The header: HDR.

use std::time::Duration;

use portwright_core::api::{GpioPort, McuPin, PinMode, VbusMode};
use portwright_core::levels::Side;
use portwright_core::vbus::force_on;
use portwright_core::ww_gpio::{Level, Mode};

use super::{
    SETTLE, TRACE_EVERY, Work, at_volts, drive_pin, drop_between, level_name, receives,
    settles_after_ms, through_1k, yes_no,
};
use crate::bringup::checks::channel;
use crate::bringup::record::Record;
use crate::hwtest::jig::{Connector, Drive, Line, Load, Node, Rail, RelayTest, Trace};
use crate::hwtest::{Cx, Halt, RUN_LIMIT_A, VBUS_V, around, at_most};

const HDR_1: &str = "verify_b153b.md HDR-1";

/// Drives header line `h` both ways at `volts`, and leaves it analog.
async fn line_works(cx: &mut Cx, h: u8, volts: f64) -> Result<(), Halt> {
    let (line, pin, name) = (Line::Header(h), u32::from(h), format!("h{h}"));
    for is_high in [true, false] {
        drive_pin(cx, Side::Header, pin, is_high).await?;
        cx.wait(SETTLE).await;
        let level = level_name(is_high);
        let value = format!("{name}_{level}_{}", at_volts(volts));
        cx.volts(&value, Node::Line(line)).await?;
    }
    receives(cx, (Side::Header, pin), (line, &name), volts, HDR_1).await?;
    let bank = cx.board()?.gpio(Side::Header);
    Ok(bank.set_mode(pin, Mode::Analog, None).await?)
}

pub fn lines(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        for volts in [1.8, 3.3] {
            cx.board()?.vio().set_volts(volts).await?;
            for h in 1..=3 {
                line_works(cx, h, volts).await?;
            }
        }
        line_works(cx, 0, 3.3).await?;
        let line = Line::Header(0);
        for volts in [1.0, 2.5] {
            cx.jig().drive(line, through_1k(volts)).await?;
            cx.wait(SETTLE).await;
            let meter = cx.jig().volts(Node::Line(line)).await?;
            let own = channel(cx.board()?, "h0").await?;
            let name = format!("h0_adc_{}", at_volts(volts));
            let source = "verify_b153b.md HDR-1, against the jig's meter";
            cx.within(&name, own, "V", around(meter, 0.02), source);
        }
        cx.jig().drive(line, Drive::Open).await?;
        Ok(())
    })
}

pub fn line_faults(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const HDR_2: &str = "verify_b153b.md HDR-2";
        const PULSE: Duration = Duration::from_millis(100);
        for h in 0..=3 {
            for (volts, sign) in [(20.0, "plus"), (-20.0, "minus")] {
                let ma = cx.jig().fault_pulse(h, volts, PULSE).await?.abs();
                let name = format!("h{h}_{sign}_20v");
                if h == 0 {
                    cx.measured(&name, ma, "mA");
                } else {
                    let range = (Some(9.0), Some(11.5));
                    cx.within(&name, ma, "mA", range, HDR_2);
                }
            }
        }
        Ok(())
    })
}

pub fn unpowered(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const HDR_3: &str = "verify_b153b.md HDR-3";
        for h in 0..=3 {
            let line = Line::Header(h);
            cx.jig().drive(line, through_1k(3.3)).await?;
            cx.wait(SETTLE).await;
            let name = format!("3v3_from_h{h}");
            cx.volts_in(&name, Node::Rail3v3, at_most(0.3), HDR_3)
                .await?;
            cx.jig().drive(line, Drive::Open).await?;
        }
        Ok(())
    })
}

/// Switches the header's VBUS on and off with `volts` at the receptacle.
async fn switch_at(cx: &mut Cx, volts: f64) -> Result<(), Halt> {
    const HDR_5: &str = "verify_b153b.md HDR-5";
    let at = format!("{volts:.0}v");
    let gate = Trace {
        node: Node::HeaderGate,
        trigger: Node::HeaderVbus,
        trigger_volts: 0.5,
        every: TRACE_EVERY,
        samples: 200,
    };
    cx.jig().load(Rail::HeaderVbus, Load::Amps(0.1)).await?;
    cx.jig().trace_start(gate).await?;
    // 5 % above the supply: the board's guard stays out of it
    let on = force_on(volts * 1.05);
    cx.board()?.header().set_vbus_sw_mode(on).await?;
    cx.wait(SETTLE).await;
    let drop = drop_between(cx, Node::ReceptacleVbus, Node::HeaderVbus).await?;
    cx.within(&format!("drop_{at}"), drop, "V", at_most(0.2), HDR_5);
    let vgs = drop_between(cx, Node::ReceptacleVbus, Node::HeaderGate).await?;
    let range = (Some(4.0), Some(5.4));
    cx.within(&format!("vgs_on_{at}"), vgs, "V", range, HDR_5);
    // without the header's VBUS there is no trace, and the drop has said so
    if drop <= 0.2
        && let Some(ms) = settles_after_ms(&cx.jig().trace_read().await?, TRACE_EVERY)
    {
        cx.measured(&format!("gate_settles_after_{at}"), ms, "ms");
    }
    let off = VbusMode::ForceOff;
    cx.board()?.header().set_vbus_sw_mode(off).await?;
    cx.jig().load(Rail::HeaderVbus, Load::Ohms10k).await?;
    cx.wait(Duration::from_millis(500)).await;
    cx.volts_in(&format!("off_{at}"), Node::HeaderVbus, at_most(0.5), HDR_5)
        .await?;
    let vgs = drop_between(cx, Node::ReceptacleVbus, Node::HeaderGate).await?;
    cx.within(&format!("vgs_off_{at}"), vgs, "V", at_most(0.5), HDR_5);
    Ok(())
}

pub fn header_vbus(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        switch_at(cx, VBUS_V).await?;
        cx.supply(Connector::Receptacle, 20.0, RUN_LIMIT_A).await?;
        cx.wait(SETTLE).await;
        switch_at(cx, 20.0).await?;
        cx.supply_as_host().await
    })
}

pub fn pd_io(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const HDR_6: &str = "verify_b153b.md HDR-6";
        const PA1: McuPin = McuPin {
            port: GpioPort::A,
            pin: 1,
        };
        for is_high in [true, false] {
            let level = if is_high { Level::High } else { Level::Low };
            let debug = cx.board()?.debug();
            debug.pin_set(PA1, PinMode::PushPull, Some(level)).await?;
            cx.wait(SETTLE).await;
            let name = format!("j702_1_{}", level_name(is_high));
            cx.volts(&name, Node::Line(Line::PdIo)).await?;
        }
        let debug = cx.board()?.debug();
        debug.pin_set(PA1, PinMode::Input, None).await?;
        for is_high in [true, false] {
            let volts = if is_high { 3.3 } else { 0.0 };
            cx.jig().drive(Line::PdIo, through_1k(volts)).await?;
            cx.wait(SETTLE).await;
            let read = cx.board()?.debug().pin_get(PA1).await?.input;
            let level = level_name(is_high);
            let name = format!("pa1_reads_{level}");
            cx.expect(&name, level_name(read), level, HDR_6);
        }
        cx.jig().drive(Line::PdIo, Drive::Open).await?;
        let debug = cx.board()?.debug();
        debug.pin_set(PA1, PinMode::Analog, None).await?;
        Ok(())
    })
}

/// Resistance above which the relay counts as open (verify_b153b.md HDR-4), in ohm.
const RELAY_OPEN_OHM: f64 = 1e6;

pub(super) async fn is_relay_open(cx: &Cx) -> Result<bool, Halt> {
    let ohms = cx.jig().relay_ohms(RelayTest::Open).await?;
    Ok(ohms.is_none_or(|r| r > RELAY_OPEN_OHM))
}

pub fn relay(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const HDR_4: &str = "verify_b153b.md HDR-4";
        cx.board()?.header().set_relay(true).await?;
        let on = cx.jig().relay_ohms(RelayTest::Closed).await?;
        cx.expect("conducts_when_on", yes_no(on.is_some()), "yes", HDR_4);
        if let Some(ohms) = on {
            cx.measured("on_resistance", ohms, "ohm");
        }
        cx.board()?.header().set_relay(false).await?;
        let open = is_relay_open(cx).await?;
        cx.expect("above_1_megohm_when_off", yes_no(open), "yes", HDR_4);
        Ok(())
    })
}
