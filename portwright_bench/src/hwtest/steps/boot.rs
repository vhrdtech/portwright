//! Firmware, boot button, reset, LEDs and inputs: MCU, UI, SYS-1, PLUG-6.

use std::time::Duration;

use portwright_core::any_line::AnyLine;
use portwright_core::api::{Led, LedMode};
use portwright_core::first_flash::{BootButton, BootButtonChoice, first_flash};
use portwright_core::variant::VariantChange;
use portwright_core::vbus::{DEFAULT_MAX_VOLTAGE_V, force_on};

use super::header::is_relay_open;
use super::{SETTLE, Work, runs_on, through_1k, yes_no};
use crate::bringup::checks::channel;
use crate::bringup::record::Record;
use crate::hwtest::jig::{
    CcEnd, CcPin, Colour, Connector, Drive, Line, Load, Node, PlugPin, Rail, UsbPlace,
};
use crate::hwtest::{Cx, Halt, Range, Seen, at_least, at_most};

const MCU_1: &str = "verify_b153b.md MCU-1";

pub fn firmware(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        cx.supply_as_host().await?;
        cx.volts("j401_cc1", Node::Line(Line::ReceptacleCc1))
            .await?;
        let boards = cx.rig.boards();
        let image = cx.image.clone();
        let written = match cx.wait_for_board().await? {
            Some(Seen::Bootloader(rom)) => {
                cx.expect("bootloader_behind_the_hub", "yes", "yes", MCU_1);
                cx.serial = Some(rom.serial.clone());
                let set = BootButtonChoice::Set;
                let r = first_flash(&boards, &rom, &image, set, |_, _, _| {}).await?;
                let is_set = r.button.boot_button != BootButton::Skipped;
                let source = "verify_b153b.md MCU-2, option bytes";
                cx.expect("boot_button_option_set", yes_no(is_set), "yes", source);
                cx.measured("flash_seconds", r.seconds, "s");
                r.new
            }
            // it was here before
            Some(Seen::Firmware(entry)) => {
                cx.noted("bootloader_behind_the_hub", "not seen: it has a firmware");
                cx.serial = Some(entry.serial.clone());
                let link = AnyLine::open_entry(*entry).await?;
                // the tester names the image: it may be either variant
                let change = VariantChange::Allow;
                let r = link
                    .update_firmware(&boards, &image, change, |_, _, _| {})
                    .await?;
                cx.measured("flash_seconds", r.seconds, "s");
                r.new
            }
            None => {
                cx.expect("bootloader_behind_the_hub", "no", "yes", MCU_1);
                return Ok(());
            }
        };
        cx.connect().await?;
        let runs = cx.board()?.device().firmware_version().await?;
        cx.expect("firmware", runs.to_string(), &written.to_string(), MCU_1);
        let revision = cx.board()?.device().board().await?;
        let revision = revision.revision.as_str().trim().to_owned();
        cx.expect("revision", revision, "B", "AGENTS.md: rev B only");
        Ok(())
    })
}

/// How long NRST is held low.
const RESET_PULSE: Duration = Duration::from_millis(100);

/// Restarts the board by its reset line, the link to it closed.
async fn pulse_reset(cx: &mut Cx) -> Result<(), Halt> {
    cx.close().await;
    cx.jig().hold_reset(true).await?;
    cx.wait(RESET_PULSE).await;
    Ok(cx.jig().hold_reset(false).await?)
}

pub fn boot_button(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const MCU_2: &str = "verify_b153b.md MCU-2";
        cx.jig().hold_button(true).await?;
        pulse_reset(cx).await?;
        let is_rom = cx.wait_for_rom().await?.is_some();
        cx.expect("held_starts_the_bootloader", yes_no(is_rom), "yes", MCU_2);
        cx.jig().hold_button(false).await?;
        cx.jig().slide_switch(true).await?;
        pulse_reset(cx).await?;
        cx.connect().await?;
        cx.expect("released_starts_the_firmware", "yes", "yes", MCU_2);
        Ok(())
    })
}

pub fn reset_line(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const MCU_3: &str = "verify_b153b.md MCU-3";
        let boots = cx.board()?.device().boot_count().await?;
        cx.board()?.header().set_relay(true).await?;
        let set = cx.board()?.header().relay().await?;
        cx.expect("relay_output_before", yes_no(set), "yes", MCU_3);
        pulse_reset(cx).await?;
        cx.connect().await?;
        let set = cx.board()?.header().relay().await?;
        cx.expect("relay_output_after", yes_no(set), "no", MCU_3);
        let open = is_relay_open(cx).await?;
        cx.expect("relay_open_after", yes_no(open), "yes", MCU_3);
        let now = cx.board()?.device().boot_count().await?;
        let one_more = Some(f64::from(boots.saturating_add(1)));
        let source = "ww_firmware_info LastReset::boot_count";
        let now = f64::from(now);
        cx.within("boot_count", now, "", (one_more, one_more), source);
        let reset = cx.board()?.device().last_reset().await?;
        cx.noted("last_reset", format!("{:?}", reset.cause));
        Ok(())
    })
}

/// The brighter of the two colours.
fn brighter(c: Colour) -> &'static str {
    if c.red > c.green { "red" } else { "green" }
}

