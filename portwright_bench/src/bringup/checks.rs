//! What each check of [super::catalog] does. A check leaves its values in the [Cx] as it reads them, so a run that is
//! cut short keeps those it had. Outputs are put back by the run, also when a check ends early.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use portwright_board::crash::test_image::{self, Crash};
use portwright_board::vio::{Supply, dac};
use portwright_core::any_line::AnyLine;
use portwright_core::api::{
    ButtonAction, CcPolarity, CcPull, CcRole, CcState, DataPath, GainCorrection, HubPhase,
    MeterCalibration, Orientation, SbuFunction, UcpdPort, VbusMode,
};
use portwright_core::levels::Side;
use portwright_core::update::FirmwareVersion;
use portwright_core::variant::{FirmwareVariant, VariantChange, switch_command};
use portwright_core::ww_gpio::{Level, Mode};
use portwright_core::{Dongle, Error, adc, debug, names, vbus};
use ww_si::{Prefix, Second};

use super::record::Record;
use super::site::HttpAsk;
use super::{Cx, Halt, Setup, VBUS_MAX_V, Which, speed_at, vbus_text};

/// The future of one check.
pub type Step<'c> = Pin<Box<dyn Future<Output = Result<(), Halt>> + 'c>>;

const SYS_1: &str = "verify_b153b.md SYS-1, as the firmware reports it";

/// Time a switched supply gets before its voltage is read, longer than one update of the ADC (15 ms).
const SETTLE: Duration = Duration::from_millis(500);
/// A phone looks for a source and a sink in turn before it settles as a sink.
const CC_WAIT: Duration = Duration::from_secs(2);

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

/// One channel of the board's ADC by name.
pub(crate) async fn channel(d: &Dongle, name: &str) -> portwright_core::Result<f64> {
    let channels = adc::channels(d).await?;
    let c = channels
        .iter()
        .find(|c| c.name == name)
        .ok_or_else(|| Error::Unimplemented {
            item: format!("adc channel {name}"),
        })?;
    Ok(adc::read(d, c).await?.value)
}

pub fn temperature(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        let c = cx.read_temperature("die_temperature").await?;
        // a run that goes on after a pause keeps the reference of its start
        cx.start_temperature_c.get_or_insert(c);
        Ok(())
    })
}

pub fn vdda(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        let v = channel(cx.first()?, "vdda").await?;
        let limits = (
            Some(f64::from(dac::VDDA_MIN_MV) / 1e3),
            Some(f64::from(dac::VDDA_MAX_MV) / 1e3),
        );
        let source = "portwright_board/src/vio/dac.rs VDDA_MIN_MV, VDDA_MAX_MV";
        if !cx.within("vdda_as_the_mcu_reads_it", v, "V", limits, source) {
            cx.stop_power(format!("VDDA as the MCU reads it is {v:.3} V"));
        }
        Ok(())
    })
}

pub fn identity(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        let s = cx.first()?.device().summary().await?;
        let revision = s
            .board
            .map_or_else(String::new, |b| b.revision.as_str().trim().to_owned());
        cx.expect("revision", revision, "B", "AGENTS.md: rev B only");
        match s.firmware {
            Some(f) => {
                let runs = FirmwareVersion {
                    variant: s.firmware_variant,
                    ..FirmwareVersion::from_summary(&f)
                };
                cx.noted("firmware", runs.to_string());
            }
            None => cx.noted("firmware", "not answered"),
        }
        cx.noted("variant", format!("{:?}", s.variant));
        Ok(())
    })
}

pub fn boot_record(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        let page = cx.first()?.device().boot_page().await?;
        let layout = f64::from(page.layout);
        let want = Some(f64::from(portwright_boot::image::LAYOUT));
        let source = "portwright_boot/src/image.rs LAYOUT";
        cx.within("boot_page_layout", layout, "", (want, want), source);
        cx.measured("boot_page_version", f64::from(page.version), "");
        let reset = cx.first()?.device().last_reset().await?;
        cx.noted("last_reset", format!("{:?}", reset.cause));
        let boots = cx.first()?.device().boot_count().await?;
        cx.measured("boot_count", f64::from(boots), "");
        Ok(())
    })
}

pub fn calibration(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        let c = cx.first()?.meter().calibration().await?;
        note_calibration(cx, &c);
        Ok(())
    })
}

/// Takes the constants of a calibration down.
pub(crate) fn note_calibration(cx: &mut impl Record, c: &MeterCalibration) {
    let gain = |g: GainCorrection| f64::from(g.get()) / 1e6;
    cx.noted("calibrated", yes_no(c.calibrated));
    cx.measured("vbus_in_offset", c.vbus_in_offset.to_f64(), "V");
    cx.measured("vbus_in_gain", gain(c.vbus_in_gain), "");
    cx.measured("current_offset", c.current_offset.to_f64(), "A");
    cx.measured("current_gain", gain(c.current_gain), "");
    cx.measured("current_offset_20v", c.current_offset_20v.to_f64(), "A");
    cx.measured("vbus_plug_offset", c.vbus_plug_offset.to_f64(), "V");
    cx.measured("vbus_plug_gain", gain(c.vbus_plug_gain), "");
}

