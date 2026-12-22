//! VIO and the plug's SBU lines: SBU.

use std::time::Duration;

use portwright_core::api::Orientation;
use portwright_core::levels::Side;
use portwright_core::ww_i2c::I2cAddress;

use super::{SETTLE, Work, at_volts, drive_pin, level_name, receives, through_1k};
use crate::bringup::checks::channel;
use crate::bringup::record::Record;
use crate::hwtest::jig::{Drive, I2cTarget, Line, Load, Node, PlugPin, Rail};
use crate::hwtest::{Cx, Halt, around, at_least, at_most, percent};

/// The lines in the order of `gpio[0]`, with their ADC channels.
const LINES: [(u32, PlugPin, &str); 2] = [(0, PlugPin::A8, "sbu1"), (1, PlugPin::B8, "sbu2")];

pub fn charge_pump(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        cx.board()?.vio().set_volts(3.3).await?;
        cx.wait(SETTLE).await;
        let range = (Some(5.4), Some(6.0));
        let source = "verify_b153b.md SBU-1";
        cx.volts_in("tp904_running", Node::ChargePump, range, source)
            .await?;
        cx.board()?.vio().set_volts(0.0).await?;
        cx.wait(Duration::from_secs(1)).await;
        cx.volts("tp904_stopped", Node::ChargePump).await?;
        Ok(())
    })
}

pub fn vio(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const SBU_2: &str = "verify_b153b.md SBU-2";
        const PROVISIONAL: &str = "verify_b153b.md SBU-2, provisional";
        /// The load step, both ways.
        const LOAD_A: f64 = 0.02;
        for volts in [1.2, 1.8, 3.3] {
            cx.board()?.vio().set_volts(volts).await?;
            cx.wait(SETTLE).await;
            let at = at_volts(volts);
            let name = format!("tp903_{at}");
            let free = cx
                .volts_in(&name, Node::Vio, percent(volts, 2.0), SBU_2)
                .await?;
            for (amps, way) in [(LOAD_A, "loaded"), (-LOAD_A, "fed")] {
                cx.jig().load(Rail::Vio, Load::Amps(amps)).await?;
                cx.wait(SETTLE).await;
                let moved = (cx.jig().volts(Node::Vio).await? - free).abs();
                let name = format!("moves_{way}_{at}");
                cx.within(&name, moved, "V", at_most(0.05), PROVISIONAL);
            }
            cx.jig().load(Rail::Vio, Load::Off).await?;
        }
        cx.board()?.vio().set_volts(0.0).await?;
        cx.wait(Duration::from_millis(500)).await;
        cx.volts_in("tp903_off", Node::Vio, at_most(0.1), SBU_2)
            .await?;
        Ok(())
    })
}

pub fn push_pull(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const SBU_3: &str = "verify_b153b.md SBU-3";
        /// What the jig draws from a high line and feeds into a low one.
        const LOAD_MA: f64 = 1.0;
        for volts in [1.2, 1.8, 3.3] {
            cx.board()?.vio().set_volts(volts).await?;
            for (pin, contact, name) in LINES {
                let line = Line::Plug(contact);
                for is_high in [true, false] {
                    drive_pin(cx, Side::Plug, pin, is_high).await?;
                    let load = if is_high { LOAD_MA } else { -LOAD_MA };
                    cx.jig().drive(line, Drive::DrawMa(load)).await?;
                    cx.wait(SETTLE).await;
                    let vio = cx.jig().volts(Node::Vio).await?;
                    let range = if is_high {
                        around(vio, 0.1)
                    } else {
                        at_most(0.2)
                    };
                    let level = level_name(is_high);
                    let value = format!("{name}_{level}_{}", at_volts(volts));
                    cx.volts_in(&value, Node::Line(line), range, SBU_3).await?;
                    cx.jig().drive(line, Drive::Open).await?;
                }
                receives(cx, (Side::Plug, pin), (line, name), volts, SBU_3).await?;
            }
            // VIO changes with nothing on the lines
            cx.board()?.sbu().release().await?;
        }
        Ok(())
    })
}

