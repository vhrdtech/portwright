//! The switch and the meter of plug VBUS: VB, and the calibration of the meter: MCU-4.

use std::time::Duration;

use portwright_core::api::VbusMode;
use portwright_core::meter_calibration::{
    Calibration, CalibrationError, Point, Values, fit, measure_with,
};
use portwright_core::vbus::force_on;

use super::{SETTLE, TRACE_EVERY, Work, drop_between, settles_after_ms, through_1k, yes_no};
use crate::bringup::checks::note_calibration;
use crate::bringup::record::Record;
use crate::bringup::vbus_text;
use crate::hwtest::jig::{Connector, Drive, Line, Load, Node, Rail, Trace};
use crate::hwtest::{Cx, Halt, VBUS_V, around, at_most, percent};

/// Limit of the receptacle's supply while the plug is loaded with up to 2.5 A.
const LOAD_LIMIT_A: f64 = 3.0;

/// Load for the gain of the current reading.
const LOAD_A: f64 = 2.5;

/// Time an unloaded VBUS gets to go down.
const FALL: Duration = Duration::from_millis(500);

/// The supply of the receptacle at `volts` for a loaded plug, whose switch is off meanwhile.
async fn supply_load(cx: &Cx, volts: f64) -> Result<(), Halt> {
    let off = VbusMode::ForceOff;
    cx.board()?.plug().set_vbus_mode(off).await?;
    cx.supply(Connector::Receptacle, volts, LOAD_LIMIT_A)
        .await?;
    cx.wait(SETTLE).await;
    Ok(())
}

/// Switches plug VBUS on with a guard 5 % above `volts`.
async fn plug_on(cx: &Cx, volts: f64) -> Result<(), Halt> {
    let on = force_on(volts * 1.05);
    cx.board()?.plug().set_vbus_mode(on).await?;
    cx.wait(SETTLE).await;
    Ok(())
}

/// What the board says of its switch.
async fn state_is(cx: &mut Cx, name: &str, expected: &str, source: &str) -> Result<(), Halt> {
    let state = vbus_text(&cx.board()?.plug().vbus().await?);
    cx.expect(name, state, expected, source);
    Ok(())
}

pub fn switch(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const VB_1: &str = "verify_b153b.md VB-1";
        supply_load(cx, VBUS_V).await?;
        let rise = Trace {
            node: Node::PlugVbus,
            trigger: Node::PlugVbus,
            trigger_volts: 0.5,
            every: TRACE_EVERY,
            samples: 200,
        };
        cx.jig().trace_start(rise).await?;
        plug_on(cx, VBUS_V).await?;
        state_is(cx, "switch_on", "on", VB_1).await?;
        cx.jig().load(Rail::PlugVbus, Load::Amps(1.0)).await?;
        cx.wait(SETTLE).await;
        let drop = drop_between(cx, Node::ReceptacleVbus, Node::PlugVbus).await?;
        let provisional = "verify_b153b.md VB-1, provisional";
        cx.within("drop_at_1a", drop, "V", at_most(0.3), provisional);
        cx.volts("j702_5_on", Node::PlugVbusSense).await?;
        // without plug VBUS there is no trace, and the drop has said so
        if drop <= 0.3
            && let Some(ms) = settles_after_ms(&cx.jig().trace_read().await?, TRACE_EVERY)
        {
            cx.measured("rises_within", ms, "ms");
        }
        cx.jig().load(Rail::PlugVbus, Load::Ohms10k).await?;
        let off = VbusMode::ForceOff;
        cx.board()?.plug().set_vbus_mode(off).await?;
        cx.wait(FALL).await;
        cx.volts_in("plug_vbus_off", Node::PlugVbus, at_most(0.5), VB_1)
            .await?;
        cx.volts("j702_5_off", Node::PlugVbusSense).await?;
        cx.supply_as_host().await
    })
}

pub fn inhibit(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const VB_2: &str = "verify_b153b.md VB-2";
        let off = "verify_b153b.md VB-2 (off) with VB-1 (0.5 V)";
        plug_on(cx, VBUS_V).await?;
        cx.jig().load(Rail::PlugVbus, Load::Ohms10k).await?;
        cx.jig().drive(Line::Inhibit, through_1k(3.3)).await?;
        cx.wait(FALL).await;
        cx.volts_in("plug_vbus_inhibited", Node::PlugVbus, at_most(0.5), off)
            .await?;
        cx.jig().drive(Line::Inhibit, Drive::Open).await?;
        cx.wait(FALL).await;
        state_is(cx, "switch_after_release", "on", VB_2).await?;
        let drop = drop_between(cx, Node::ReceptacleVbus, Node::PlugVbus).await?;
        let source = "verify_b153b.md VB-2 (back on) with VB-1, provisional";
        cx.within("drop_after_release", drop, "V", at_most(0.3), source);
        Ok(())
    })
}