pub fn sense_inputs(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        let r = cx.first()?.meter().reading().await?;
        cx.measured("vbus_in", r.vbus_in.to_f64(), "V");
        cx.measured("current", r.current.to_f64(), "A");
        let plug = cx.first()?.meter().vbus_plug().await?;
        cx.measured("vbus_plug", plug.to_f64(), "V");
        let vbus = cx.first()?.plug().vbus().await?;
        cx.noted("plug_vbus_as_found", vbus_text(&vbus));
        Ok(())
    })
}

pub fn button_level(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        /// Below it the button is pressed, above it released, in both positions of the switch.
        const RELEASED_MIN_V: f64 = 2.4;
        let v = channel(cx.first()?, "button").await?;
        let source = "verify_b153b.md UI-2, button released";
        cx.within("pa7", v, "V", (Some(RELEASED_MIN_V), None), source);
        Ok(())
    })
}

pub fn hub_configured(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        const HUB_1: &str = "verify_b153b.md HUB-1";
        let state = cx.first()?.hub().state().await?;
        cx.expect("phase", format!("{:?}", state.phase), "Attached", HUB_1);
        cx.measured("recoveries", f64::from(state.recoveries), "");
        let speed = speed_at(&cx.site.usb().await?, &cx.hub_path()?)?;
        let want = Some(480.0);
        cx.within("hub_speed", speed, "Mbit/s", (want, want), HUB_1);
        Ok(())
    })
}

/// The chip UID from its hex.
fn uid_bytes(hex: &str) -> Option<[u8; 12]> {
    let mut uid = [0; 12];
    if hex.len() != 2 * uid.len() {
        return None;
    }
    for (i, b) in uid.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(uid)
}

pub fn network(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        const API_21: &str = "FEATURES.md API-21";
        if cx.first()?.device().firmware_variant().await? == Some(FirmwareVariant::Lab) {
            return Err(Halt::NotRun(format!(
                "the lab firmware has no network interface; `{}` switches to the standard firmware",
                switch_command(FirmwareVariant::Standard)
            )));
        }
        let uid = cx.first()?.device().uid().await?;
        let uid = uid_bytes(&uid).ok_or_else(|| Error::Link(format!("chip UID {uid:?}")))?;
        let device = portwright_board::net::Addresses::from_uid(&uid).device;
        match cx.site.default_route_through(device).await {
            Some(through) => {
                cx.expect(
                    "default_route_through_the_dongle",
                    yes_no(through),
                    "no",
                    API_21,
                );
            }
            None => cx.noted(
                "default_route_through_the_dongle",
                "the computer has no interface to it",
            ),
        }
        let page = cx.site.http(device, HttpAsk::Page).await?;
        let ok = Some(200.0);
        cx.within("page_status", f64::from(page.status), "", (ok, ok), API_21);
        cx.measured("page_bytes", page.body_len as f64, "");
        let foreign = cx.site.http(device, HttpAsk::ForeignWebSocket).await?;
        let forbidden = Some(403.0);
        cx.within(
            "foreign_web_page_status",
            f64::from(foreign.status),
            "",
            (forbidden, forbidden),
            API_21,
        );
        Ok(())
    })
}

pub fn serial_port(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        const API_20: &str = "FEATURES.md API-20";
        /// Longer than the port waits before it says why it cannot send.
        const OPEN_FOR: Duration = Duration::from_millis(1_500);
        let vio = cx.first()?.vio().level().await?.to_f64();
        if vio != 0.0 {
            return Err(Halt::NotRun(format!("VIO is on, at {vio:.1} V")));
        }
        let path = cx.entry.path.clone();
        let text = cx.site.serial_text(&path, OPEN_FOR).await?;
        cx.expect(
            "text",
            text.trim(),
            portwright_board::acm::Text::VioOff.as_str().trim(),
            API_20,
        );
        let function = cx.first()?.sbu().function().await?;
        cx.expect("sbu_lines", format!("{function:?}"), "Off", API_20);
        Ok(())
    })
}

pub fn plug_cc(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        // the plug may have VBUS already, and a board that runs from its plug is a sink
        let port = cx.first()?.debug().ucpd(UcpdPort::Ucpd2).await?;
        let want = match debug::role_of(port.cr) {
            None | Some(CcRole::Off) => CcPull::Unknown,
            Some(CcRole::Rd) => CcPull::Rp,
            Some(_) => pull_with_rp(cx.setup),
        };
        let cc = cx.first()?.plug().cc().await?;
        plug_cc_is(cx, "cc", cc, want);
        Ok(())
    })
}