pub fn leds(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const UI_1: &str = "verify_b153b.md UI-1";
        let (on, off) = (LedMode::On, LedMode::Off);
        for (name, power, status) in [("red", on, off), ("green", off, on), ("dark", off, off)] {
            let debug = cx.board()?.debug();
            debug.led_set(Led::Power, power).await?;
            debug.led_set(Led::Status, status).await?;
            cx.wait(SETTLE).await;
            let seen = cx.jig().colour().await?;
            cx.measured(&format!("{name}_reads_red"), seen.red, "");
            cx.measured(&format!("{name}_reads_green"), seen.green, "");
            if name != "dark" {
                cx.expect(&format!("{name}_looks"), brighter(seen), name, UI_1);
            }
        }
        Ok(())
    })
}

pub fn button_and_switch(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const UI_2: &str = "verify_b153b.md UI-2";
        const SWITCH_V: f64 = 3.265;
        const BUTTON_V: f64 = 2.4;
        let released_on: Range = (Some(BUTTON_V), Some(SWITCH_V));
        for (name, is_on, is_held, range) in [
            ("switch_off", false, false, at_least(SWITCH_V)),
            ("switch_off_pressed", false, true, at_most(BUTTON_V)),
            ("switch_on_pressed", true, true, at_most(BUTTON_V)),
            ("switch_on", true, false, released_on),
        ] {
            cx.jig().slide_switch(is_on).await?;
            cx.jig().hold_button(is_held).await?;
            cx.wait(SETTLE).await;
            let v = channel(cx.board()?, "button").await?;
            cx.within(name, v, "V", range, UI_2);
        }
        Ok(())
    })
}

/// 3.3 V on every signal of the plug in turn, through 100 kohm: what pulls more than about 3 uA shows.
async fn plug_is_released(cx: &mut Cx, pins: &[PlugPin], source: &str) -> Result<(), Halt> {
    for pin in pins {
        let line = Line::Plug(*pin);
        let weak = Drive::Source {
            volts: 3.3,
            ohms: 100e3,
        };
        cx.jig().drive(line, weak).await?;
        cx.wait(SETTLE).await;
        let name = format!("{}_released", pin.name());
        cx.volts_in(&name, Node::Line(line), at_least(3.2), source)
            .await?;
        cx.jig().drive(line, Drive::Open).await?;
    }
    Ok(())
}

pub fn reset_state(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        const SYS_1: &str = "verify_b153b.md SYS-1";
        let plug_port = format!("{}.2", cx.hub_path()?);
        // everything on, so that only the reset can have switched it off
        let d = cx.board()?;
        let on = force_on(DEFAULT_MAX_VOLTAGE_V);
        d.plug().set_vbus_mode(on.clone()).await?;
        d.header().set_vbus_sw_mode(on).await?;
        d.header().set_relay(true).await?;
        d.vio().set_volts(3.3).await?;
        cx.close().await;
        cx.jig().load(Rail::PlugVbus, Load::Ohms10k).await?;
        cx.jig().load(Rail::HeaderVbus, Load::Ohms10k).await?;
        cx.jig().hold_reset(true).await?;
        cx.wait(Duration::from_millis(500)).await;
        let off = "verify_b153b.md SYS-1 (off) with VB-1 and HDR-5 (0.5 V)";
        cx.volts_in("plug_vbus", Node::PlugVbus, at_most(0.5), off)
            .await?;
        cx.volts_in("header_vbus", Node::HeaderVbus, at_most(0.5), off)
            .await?;
        cx.volts_in("vio", Node::Vio, at_most(0.1), SYS_1).await?;
        let open = is_relay_open(cx).await?;
        cx.expect("relay_open", yes_no(open), "yes", SYS_1);
        cx.jig().usb_device(UsbPlace::Plug).await?;
        let there = cx.wait_at(&plug_port, true).await?.is_some();
        cx.expect("usb_data_on_the_plug", yes_no(there), "yes", SYS_1);
        let sbu = [PlugPin::A8, PlugPin::B8];
        plug_is_released(cx, &sbu, "verify_b153b.md SYS-1 with PLUG-6").await
    })
}

pub fn plug_released(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        cx.close().await;
        cx.jig().hold_reset(true).await?;
        cx.wait(RESET_PULSE).await;
        plug_is_released(cx, &PlugPin::ALL, "verify_b153b.md PLUG-6").await
    })
}

/// Puts 7 V through 1 kohm on a CC contact and takes it off again: the protection takes it, the board runs on.
async fn overvoltage(cx: &mut Cx, line: Line, source: &str) -> Result<(), Halt> {
    let boots = cx.board()?.device().boot_count().await?;
    cx.jig().drive(line, through_1k(7.0)).await?;
    cx.wait(SETTLE).await;
    cx.volts("volts_behind_1_kohm", Node::Line(line)).await?;
    runs_on(cx, boots, source).await?;
    cx.jig().drive(line, Drive::Open).await?;
    cx.wait(SETTLE).await;
    runs_on(cx, boots, source).await
}

pub fn receptacle_fault(cx: &mut Cx) -> Work<'_> {
    Box::pin(async move {
        // the jig's own Rp comes off while 7 V are on the contact
        let (at, pin) = (Connector::Receptacle, CcPin::Cc1);
        cx.jig().cc(at, pin, CcEnd::Open).await?;
        overvoltage(cx, Line::ReceptacleCc1, "verify_b153b.md RCPT-4").await?;
        cx.supply_as_host().await
    })
}

pub fn plug_fault(cx: &mut Cx) -> Work<'_> {
    Box::pin(
        async move { overvoltage(cx, Line::Plug(PlugPin::A5), "verify_b153b.md PLUG-5").await },
    )
}