/// Current through the switch as the board's own meter has it, in A: out of the plug is positive.
async fn own_amps(cx: &Cx) -> Result<f64, Halt> {
    Ok(cx.board()?.meter().reading().await?.current.to_f64())
}

/// Feeds 1 A from the plug into the receptacle, through a switch that is on.
async fn feed_back(cx: &mut Cx) -> Result<(), Halt> {
    supply_load(cx, VBUS_V).await?;
    // the switch is on before the plug has a voltage of its own
    plug_on(cx, VBUS_V).await?;
    cx.supply(Connector::Plug, VBUS_V, LOAD_LIMIT_A).await?;
    cx.jig().supply(Connector::Receptacle, None).await?;
    let load = Load::Amps(1.0);
    cx.jig().load(Rail::ReceptacleVbus, load).await?;
    cx.wait(SETTLE).await;
    Ok(())
}

/// Ends [feed_back]: the receptacle's supply takes over again.
async fn feed_forward(cx: &Cx) -> Result<(), Halt> {
    cx.jig().load(Rail::ReceptacleVbus, Load::Off).await?;
    cx.supply_as_host().await?;
    Ok(cx.jig().supply(Connector::Plug, None).await?)
}

pub fn current(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const VB_3: &str = "verify_b153b.md VB-3";
        for volts in [VBUS_V, 20.0] {
            supply_load(cx, volts).await?;
            plug_on(cx, volts).await?;
            let zero = own_amps(cx).await?;
            cx.measured(&format!("reads_at_0a_{volts:.0}v"), zero, "A");
            cx.jig().load(Rail::PlugVbus, Load::Amps(LOAD_A)).await?;
            cx.wait(SETTLE).await;
            let loaded = own_amps(cx).await?;
            cx.measured(&format!("reads_at_2a5_{volts:.0}v"), loaded, "A");
            let gain = (loaded - zero) / LOAD_A;
            cx.measured(&format!("gain_{volts:.0}v"), gain, "");
            cx.jig().load(Rail::PlugVbus, Load::Off).await?;
        }
        feed_back(cx).await?;
        let back = own_amps(cx).await?;
        cx.within("reverse_1a", back, "A", at_most(0.0), VB_3);
        feed_forward(cx).await
    })
}

pub fn plug_volts(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        for volts in [VBUS_V, 20.0] {
            supply_load(cx, volts).await?;
            plug_on(cx, volts).await?;
            let meter = cx.jig().volts(Node::PlugVbus).await?;
            let own = cx.board()?.meter().vbus_plug().await?.to_f64();
            cx.measured(&format!("j501_vbus_{volts:.0}v"), meter, "V");
            cx.measured(&format!("board_reads_{volts:.0}v"), own, "V");
            let percent = (own / meter - 1.0) * 100.0;
            cx.measured(&format!("error_{volts:.0}v"), percent, "%");
        }
        // down with the switch off, as it came up
        supply_load(cx, VBUS_V).await?;
        cx.supply_as_host().await
    })
}

pub fn reverse_power(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        let boots = cx.board()?.device().boot_count().await?;
        feed_back(cx).await?;
        cx.volts("j401_vbus_at_1a", Node::ReceptacleVbus).await?;
        // the board feeds itself from the same path: it runs on when VBUS is there
        super::runs_on(cx, boots, "verify_b153b.md VB-6, VBUS is there").await?;
        feed_forward(cx).await
    })
}

/// One point of the calibration, with the plug on at `volts`.
async fn point(cx: &Cx, board: &str, volts: f64, load: Load) -> Result<Point, Halt> {
    let jig = cx.jig();
    jig.load(Rail::PlugVbus, load).await?;
    cx.wait(SETTLE).await;
    let mut reference = Values {
        vbus_in_v: jig.volts(Node::ReceptacleVbus).await?,
        plug_v: jig.volts(Node::PlugVbus).await?,
        // without a load nothing flows: what the jig reads then is its own offset
        current_a: 0.0,
    };
    if let Load::Amps(asked) = load {
        reference.current_a = jig.plug_amps().await?;
        if reference.current_a < asked / 2.0 {
            let why = format!(
                "a load of {asked} A takes {:.2} A, with {:.1} V on the plug",
                reference.current_a, reference.plug_v
            );
            // without VBUS there is nothing to load
            let is_board = reference.plug_v < volts / 2.0;
            return Err(if is_board {
                Halt::Board(why)
            } else {
                Halt::Bench(why)
            });
        }
    }
    let meter = cx.board()?.meter();
    let nominal = measure_with(&meter, |time| cx.wait(time)).await?;
    Ok(Point {
        board: board.to_owned(),
        reference,
        nominal,
    })
}