pub fn setting_write(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        const FW_104: &str = "FEATURES.md FW-104 (7)";
        /// Readings taken while the flash is written.
        const LOAD_READINGS: usize = 50;
        let d = cx.first()?;
        let before = d.device().boot_count().await?;
        let settings = d.device().settings();
        let found_ms = (settings.meter_window().await?.to_f64() * 1e3).round() as i32;
        let test_ms = if found_ms == 20 { 10 } else { 20 };
        let load = async {
            for _ in 0..LOAD_READINGS {
                d.meter().reading().await?;
            }
            Ok::<_, Error>(())
        };
        let (written, loaded) = tokio::join!(
            settings.set_meter_window(Second::new(Prefix::Milli, test_ms)),
            load
        );
        written?;
        loaded?;
        let read = settings.meter_window().await?.to_f64() * 1e3;
        let after = d.device().boot_count().await?;
        let want = Some(f64::from(test_ms));
        cx.within(
            "meter_window",
            read,
            "ms",
            (want, want),
            "API-19: as written",
        );
        let boots = Some(f64::from(before));
        cx.within("boot_count", f64::from(after), "", (boots, boots), FW_104);
        Ok(())
    })
}

pub fn button_action(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        // `Off` last: nobody's press switches anything after it
        for (action, name) in [
            (ButtonAction::ToggleVbus, "toggle_vbus"),
            (ButtonAction::CycleVbus, "cycle_vbus"),
            (ButtonAction::ToggleData, "toggle_data"),
            (ButtonAction::Off, "off"),
        ] {
            cx.first()?.inputs().set_button_action(action).await?;
            let is = cx.first()?.inputs().button_action().await?;
            cx.expect(
                name,
                format!("{is:?}"),
                &format!("{action:?}"),
                "FEATURES.md API-13",
            );
        }
        Ok(())
    })
}

pub fn data_switch(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        for (path, name) in [(DataPath::Cut, "cut"), (DataPath::Connected, "connected")] {
            cx.first()?.plug().set_data(path).await?;
            let is = cx.first()?.plug().data().await?;
            cx.expect(
                name,
                format!("{is:?}"),
                &format!("{path:?}"),
                "FEATURES.md FW-96",
            );
        }
        Ok(())
    })
}

/// The readings [dac::in_tolerance] takes for `level_mv`, in V.
fn vio_limits(level_mv: u16) -> (Option<f64>, Option<f64>) {
    let good = |mv: &u16| dac::in_tolerance(level_mv, *mv);
    let volts = |mv: u16| f64::from(mv) / 1e3;
    // the tolerance is far below 1 V
    let near = level_mv.saturating_sub(1_000)..=level_mv.saturating_add(1_000);
    (
        near.clone().find(good).map(volts),
        near.rev().find(good).map(volts),
    )
}

pub fn vio_levels(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        /// The levels of SBU-2, whose own limits are for a meter on TP903.
        const LEVELS_MV: [(u16, &str); 3] =
            [(1_200, "vio_1v2"), (1_800, "vio_1v8"), (3_300, "vio_3v3")];
        for (mv, name) in LEVELS_MV {
            let set = cx.first()?.vio().set_volts(f64::from(mv) / 1e3).await;
            let read = match set {
                Ok(()) => cx.first()?.vio().level().await,
                Err(e) => Err(e),
            };
            match read {
                Ok(v) => {
                    let source = "portwright_board/src/vio/dac.rs in_tolerance";
                    if !cx.within(name, v.to_f64(), "V", vio_limits(mv), source) {
                        cx.stop_power(format!("{name} reads {:.3} V", v.to_f64()));
                    }
                }
                // the supervision switched VIO off: that is the check's answer, not a broken link
                Err(e) if e.device_kind().is_some() => {
                    cx.expect(
                        name,
                        e.to_string(),
                        "in tolerance",
                        "portwright_api Vio::level",
                    );
                    cx.stop_power(format!("{name}: {e}"));
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            }
        }
        cx.first()?.vio().set_volts(0.0).await?;
        let off = cx.first()?.vio().level().await?.to_f64();
        let zero = (Some(0.0), Some(0.0));
        cx.within(
            "vio_off",
            off,
            "V",
            zero,
            "portwright_api Vio::level: off reads as 0 V",
        );
        Ok(())
    })
}

/// The lines of `gpio[0]` in its order.
const SBU_LINES: [(u32, &str); 2] = [(0, "sbu1"), (1, "sbu2")];
const FW_97: &str = "FEATURES.md FW-97";

fn level_name(high: bool) -> &'static str {
    if high { "high" } else { "low" }
}

/// `1v8`
fn vio_name(mv: u16) -> String {
    format!("{}v{}", mv / 1_000, mv % 1_000 / 100)
}