pub fn i2c(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const SBU_4: &str = "verify_b153b.md SBU-4";
        const FAST_HZ: u32 = 400_000;
        /// Any address and byte do: the byte has edges both ways.
        const ADDRESS: u8 = 0x50;
        const BYTE: u8 = 0xA5;
        let address = I2cAddress::seven(ADDRESS)
            .ok_or_else(|| Halt::Bench(format!("{ADDRESS:#04x} is no I2C address")))?;
        for volts in [1.8, 3.3] {
            for (way, name) in [
                (Orientation::Normal, "native"),
                (Orientation::Swapped, "flipped"),
            ] {
                let target = I2cTarget {
                    address: ADDRESS,
                    byte: BYTE,
                    is_swapped: way == Orientation::Swapped,
                };
                let d = cx.board()?;
                d.vio().set_volts(volts).await?;
                d.sbu().set_pullups(true).await?;
                d.plug().set_orientation(way).await?;
                cx.jig().i2c_target(Some(target)).await?;
                let bus = d.i2c(Side::Plug);
                bus.master(FAST_HZ).await?;
                cx.wait(SETTLE).await;
                let read = bus.read(address, &[0], 1).await;
                let read = match read {
                    Ok(bytes) => format!("{bytes:02x?}"),
                    Err(e) if e.device_kind().is_some() => e.to_string(),
                    Err(e) => return Err(e.into()),
                };
                d.sbu().release().await?;
                let want = format!("{:02x?}", [BYTE]);
                let value = format!("{name}_{}", at_volts(volts));
                cx.expect(&value, read, &want, SBU_4);
                cx.jig().i2c_target(None).await?;
            }
        }
        Ok(())
    })
}

pub fn pull_ups(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const SBU_5: &str = "verify_b153b.md SBU-5";
        const DRAW_MA: f64 = 1.0;
        cx.board()?.vio().set_volts(3.3).await?;
        cx.board()?.sbu().set_pullups(true).await?;
        for (_, contact, name) in LINES {
            let line = Line::Plug(contact);
            cx.jig().drive(line, Drive::DrawMa(DRAW_MA)).await?;
            cx.wait(SETTLE).await;
            let drop = super::drop_between(cx, Node::Vio, Node::Line(line)).await?;
            let ohms = drop / (DRAW_MA / 1e3);
            let value = format!("{name}_pull_up");
            cx.within(&value, ohms, "ohm", percent(2_200.0, 10.0), SBU_5);
            cx.jig().drive(line, Drive::Open).await?;
        }
        cx.board()?.sbu().set_pullups(false).await?;
        for (_, contact, name) in LINES {
            let line = Line::Plug(contact);
            let weak = Drive::Source {
                volts: 3.3,
                ohms: 100e3,
            };
            cx.jig().drive(line, weak).await?;
            cx.wait(SETTLE).await;
            let source = "verify_b153b.md SBU-5 with PLUG-6 (3.2 V)";
            let value = format!("{name}_off");
            cx.volts_in(&value, Node::Line(line), at_least(3.2), source)
                .await?;
            cx.jig().drive(line, Drive::Open).await?;
        }
        Ok(())
    })
}

pub fn adc(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        cx.board()?.vio().set_volts(3.3).await?;
        for (_, contact, name) in LINES {
            let line = Line::Plug(contact);
            for volts in [0.5, 1.5] {
                cx.jig().drive(line, through_1k(volts)).await?;
                cx.wait(SETTLE).await;
                let meter = cx.jig().volts(Node::Line(line)).await?;
                let own = channel(cx.board()?, name).await?;
                let value = format!("{name}_{}", at_volts(volts));
                let source = "verify_b153b.md SBU-6, against the jig's meter";
                cx.within(&value, own, "V", around(meter, 0.02), source);
            }
            cx.jig().drive(line, Drive::Open).await?;
        }
        Ok(())
    })
}
