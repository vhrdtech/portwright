//! What each step of [super::catalog] does, by part of the board. A step leaves its values in the [Cx] as it reads
//! them, so one that ends early keeps those it had. The run puts the jig and the board back after it.

mod boot;
mod header;
mod power;
mod sbu;
mod usb;
mod vbus;

pub use boot::*;
pub use header::*;
pub use power::*;
pub use sbu::*;
pub use usb::*;
pub use vbus::*;

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use portwright_core::levels::Side;
use portwright_core::pin_watch::{Edges, PinChange};
use portwright_core::ww_gpio::{Level, Mode};

use super::jig::{Drive, Line, Node};
use super::{Cx, Halt};
use crate::bringup::record::Record;

/// The future of one step.
pub type Work<'c> = Pin<Box<dyn Future<Output = Result<(), Halt>> + 'c>>;

/// Time a switched supply or line gets before it is read: longer than one update of the board's ADC (15 ms).
const SETTLE: Duration = Duration::from_millis(100);

/// The jig's resistor in front of a line it drives.
const SERIES_OHM: f64 = 1_000.0;

/// How often a rail is sampled while it rises.
const TRACE_EVERY: Duration = Duration::from_micros(100);

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn level_name(is_high: bool) -> &'static str {
    if is_high { "high" } else { "low" }
}

/// `1v8`
fn at_volts(volts: f64) -> String {
    format!("{volts:.1}").replace('.', "v")
}

/// `volts` on a line through 1 kohm.
fn through_1k(volts: f64) -> Drive {
    Drive::Source {
        volts,
        ohms: SERIES_OHM,
    }
}

/// Makes `pin` of a bank drive `is_high`.
async fn drive_pin(cx: &Cx, side: Side, pin: u32, is_high: bool) -> Result<(), Halt> {
    let level = if is_high { Level::High } else { Level::Low };
    let bank = cx.board()?.gpio(side);
    bank.set_mode(pin, Mode::PushPullOutput, Some(level))
        .await?;
    Ok(())
}

/// Drives `line` from the jig to 0 V and to `volts`; `pin` of the bank must read both.
async fn receives(
    cx: &mut Cx,
    (side, pin): (Side, u32),
    (line, name): (Line, &str),
    volts: f64,
    source: &str,
) -> Result<(), Halt> {
    // the pin listens before the jig drives: two drivers never meet
    cx.board()?
        .gpio(side)
        .set_mode(pin, Mode::Input, None)
        .await?;
    // low before the watch starts, so that a floating pin adds no edges
    cx.jig().drive(line, through_1k(0.0)).await?;
    cx.wait(SETTLE).await;
    let pins = [(side, pin)];
    let mut watch = cx.board()?.watch_pins(&pins, Edges::Both).await?;
    for is_high in [true, false] {
        let v = if is_high { volts } else { 0.0 };
        cx.jig().drive(line, through_1k(v)).await?;
        cx.wait(SETTLE).await;
        let read = cx.board()?.gpio(side).input_level(pin).await?.is_high();
        let level = level_name(is_high);
        let value = format!("{name}_reads_{level}_{}", at_volts(volts));
        cx.expect(&value, level_name(read), level, source);
    }
    // the board sent the edges before its last answer
    let mut edges = Vec::new();
    while let Ok(Some(event)) = watch.try_recv_event() {
        edges.push(match event.change {
            PinChange::Edge {
                is_rising: true, ..
            } => "rising",
            PinChange::Edge { .. } => "falling",
            PinChange::Lost(_) => "lost",
            PinChange::Ended => "ended",
        });
    }
    let value = format!("{name}_edges_{}", at_volts(volts));
    cx.expect(&value, edges.join(" "), "rising falling", source);
    cx.jig().drive(line, Drive::Open).await?;
    Ok(())
}

/// Time from the first sample until a trace stays within 10 % of its whole way from its last one, in ms.
fn settles_after_ms(samples: &[f64], every: Duration) -> Option<f64> {
    let (first, last) = (samples.first()?, samples.last()?);
    let near = (last - first).abs() / 10.0;
    let settled = samples
        .iter()
        .rposition(|v| (v - last).abs() > near)
        .map_or(0, |n| n + 1);
    Some(settled as f64 * every.as_secs_f64() * 1e3)
}

/// Whether the board still answers without a restart since it had `boots`.
async fn runs_on(cx: &mut Cx, boots: u32, source: &str) -> Result<(), Halt> {
    let now = cx.board()?.device().boot_count().await?;
    cx.expect("keeps_running", yes_no(now == boots), "yes", source);
    Ok(())
}

/// How much less there is on `to` than on `from`, in V.
async fn drop_between(cx: &Cx, from: Node, to: Node) -> Result<f64, Halt> {
    let from = cx.jig().volts(from).await?;
    let to = cx.jig().volts(to).await?;
    Ok(from - to)
}

#[cfg(test)]
mod tests {
    use super::*;

    const EVERY: Duration = Duration::from_millis(1);

    #[test]
    fn a_ramp_settles_where_it_stays_near_its_end() {
        let ramp = [0.0, 2.0, 4.0, 4.6, 5.0, 5.0];
        assert_eq!(settles_after_ms(&ramp, EVERY), Some(3.0), "rising");
        let gate = [5.0, 4.0, 1.0, 0.1, 0.0];
        assert_eq!(settles_after_ms(&gate, EVERY), Some(3.0), "falling");
    }

    #[test]
    fn a_dip_before_the_end_counts() {
        let dip = [0.0, 5.0, 5.0, 2.0, 5.0];
        assert_eq!(settles_after_ms(&dip, EVERY), Some(4.0));
    }

    #[test]
    fn a_flat_trace_has_settled_and_an_empty_one_says_nothing() {
        assert_eq!(settles_after_ms(&[1.0, 1.0], EVERY), Some(0.0));
        assert_eq!(settles_after_ms(&[], EVERY), None);
    }
}