/// Sets VIO for the SBU lines, which nothing else may have.
async fn sbu_at(cx: &mut Cx, mv: u16) -> Result<(), Halt> {
    let d = cx.first()?;
    let function = d.sbu().function().await?;
    if function != SbuFunction::Off {
        return Err(Halt::NotRun(format!(
            "the SBU lines are in use: {function:?}"
        )));
    }
    d.vio().set_volts(f64::from(mv) / 1e3).await?;
    Ok(())
}

/// Reads line `pin` of the bank, which must be `high`.
async fn sbu_reads(cx: &mut Cx, pin: u32, name: &str, high: bool) -> Result<(), Halt> {
    let read = cx.first()?.gpio(Side::Plug).input_level(pin).await?;
    cx.expect(name, level_name(read.is_high()), level_name(high), FW_97);
    Ok(())
}

pub fn sbu_push_pull(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        for mv in [1_200, 1_800, 3_300] {
            sbu_at(cx, mv).await?;
            for (pin, line) in SBU_LINES {
                for high in [true, false] {
                    let level = if high { Level::High } else { Level::Low };
                    let bank = cx.first()?.gpio(Side::Plug);
                    bank.set_mode(pin, Mode::PushPullOutput, Some(level))
                        .await?;
                    let name = format!("{line}_{}_{}", level_name(high), vio_name(mv));
                    sbu_reads(cx, pin, &name, high).await?;
                }
                // one driven line at a time: with a short between them two drivers would work against each other
                cx.first()?.sbu().release().await?;
            }
        }
        Ok(())
    })
}

pub fn sbu_open_drain(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        for mv in [1_800, 3_300] {
            sbu_at(cx, mv).await?;
            cx.first()?.sbu().set_pullups(true).await?;
            for (pin, _) in SBU_LINES {
                let bank = cx.first()?.gpio(Side::Plug);
                bank.set_mode(pin, Mode::OpenDrainOutput, Some(Level::High))
                    .await?;
            }
            let at = vio_name(mv);
            for (pin, line) in SBU_LINES {
                sbu_reads(cx, pin, &format!("{line}_released_{at}"), true).await?;
            }
            for ((pin, line), (other, other_line)) in
                [(SBU_LINES[0], SBU_LINES[1]), (SBU_LINES[1], SBU_LINES[0])]
            {
                let bank = cx.first()?.gpio(Side::Plug);
                bank.set_output_level(pin, Level::Low).await?;
                sbu_reads(cx, pin, &format!("{line}_low_{at}"), false).await?;
                let name = format!("{other_line}_while_{line}_low_{at}");
                sbu_reads(cx, other, &name, true).await?;
                let bank = cx.first()?.gpio(Side::Plug);
                bank.set_output_level(pin, Level::High).await?;
            }
            cx.first()?.sbu().release().await?;
        }
        Ok(())
    })
}

pub fn sbu_adc(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        for mv in [1_800, 3_300] {
            sbu_at(cx, mv).await?;
            let vio = cx.first()?.vio().level().await?.to_f64();
            cx.measured(&format!("vio_{}", vio_name(mv)), vio, "V");
            for (on, state) in [(true, "pulled_up"), (false, "open")] {
                cx.first()?.sbu().set_pullups(on).await?;
                for (_, line) in SBU_LINES {
                    let v = channel(cx.first()?, line).await?;
                    cx.measured(&format!("{line}_{state}_{}", vio_name(mv)), v, "V");
                }
            }
        }
        Ok(())
    })
}

pub fn sbu_i2c_scan(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        const FAST_HZ: u32 = 400_000;
        for mv in [1_800, 3_300] {
            for (way, name) in [
                (Orientation::Normal, "native"),
                (Orientation::Swapped, "flipped"),
            ] {
                sbu_at(cx, mv).await?;
                let d = cx.first()?;
                d.sbu().set_pullups(true).await?;
                d.plug().set_orientation(way).await?;
                let bus = d.i2c(Side::Plug);
                bus.master(FAST_HZ).await?;
                let found = bus.scan().await?.len();
                cx.measured(
                    &format!("addresses_{name}_{}", vio_name(mv)),
                    found as f64,
                    "",
                );
                cx.first()?.sbu().release().await?;
            }
        }
        Ok(())
    })
}

pub fn relay(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        for (closed, name) in [(true, "closed"), (false, "open")] {
            cx.first()?.header().set_relay(closed).await?;
            let is = cx.first()?.header().relay().await?;
            let is = if is { "closed" } else { "open" };
            cx.expect(&format!("set_{name}"), is, name, "FEATURES.md FW-96");
        }
        Ok(())
    })
}