/// Why the points give no constants. Only a wrong supply voltage is the jig's.
fn no_fit(e: CalibrationError) -> Halt {
    match e {
        CalibrationError::NoZero | CalibrationError::NoHighZero(_) => {
            Halt::Bench(format!("the supply is not at 5 or 20 V: {e}"))
        }
        // the texts of these two are for a file of points, which nobody has here
        CalibrationError::Outliers(all) => {
            let off: Vec<String> = all
                .iter()
                .map(|o| format!("{} {:+.3} {}", o.quantity, o.error, o.unit))
                .collect();
            let off = off.join(", ");
            Halt::Board(format!("the meter's readings are not on one line: {off}"))
        }
        CalibrationError::Limits(needed) => Halt::Board(format!(
            "the meter is off by more than a calibration corrects: {needed:?}"
        )),
        _ => Halt::Board(format!("no calibration: {e}")),
    }
}

/// The board's reading of its receptacle's VBUS, against the jig's.
async fn receptacle_is_right(cx: &mut Cx, volts: f64) -> Result<(), Halt> {
    let meter = cx.jig().volts(Node::ReceptacleVbus).await?;
    let own = cx.board()?.meter().reading().await?.vbus_in.to_f64();
    let name = format!("j401_reads_{volts:.0}v");
    let source = "verify_b153b.md RCPT-2, after calibration";
    cx.within(&name, own, "V", percent(meter, 1.0), source);
    Ok(())
}

/// The board's reading of the plug's VBUS, against the jig's.
async fn plug_is_right(cx: &mut Cx, volts: f64) -> Result<(), Halt> {
    let meter = cx.jig().volts(Node::PlugVbus).await?;
    let own = cx.board()?.meter().vbus_plug().await?.to_f64();
    let name = format!("j501_reads_{volts:.0}v");
    let source = "verify_b153b.md VB-4, after calibration";
    cx.within(&name, own, "V", percent(meter, 1.0), source);
    Ok(())
}

pub fn calibrate(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        let board = cx.board()?.device().uid().await?;
        let mut points = Vec::new();
        for volts in [VBUS_V, 20.0] {
            supply_load(cx, volts).await?;
            plug_on(cx, volts).await?;
            for load in [Load::Off, Load::Amps(LOAD_A)] {
                points.push(point(cx, &board, volts, load).await?);
            }
            cx.jig().load(Rail::PlugVbus, Load::Off).await?;
        }
        let constants = Calibration::to_api(Some(fit(&points).map_err(no_fit)?.calibration));
        note_calibration(cx, &constants);
        // a board that is tested again has a calibration already
        let replace = true;
        cx.board()?
            .meter()
            .store_calibration(constants.clone(), replace)
            .await?;
        supply_load(cx, VBUS_V).await?;
        cx.power_up().await?;
        let is_kept = cx.board()?.meter().calibration().await? == constants;
        let source = "verify_b153b.md MCU-4";
        cx.expect("reads_back", yes_no(is_kept), "yes", source);

        for volts in [VBUS_V, 9.0, 15.0] {
            supply_load(cx, volts).await?;
            receptacle_is_right(cx, volts).await?;
        }
        for volts in [20.0, VBUS_V] {
            supply_load(cx, volts).await?;
            plug_on(cx, volts).await?;
            plug_is_right(cx, volts).await?;
            if volts > VBUS_V {
                receptacle_is_right(cx, volts).await?;
            }
        }
        // still 5 V with the plug on
        cx.jig().load(Rail::PlugVbus, Load::Amps(1.0)).await?;
        cx.wait(SETTLE).await;
        let meter = cx.jig().plug_amps().await?;
        let own = own_amps(cx).await?;
        let source = "FEATURES.md FW-9: within 20 mA at 1 A";
        cx.within("reads_1a", own, "A", around(meter, 0.02), source);
        cx.jig().load(Rail::PlugVbus, Load::Off).await?;
        cx.supply_as_host().await
    })
}