pub fn header_vbus(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        cx.five_volts_in().await?;
        let on = vbus::force_on(VBUS_MAX_V);
        cx.first()?.header().set_vbus_sw_mode(on).await?;
        let state = cx.first()?.header().vbus_sw().await?;
        cx.vbus_is("header_vbus_on", &state, "on");
        cx.site.wait(SETTLE).await;
        let state = cx.first()?.header().vbus_sw().await?;
        cx.vbus_is("header_vbus_stays_on", &state, "on");
        let off = VbusMode::ForceOff;
        cx.first()?.header().set_vbus_sw_mode(off).await?;
        let state = cx.first()?.header().vbus_sw().await?;
        cx.vbus_is("header_vbus_off", &state, "off");
        Ok(())
    })
}

/// Reads both voltages and their difference.
async fn plug_voltages(cx: &mut Cx, when: &str) -> Result<(), Halt> {
    let input = cx.first()?.meter().reading().await?.vbus_in.to_f64();
    let plug = cx.first()?.meter().vbus_plug().await?.to_f64();
    cx.measured(&format!("vbus_in_{when}"), input, "V");
    cx.measured(&format!("vbus_plug_{when}"), plug, "V");
    cx.measured(&format!("difference_{when}"), input - plug, "V");
    Ok(())
}

/// What a board with its Rp on the plug sees there: a second board and a phone are sinks.
const fn pull_with_rp(setup: Setup) -> CcPull {
    match setup {
        Setup::Alone => CcPull::Open,
        Setup::Chain | Setup::Device => CcPull::Rd,
    }
}

/// `cc` has the pull `want`, on the plug's one CC line when there is one.
fn plug_cc_is(cx: &mut Cx, name: &str, cc: CcState, want: CcPull) {
    const SOURCE: &str = "FEATURES.md API-90";
    let line = match want {
        CcPull::Unknown | CcPull::Open => CcPolarity::Unknown,
        _ => CcPolarity::Cc1,
    };
    let (pull, wanted) = (names::cc_pull(cc.pull), names::cc_pull(want));
    cx.expect(&format!("{name}_pull"), pull, wanted, SOURCE);
    let (is, wanted) = (names::cc_polarity(cc.polarity), names::cc_polarity(line));
    cx.expect(&format!("{name}_line"), is, wanted, SOURCE);
}

/// `plug.cc` once it is `want`, or as it is after [`CC_WAIT`].
async fn plug_cc_becomes(cx: &mut Cx, when: &str, want: CcPull) -> Result<(), Halt> {
    const LOOK: Duration = Duration::from_millis(100);
    let mut waited = Duration::ZERO;
    let cc = loop {
        let cc = cx.first()?.plug().cc().await?;
        if cc.pull == want || waited >= CC_WAIT {
            break cc;
        }
        cx.site.wait(LOOK).await;
        waited += LOOK;
    };
    plug_cc_is(cx, &format!("cc_{when}"), cc, want);
    Ok(())
}

/// The Rp on the plug, as UCPD2's registers have it: it is there exactly while the board gives VBUS.
async fn plug_rp(cx: &mut Cx, when: &str, want: CcRole) -> Result<(), Halt> {
    let port = cx.first()?.debug().ucpd(UcpdPort::Ucpd2).await?;
    let role = |r: Option<CcRole>| r.map_or("none".to_owned(), |r| format!("{r:?}"));
    cx.expect(
        &format!("plug_cc_{when}"),
        role(debug::role_of(port.cr)),
        &role(Some(want)),
        "FEATURES.md FW-74",
    );
    Ok(())
}

pub fn plug_vbus(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        cx.plug_on().await?;
        cx.site.wait(SETTLE).await;
        plug_voltages(cx, "on").await?;
        let state = cx.first()?.plug().vbus().await?;
        cx.vbus_is("plug_vbus_stays_on", &state, "on");
        plug_rp(cx, "on", CcRole::Rp0A9).await?;
        plug_cc_becomes(cx, "on", pull_with_rp(cx.setup)).await?;
        cx.plug_off().await?;
        cx.site.wait(SETTLE).await;
        plug_rp(cx, "off", CcRole::Off).await?;
        plug_cc_becomes(cx, "off", CcPull::Unknown).await?;
        plug_voltages(cx, "off").await
    })
}

pub fn plug_vbus_cycle(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        cx.plug_on().await?;
        let off = Second::milli(200);
        let state = cx.first()?.plug().vbus_cycle(off, true, None).await?;
        cx.vbus_is("plug_vbus_after_cycle", &state, "on");
        Ok(())
    })
}

/// Without a host's help: the time runs out while nothing asks the board.
pub fn plug_off_after(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        const LIMIT: Duration = Duration::from_secs(1);
        const SOURCE: &str = "portwright_api Plug::vbus_off_after";
        cx.plug_on().await?;
        cx.first()?.plug().set_vbus_off_after(Some(LIMIT)).await?;
        let left = cx.first()?.plug().vbus_off_after().await?;
        cx.expect("time_is_set", yes_no(left.is_some()), "yes", SOURCE);
        let state = cx.first()?.plug().vbus().await?;
        cx.vbus_is("plug_vbus_before_the_end", &state, "on");
        cx.site.wait(LIMIT + SETTLE).await;
        let state = cx.first()?.plug().vbus().await?;
        cx.vbus_is("plug_vbus_after_the_end", &state, "off, its time ran out");
        plug_voltages(cx, "off").await?;
        let left = cx.first()?.plug().vbus_off_after().await?;
        cx.expect("time_is_over", yes_no(left.is_none()), "yes", SOURCE);
        cx.plug_on().await?;
        cx.plug_off().await
    })
}

pub fn device_current(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        const READINGS: u32 = 10;
        cx.plug_on().await?;
        let (mut sum, mut peak) = (0.0, f64::MIN);
        for _ in 0..READINGS {
            cx.site.wait(SETTLE).await;
            let a = cx.first()?.meter().reading().await?.current.to_f64();
            sum += a;
            peak = f64::max(peak, a);
        }
        cx.measured("current_mean", sum / f64::from(READINGS), "A");
        cx.measured("current_peak", peak, "A");
        plug_voltages(cx, "on").await?;
        let state = cx.first()?.plug().vbus().await?;
        cx.vbus_is("plug_vbus_stays_on", &state, "on");
        Ok(())
    })
}

/// Cuts the plug's data and connects it again: what is on the plug leaves the listing and comes back.
async fn cut_and_connect(cx: &mut Cx) -> Result<(), Halt> {
    for (path, some, name) in [
        (DataPath::Cut, false, "leaves"),
        (DataPath::Connected, true, "comes_back"),
    ] {
        cx.first()?.plug().set_data(path).await?;
        let after = cx.wait_on_plug(some).await?;
        cx.expect(name, yes_no(after.is_some()), "yes", "FEATURES.md FW-96");
        if let Some(t) = after {
            cx.measured(&format!("{name}_after"), t.as_secs_f64(), "s");
        }
    }
    Ok(())
}

pub fn device_data_cut(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        cx.plug_on().await?;
        if cx.wait_on_plug(true).await?.is_none() {
            return Err(Halt::NotRun(
                "the computer lists no USB device on the plug".to_owned(),
            ));
        }
        cut_and_connect(cx).await
    })
}

pub fn second_board_start(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        cx.plug_off().await?;
        let gone = cx.wait_on_plug(false).await?;
        cx.expect(
            "dark_without_vbus",
            yes_no(gone.is_some()),
            "yes",
            "FEATURES.md FW-102",
        );
        cx.plug_on().await?;
        let after = cx.connect(Which::Second).await?;
        cx.measured("answers_after", after.as_secs_f64(), "s");
        let d = cx.board(Which::Second)?;
        let serial = d.entry().serial.clone();
        let firmware = d.device().firmware_version().await?.to_string();
        let reset = d.device().last_reset().await?;
        let hub = d.hub().state().await?;
        cx.noted("serial", serial);
        cx.noted("firmware", firmware);
        cx.noted("last_reset", format!("{:?}", reset.cause));
        let phase = format!("{:?}", hub.phase);
        cx.expect("hub_phase", phase, "Attached", "verify_b153b.md HUB-1");
        plug_voltages(cx, "on").await
    })
}

pub fn second_board_data_cut(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        let board = cx.target().await?;
        let before = cx.board(board)?.device().boot_count().await?;
        cx.close(board).await;
        cut_and_connect(cx).await?;
        cx.connect(board).await?;
        let after = cx.board(board)?.device().boot_count().await?;
        let same = Some(f64::from(before));
        let source = "FEATURES.md FW-96: VBUS stays";
        cx.within("boot_count", f64::from(after), "", (same, same), source);
        Ok(())
    })
}

/// The board's outputs right after a restart, as SYS-1 lists them. Plug VBUS and VIO follow the board's settings.
async fn reset_state(cx: &mut Cx, board: Which) -> Result<(), Halt> {
    let d = cx.board(board)?;
    let at_boot = d.device().settings().plug_vbus_at_boot().await?;
    let vio_at_boot = d.device().settings().vio_at_boot().await?;
    // a level the board does not take leaves VIO off
    let vio_at_boot = Supply::Dac.request(&vio_at_boot).ok().flatten();
    let plug = vbus_text(&d.plug().vbus().await?);
    let header = vbus_text(&d.header().vbus_sw().await?);
    let relay = d.header().relay().await?;
    let data = d.plug().data().await?;
    let vio = d.vio().settled().await;
    let sbu = d.sbu().function().await?;
    if at_boot == VbusMode::ForceOff {
        cx.expect("plug_vbus", plug, "off", SYS_1);
    } else {
        // the board's own setting asks for something else
        cx.noted("plug_vbus", plug);
    }
    cx.expect("header_vbus", header, "off", SYS_1);
    cx.expect("relay_closed", yes_no(relay), "no", SYS_1);
    cx.expect("plug_data", format!("{data:?}"), "Connected", SYS_1);
    let (limits, source) = match vio_at_boot {
        None => ((None, Some(0.1)), SYS_1),
        Some(mv) => (
            vio_limits(mv),
            "the setting vio_at_boot, portwright_board/src/vio/dac.rs in_tolerance",
        ),
    };
    match vio {
        Ok(v) => cx.within("vio", v.to_f64(), "V", limits, source),
        // the supervision switched VIO off
        Err(e) if e.device_kind().is_some() => {
            let expected = "no fault";
            cx.expect("vio", e.to_string(), expected, "portwright_api Vio::level")
        }
        Err(e) => return Err(e.into()),
    };
    let released = matches!(sbu, SbuFunction::Off);
    cx.noted(
        "sbu_function",
        if released {
            "off".to_owned()
        } else {
            format!("{sbu:?}")
        },
    );
    Ok(())
}

/// A start brings VIO up when the setting `vio_at_boot` says so. What is on the plug in [Setup::Device] must not get
/// it: a check that restarts the board is not run then.
async fn no_vio_for_the_device(cx: &mut Cx, board: Which) -> Result<(), Halt> {
    if cx.setup != Setup::Device {
        return Ok(());
    }
    let level = cx.board(board)?.device().settings().vio_at_boot().await?;
    if level.to_f64() == 0.0 {
        return Ok(());
    }
    Err(Halt::NotRun(format!(
        "a start brings VIO to {:.2} V with a device on the plug: the setting vio_at_boot is not off",
        level.to_f64()
    )))
}

pub fn restart(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        let board = cx.target().await?;
        no_vio_for_the_device(cx, board).await?;
        let before = cx.board(board)?.device().boot_count().await?;
        let app = ww_dfu::BootTarget::App;
        cx.board(board)?.device().reboot(app).await?;
        cx.close(board).await;
        cx.site.wait(LINK_DROP).await;
        let after = cx.connect(board).await?;
        cx.measured("answers_after", (LINK_DROP + after).as_secs_f64(), "s");
        let boots = cx.board(board)?.device().boot_count().await?;
        let one_more = Some(f64::from(before.saturating_add(1)));
        let source = "ww_firmware_info LastReset::boot_count";
        cx.within(
            "boot_count",
            f64::from(boots),
            "",
            (one_more, one_more),
            source,
        );
        let reset = cx.board(board)?.device().last_reset().await?;
        cx.noted("last_reset", format!("{:?}", reset.cause));
        reset_state(cx, board).await
    })
}

/// Time a restarting board or hub gets to drop its old link before it is looked for again.
const LINK_DROP: Duration = Duration::from_secs(2);

/// Whether the board runs an image that crashes on demand (the firmware's feature `crash-test`).
async fn crashes_on_demand(cx: &Cx) -> Result<bool, Halt> {
    let mark = cx
        .first()?
        .debug()
        .hub_read(test_image::REGISTER, test_image::MARK.len() as u8)
        .await;
    match mark {
        Ok(mark) => Ok(mark == test_image::MARK),
        // the link is what fails here, not the firmware
        Err(e @ (Error::Link(_) | Error::NoDevice(_))) => Err(e.into()),
        // the hub does not have the register, or the image leaves the debug level out
        Err(_) => Ok(false),
    }
}

/// Time from now until the plug has no USB device any more, `None` when it still has one after `limit`.
async fn plug_goes_dark(cx: &Cx, limit: Duration) -> Result<Option<Duration>, Halt> {
    let start = cx.site.now();
    loop {
        let on_plug = cx.on_plug().await?;
        // a clock that was set back counts as no time
        let passed = cx.site.now().duration_since(start).unwrap_or_default();
        if on_plug == 0 {
            return Ok(Some(passed));
        }
        if passed >= limit {
            return Ok(None);
        }
        cx.site.wait(Duration::from_millis(10)).await;
    }
}

/// The second board lives from the first one's plug VBUS, so it leaves the computer's listing when that goes off. The
/// computer's own delay is in the time: it is an upper limit, a scope shows the real one.
pub fn crash_power_off(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        /// Well below the watchdog, which ends a lockup after 8.2 s at most, and above the computer's delay.
        const LIMIT: Duration = Duration::from_secs(1);
        const WATCHDOG: Duration = Duration::from_secs(10);
        const SOURCE: &str = "FEATURES.md FW-129, FW-130";
        if !crashes_on_demand(cx).await? {
            return Err(Halt::NotRun(
                "the firmware does not crash on demand: it needs a build with the feature crash-test".to_owned(),
            ));
        }
        cx.close(Which::Second).await;
        for (crash, name, cause, message) in [
            (
                Crash::StackOverflow,
                "stack_overflow",
                "Fault",
                "stack overflow",
            ),
            (
                Crash::PanicInLogLine,
                "panic_in_log_line",
                "Panic",
                "panicked",
            ),
            (
                Crash::FaultInLogLine,
                "fault_in_log_line",
                "Fault",
                "HardFault",
            ),
        ] {
            cx.plug_on().await?;
            if cx.wait_on_plug(true).await?.is_none() {
                return Err(Halt::NotRun(
                    "the computer lists no second board".to_owned(),
                ));
            }
            let before = cx.first()?.device().boot_count().await?;
            let data = [crash as u8];
            cx.first()?
                .debug()
                .hub_write(test_image::REGISTER, &data)
                .await?;
            let dark = plug_goes_dark(cx, WATCHDOG).await?;
            cx.within(
                &format!("{name}_to_dark"),
                dark.unwrap_or(WATCHDOG).as_secs_f64(),
                "s",
                (None, Some(LIMIT.as_secs_f64())),
                SOURCE,
            );
            cx.close(Which::First).await;
            cx.site.wait(LINK_DROP).await;
            cx.connect(Which::First).await?;
            let boots = cx.first()?.device().boot_count().await?;
            let one_more = Some(f64::from(before.saturating_add(1)));
            cx.within(
                &format!("{name}_boot_count"),
                f64::from(boots),
                "",
                (one_more, one_more),
                SOURCE,
            );
            let reset = cx.first()?.device().last_reset().await?;
            let is = format!("{:?}", reset.cause);
            cx.expect(&format!("{name}_cause"), is, cause, SOURCE);
            let told = reset.message.contains(message);
            cx.expect(
                &format!("{name}_is_in_the_record"),
                yes_no(told),
                "yes",
                SOURCE,
            );
        }
        Ok(())
    })
}

pub fn hub_recover(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        const API_17: &str = "FEATURES.md API-17";
        let board = cx.target().await?;
        let before = cx.board(board)?.hub().state().await?.recoveries;
        cx.board(board)?.hub().recover().await?;
        cx.close(board).await;
        cx.site.wait(LINK_DROP).await;
        let after = cx.connect(board).await?;
        cx.measured("answers_after", (LINK_DROP + after).as_secs_f64(), "s");
        let state = cx.board(board)?.hub().state().await?;
        let phase = format!("{:?}", state.phase);
        cx.expect(
            "phase",
            phase,
            format!("{:?}", HubPhase::Attached).as_str(),
            API_17,
        );
        let one_more = Some(f64::from(before.saturating_add(1)));
        cx.within(
            "recoveries",
            f64::from(state.recoveries),
            "",
            (one_more, one_more),
            API_17,
        );
        Ok(())
    })
}

/// The settings an update must keep, as one text.
async fn settings_text(d: &Dongle) -> portwright_core::Result<String> {
    let s = d.device().settings();
    Ok(format!(
        "plug_vbus_at_boot {:?}, button_action {:?}, meter_window {:?}, meter_deadband {:?}, uart_plug {:?}, \
         plug_vbus_cut_current {:?}, vio_at_boot {:?}, plug_vbus_reverse_margin {:?}",
        s.plug_vbus_at_boot().await?,
        s.button_action().await?,
        s.meter_window().await?,
        s.meter_deadband().await?,
        s.uart_plug().await?,
        s.plug_vbus_cut_current().await?,
        s.vio_at_boot().await?,
        s.plug_vbus_reverse_margin().await?,
    ))
}

pub fn firmware_update(cx: &mut Cx) -> Step<'_> {
    Box::pin(async move {
        const FW_105: &str = "FEATURES.md FW-105";
        let Some(image) = cx.image.clone() else {
            return Err(Halt::NotRun("no firmware given: --image FILE".to_owned()));
        };
        let board = cx.target().await?;
        no_vio_for_the_device(cx, board).await?;
        let before = settings_text(cx.board(board)?).await?;
        let entry = cx.board(board)?.entry().clone();
        cx.close(board).await;
        let link = AnyLine::open_entry(entry).await?;
        let report = link
            .update_firmware(&cx.boards, &image, VariantChange::Refuse, |_, _, _| {})
            .await?;
        cx.connect(board).await?;
        if let Some(old) = &report.old {
            cx.noted("old_firmware", old.to_string());
        }
        let runs = cx.board(board)?.device().firmware_version().await?;
        cx.expect(
            "new_firmware",
            runs.to_string(),
            &report.new.to_string(),
            FW_105,
        );
        cx.measured("seconds", report.seconds, "s");
        cx.measured("boot_page_version", f64::from(report.boot_page_version), "");
        let after = settings_text(cx.board(board)?).await?;
        cx.expect("settings_kept", yes_no(after == before), "yes", FW_105);
        Ok(())
    })
}
