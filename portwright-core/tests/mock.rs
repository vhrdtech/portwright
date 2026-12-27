//! portwright-core against the in-process mock (CORE-3): every level through the typed facade, device errors with
//! their category and typed value, `Unimplemented`, link failures and observe.

use std::time::Duration;

use portwright_core::api::*;
use portwright_core::client::observe::{
    BatchedOwned, ObserveEvent, PlugObserve, PowerMeterObserve, on_change,
};
use portwright_core::levels::{Measurement, Side};
use portwright_core::mock::{MockDevice, MockDeviceExt as _, MockState, Supply, VioFault};
use portwright_core::{DeviceErrorKind, Dongle, Error};
use ww_si::Prefix;

#[path = "mock/can.rs"]
mod can;
#[path = "mock/dependencies.rs"]
mod dependencies;
#[path = "mock/hold_choices.rs"]
mod hold_choices;
#[path = "mock/holds.rs"]
mod holds;
#[path = "mock/mismatch.rs"]
mod mismatch;
#[path = "mock/pd_caps.rs"]
mod pd_caps;
#[path = "mock/pin_events.rs"]
mod pin_events;
#[path = "mock/power_on.rs"]
mod power_on;
#[path = "mock/serial.rs"]
mod serial;

fn mv(v: i32) -> Volt {
    Volt::new(Prefix::Milli, v)
}

fn ms(v: i32) -> Second {
    Second::new(Prefix::Milli, v)
}

async fn start(path: &str) -> (MockDevice, Dongle) {
    start_at(path, MockState::default()).await
}

async fn start_at(path: &str, state: MockState) -> (MockDevice, Dongle) {
    // a device answering with an error outside an item's #[errors(..)] fails the test
    wire_weaver_client::set_strict_error_lists(true);
    let mock = MockDevice::start_with(path, state);
    let dongle = mock.open().await.expect("open the mock");
    (mock, dongle)
}

#[track_caller]
fn device_kind(e: Error) -> DeviceErrorKind {
    e.device_kind()
        .unwrap_or_else(|| panic!("expected a device error, got {e:?}"))
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn device_contract() {
    let (mock, dongle) = start("core/device").await;
    let device = dongle.device();
    assert_eq!(device.variant().await.unwrap(), BoardVariant::Main);
    let board = device.board().await.unwrap();
    assert_eq!(
        (board.name.as_str(), board.revision.as_str()),
        ("Portwright B153", "B")
    );
    assert_eq!(device.uid().await.unwrap(), "0049002A3133510B37363436");
    assert_eq!(
        device.firmware().await.unwrap().name.as_str(),
        "portwright-mock"
    );

    device.set_label("bench 2").await.unwrap();
    assert_eq!(device.label().await.unwrap(), "bench 2");
    assert_eq!(mock.state().await.label, "bench 2");
    assert!(
        device.set_label(&"x".repeat(33)).await.is_err(),
        "label longer than 32 bytes"
    );

    // what the firmware doesn't have yet is None in the summary, not an error
    let summary = device.summary().await.unwrap();
    assert_eq!(summary.variant, BoardVariant::Main);
    assert_eq!(summary.label.as_deref(), Some("bench 2"));
    let last_reset = summary.last_reset.expect("last_reset is modeled (API-9)");
    assert_eq!(last_reset.cause, ww_firmware_info::ResetCause::PowerOn);
    assert_eq!(device.boot_count().await.unwrap(), 1);
    device.clear_last_reset().await.unwrap();
    assert_eq!(device.boot_count().await.unwrap(), 0);

    mock.with(|s| s.variant = BoardVariant::Plus).await;
    assert_eq!(device.variant().await.unwrap(), BoardVariant::Plus);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn settings() {
    let (mock, dongle) = start("core/settings").await;
    let settings = dongle.device().settings();
    assert_eq!(
        settings.plug_vbus_at_boot().await.unwrap(),
        VbusMode::ForceOff
    );
    let on = VbusMode::ForceOn {
        max_voltage: mv(5_500),
    };
    settings.set_plug_vbus_at_boot(on.clone()).await.unwrap();
    assert_eq!(settings.plug_vbus_at_boot().await.unwrap(), on);
    // the boot setting doesn't switch anything now
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::Off);

    settings
        .set_button_action(ButtonAction::CycleVbus)
        .await
        .unwrap();
    assert_eq!(
        settings.button_action().await.unwrap(),
        ButtonAction::CycleVbus
    );
    assert_eq!(
        dongle.inputs().button_action().await.unwrap(),
        ButtonAction::CycleVbus,
        "applied live"
    );
    settings.set_meter_window(ms(100)).await.unwrap();
    assert_eq!(
        dongle.meter().window().await.unwrap(),
        ms(100),
        "applied live"
    );
    let e = settings.set_meter_window(ms(5_000)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    let deadband = MeterDeadband {
        voltage: mv(50),
        current: Ampere::new(Prefix::Milli, 5),
    };
    settings.set_meter_deadband(deadband.clone()).await.unwrap();
    assert_eq!(settings.meter_deadband().await.unwrap(), deadband);
    let uart = settings.uart_plug().await.unwrap();
    assert_eq!(uart.baud_rate, ww_si::Baud::new(Prefix::Unit, 115_200u32));
    settings.set_uart_plug(uart).await.unwrap();

    // the settings store answers Fault on a flash failure (1), a newer firmware's record (2) or a record too big
    // (3); CLI-47 maps these to clear messages (portwright-core/src/error.rs)
    for (code, note) in [
        (1u32, "the flash write failed; the value was not saved"),
        (
            2,
            "a newer firmware's settings record is stored in flash; `settings reset` overwrites it",
        ),
        (3, "the settings record is too big for the flash store"),
    ] {
        mock.with(move |s| s.settings_fault = Some(code)).await;
        let e = settings
            .set_button_action(ButtonAction::Off)
            .await
            .unwrap_err();
        assert_eq!(e.device_kind(), Some(DeviceErrorKind::Fault));
        assert_eq!(e.fault_note(), Some(note));
        let e = settings.reset().await.unwrap_err();
        assert_eq!(e.fault_note(), Some(note));
    }
    mock.with(|s| s.settings_fault = Some(99)).await;
    let e = settings
        .set_button_action(ButtonAction::Off)
        .await
        .unwrap_err();
    assert_eq!(e.fault_note(), None, "an unknown fault code: no note");
    mock.with(|s| s.settings_fault = None).await;

    settings.reset().await.unwrap();
    assert_eq!(
        settings.plug_vbus_at_boot().await.unwrap(),
        VbusMode::ForceOff
    );
    assert_eq!(settings.button_action().await.unwrap(), ButtonAction::Off);
    assert_eq!(
        dongle.inputs().button_action().await.unwrap(),
        ButtonAction::Off
    );
    assert_eq!(mock.state().await.label, "", "reset clears the label");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn leds() {
    let (mock, dongle) = start("core/leds").await;
    let leds = dongle.leds();
    leds.set_mode(ww_indication::Mode::OnlyEssential)
        .await
        .unwrap();
    assert_eq!(
        leds.mode().await.unwrap(),
        ww_indication::Mode::OnlyEssential
    );
    leds.set_brightness(ww_indication::Brightness::Lowest)
        .await
        .unwrap();
    assert_eq!(
        leds.brightness().await.unwrap(),
        ww_indication::Brightness::Lowest
    );
    leds.identify(Second::new(Prefix::Unit, 5)).await.unwrap();
    assert_eq!(mock.state().await.identified, 1);
    let e = leds
        .identify(Second::new(Prefix::Unit, 600))
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Unsupported);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn meter() {
    let (mock, dongle) = start("core/meter").await;
    let meter = dongle.meter();
    assert_eq!(meter.reading().await.unwrap().vbus_in, mv(5_000));
    // the plug has VBUS only while its switch is on
    assert_eq!(meter.vbus_plug().await.unwrap().to_f64(), 0.0);
    mock.with(|s| s.plug_vbus = VbusState::On).await;
    assert_eq!(meter.vbus_plug().await.unwrap().to_f64(), 5.0);
    mock.with(|s| {
        s.reading.current = Ampere::new(Prefix::Milli, 250);
        s.totals.charge = Coulomb::new(Prefix::Milli, 900);
    })
    .await;
    assert_eq!(
        meter.reading().await.unwrap().current,
        Ampere::new(Prefix::Milli, 250)
    );
    assert_eq!(
        meter.totals().await.unwrap().charge,
        Coulomb::new(Prefix::Milli, 900)
    );
    meter.reset_totals().await.unwrap();
    assert_eq!(
        meter.totals().await.unwrap().charge,
        Coulomb::new(Prefix::Milli, 0)
    );
    assert_eq!(
        meter.temperature().await.unwrap(),
        ww_si::Point::new(ww_si::Fixed::new(30_000))
    );
    assert!(!meter.calibration().await.unwrap().calibrated);

    meter.set_window(ms(50)).await.unwrap();
    assert_eq!(meter.window().await.unwrap(), ms(50));
    let e = meter.set_window(ms(0)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    let deadband = MeterDeadband {
        voltage: mv(100),
        current: Ampere::new(Prefix::Milli, 20),
    };
    meter.set_deadband(deadband.clone()).await.unwrap();
    assert_eq!(meter.deadband().await.unwrap(), deadband);
}

/// A calibration (FW-9) is stored once, replaced only when asked, inside its limits, and a settings reset keeps it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn meter_calibration() {
    let (mock, dongle) = start("core/calibration").await;
    let meter = dongle.meter();
    let constants = |offset: i32| MeterCalibration {
        // what is stored is calibrated, whatever the host says here
        calibrated: false,
        vbus_in_offset: mv(offset),
        vbus_in_gain: ww_si::Fixed::new(-4_000),
        current_offset: Ampere::new(Prefix::Milli, 30),
        current_gain: ww_si::Fixed::new(20_000),
        current_offset_20v: Ampere::new(Prefix::Milli, -60),
        vbus_plug_offset: mv(-7),
        vbus_plug_gain: ww_si::Fixed::new(10_000),
    };
    let stored = |offset: i32| MeterCalibration {
        calibrated: true,
        ..constants(offset)
    };

    // a write that fails stores nothing
    mock.with(|s| s.settings_fault = Some(1)).await;
    let e = meter
        .store_calibration(constants(12), false)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Fault);
    assert!(!meter.calibration().await.unwrap().calibrated);
    mock.with(|s| s.settings_fault = None).await;

    meter.store_calibration(constants(12), false).await.unwrap();
    assert_eq!(meter.calibration().await.unwrap(), stored(12));

    let e = meter
        .store_calibration(constants(13), false)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    let e = meter
        .store_calibration(constants(101), true)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    assert_eq!(meter.calibration().await.unwrap(), stored(12));

    meter.store_calibration(constants(13), true).await.unwrap();
    dongle.device().settings().reset().await.unwrap();
    assert_eq!(meter.calibration().await.unwrap(), stored(13));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_vbus_timed_cycle_and_pulse() {
    let (mock, dongle) = start("core/plug-timed").await;
    let plug = dongle.plug();
    let us = |v: i32| Second::new(Prefix::Micro, v);

    // both need VBUS on by mode, as vbus_cycle always did
    let e = plug.vbus_pulse(us(100), None).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);

    plug.set_vbus_mode(VbusMode::ForceOn {
        max_voltage: mv(5_500),
    })
    .await
    .unwrap();
    assert_eq!(
        plug.vbus_cycle(ms(100), false, Some(ms(250)))
            .await
            .unwrap(),
        VbusState::On
    );
    let pulse = plug.vbus_pulse(us(100), Some(ms(5))).await.unwrap();
    assert_eq!(pulse.state, VbusState::On);
    assert_eq!((pulse.off.to_f64(), pulse.late.to_f64()), (100e-6, 0.0));
    let state = mock.state().await;
    assert_eq!((state.vbus_cycles, state.vbus_pulses), (1, 1));

    // out of range: the pulse's off time, `after` of either, refused before anything switches
    for e in [
        plug.vbus_pulse(us(9), None).await.unwrap_err(),
        plug.vbus_pulse(ms(1_001), None).await.unwrap_err(),
        plug.vbus_pulse(us(100), Some(ms(60_001)))
            .await
            .unwrap_err(),
        plug.vbus_cycle(ms(100), false, Some(ms(60_001)))
            .await
            .unwrap_err(),
    ] {
        assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    }
    let state = mock.state().await;
    assert_eq!((state.vbus_cycles, state.vbus_pulses), (1, 1));
}

/// The comparator cuts while a cycle or pulse waits for its off edge: that ends it, VBUS stays off, and nothing counts
/// as run.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cut_ends_a_waiting_cycle() {
    use portwright_core::mock::scene::Scene;
    let mock = MockDevice::start_scene("core/cut-while-waiting", Scene::Phone);
    let dongle = mock.open().await.unwrap();
    let plug = dongle.plug();
    let cut = VbusState::Tripped(GuardTrip::HardwareOverCurrent);
    let on = || portwright_core::vbus::force_on(5.5);
    // below what a host can set, so that the charging phone draws more at once
    mock.with(|s| s.settings.plug_vbus_cut_current = Ampere::new(Prefix::Milli, 1_000))
        .await;
    let state = plug.vbus_cycle(ms(100), false, Some(ms(250))).await;
    assert_eq!(state.unwrap(), cut);
    // the phone starts anew and ramps up to 1 A after about 1.96 s
    plug.set_vbus_mode(on()).await.unwrap();
    mock.advance(Duration::from_millis(1_800)).await;
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);
    let pulse = plug.vbus_pulse(ms(1), Some(ms(400))).await.unwrap();
    assert_eq!((pulse.state, pulse.off.to_f64()), (cut, 0.0));
    let state = mock.state().await;
    assert_eq!((state.vbus_cycles, state.vbus_pulses), (0, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_vbus_guard_and_cycle() {
    let (mock, dongle) = start("core/plug").await;
    let plug = dongle.plug();
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);

    // vbus_cycle needs VBUS to be on by mode
    let e = plug.vbus_cycle(ms(100), false, None).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);

    plug.set_vbus_mode(VbusMode::ForceOn {
        max_voltage: mv(5_500),
    })
    .await
    .unwrap();
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);
    assert_eq!(
        plug.vbus_cycle(ms(100), true, None).await.unwrap(),
        VbusState::On
    );
    let state = mock.state().await;
    assert_eq!(
        (state.vbus_cycles, state.sbu_function),
        (1, SbuFunction::Off)
    );

    // a PD source went to 9 V: over the limit, the cycle refuses with the measured value
    mock.with(|s| s.reading.vbus_in = mv(9_000)).await;
    let e = plug.vbus_cycle(ms(100), false, None).await.unwrap_err();
    let Error::Device { item, error } = &e else {
        panic!("expected a device error, got {e:?}");
    };
    assert_eq!(item, "Plug::vbus_cycle");
    assert_eq!(error.kind, DeviceErrorKind::Refused);
    assert_eq!(
        error.typed::<PowerError>(),
        Some(&PowerError::OverVoltage {
            measured: mv(9_000)
        })
    );

    // switching on above the limit is refused and changes nothing, as `portwright_board::power` does (CORE-6)
    let before = plug.vbus_mode().await.unwrap();
    let e = plug
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    assert_eq!(plug.vbus_mode().await.unwrap(), before);
    // the refused cycle left it off, as the firmware does
    let cut = VbusState::Tripped(GuardTrip::OverVoltage);
    assert_eq!(plug.vbus().await.unwrap(), cut);
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();
    let e = plug
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    assert_eq!(plug.vbus_mode().await.unwrap(), VbusMode::ForceOff);
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);
    let auto = VbusMode::Auto {
        max_voltage: mv(20_000),
        max_current: Ampere::new(Prefix::Milli, 3_000),
        max_power: Watt::new(Prefix::Milli, 60_000),
        trip_delay: ww_si::Millis::new(0),
    };
    plug.set_vbus_mode(auto.clone()).await.unwrap();
    assert_eq!(plug.vbus_mode().await.unwrap(), auto);
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);
    let e = plug
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(48_000),
        })
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_data_orientation_cc() {
    let (_mock, dongle) = start("core/plug_data").await;
    let plug = dongle.plug();
    assert_eq!(plug.data().await.unwrap(), DataPath::Connected);
    plug.set_data(DataPath::Cut).await.unwrap();
    assert_eq!(plug.data().await.unwrap(), DataPath::Cut);
    plug.set_orientation(Orientation::Swapped).await.unwrap();
    assert_eq!(plug.orientation().await.unwrap(), Orientation::Swapped);
    assert_eq!(plug.cc().await.unwrap().polarity, CcPolarity::Unknown);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn header() {
    let (_mock, dongle) = start("core/header").await;
    let header = dongle.header();
    assert_eq!(header.vbus_sw().await.unwrap(), VbusState::Off);
    header
        .set_vbus_sw_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();
    assert_eq!(header.vbus_sw().await.unwrap(), VbusState::On);
    assert_eq!(
        header.vbus_sw_mode().await.unwrap(),
        VbusMode::ForceOn {
            max_voltage: mv(5_500)
        }
    );
    // VBUS_SW bypasses the shunt: `Auto` is refused as the firmware refuses it, and changes nothing
    let e = header
        .set_vbus_sw_mode(VbusMode::Auto {
            max_voltage: mv(5_500),
            max_current: Ampere::new(Prefix::Milli, 1_000),
            max_power: Watt::new(Prefix::Milli, 5_500),
            trip_delay: ww_si::Millis::new(0),
        })
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    assert_eq!(header.vbus_sw().await.unwrap(), VbusState::On);
    header.set_relay(true).await.unwrap();
    assert!(header.relay().await.unwrap());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sbu() {
    let (mock, dongle) = start("core/sbu").await;
    let sbu = dongle.sbu();
    assert_eq!(sbu.function().await.unwrap(), SbuFunction::Off);
    assert_eq!(sbu.level().await.unwrap(), mv(0));
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    assert_eq!(sbu.level().await.unwrap(), mv(3_300));
    sbu.set_pullups(true).await.unwrap();
    assert!(sbu.pullups().await.unwrap());

    mock.with(|s| s.sbu_function = SbuFunction::Swd).await;
    let e = sbu.set_pullups(true).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    sbu.set_pullups(false).await.unwrap();
    sbu.release().await.unwrap();
    assert_eq!(sbu.function().await.unwrap(), SbuFunction::Off);
    assert!(!sbu.pullups().await.unwrap());

    // USB runs on its own levels, not on VIO
    dongle.vio().set_level(mv(0)).await.unwrap();
    sbu.route_usb(true).await.unwrap();
    assert_eq!(sbu.function().await.unwrap(), SbuFunction::Usb);
    sbu.route_usb(false).await.unwrap();
    assert_eq!(sbu.function().await.unwrap(), SbuFunction::Off);

    mock.with(|s| s.expander_down = true).await;
    let e = sbu.route_usb(true).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    assert_eq!(sbu.function().await.unwrap(), SbuFunction::Off);
}

/// A push-pull output and an open-drain or pulled line exclude each other on the two SBU lines, and VIO going off
/// takes the lines from the function that has them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_gpio_ways_exclude_each_other() {
    use portwright_core::ww_gpio::{Level, Mode, Pull};
    let (_mock, dongle) = start("core/plug_gpio_ways").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let gpio = dongle.gpio(Side::Plug);
    let high = Some(Level::High);
    gpio.set_mode(0, Mode::PushPullOutput, high).await.unwrap();
    let e = gpio
        .set_mode(1, Mode::OpenDrainOutput, high)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("excludes open drain"), "{e}");
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    assert_eq!(gpio.mode(1).await.unwrap(), Mode::Analog);
    gpio.set_mode(1, Mode::Input, None).await.unwrap();
    assert_eq!(gpio.input_level(0).await.unwrap(), Level::High);

    // both open drain: low is driven, high needs a pull-up
    dongle.sbu().release().await.unwrap();
    gpio.set_mode(0, Mode::OpenDrainOutput, high).await.unwrap();
    assert_eq!(gpio.input_level(0).await.unwrap(), Level::Low);
    dongle.sbu().set_pullups(true).await.unwrap();
    assert_eq!(gpio.input_level(0).await.unwrap(), Level::High);
    gpio.set_mode(1, Mode::Input, None).await.unwrap();
    gpio.set_pull(1, Pull::Up).await.unwrap();
    assert_eq!(gpio.input_level(1).await.unwrap(), Level::High);

    dongle.vio().set_level(mv(0)).await.unwrap();
    let e = gpio.input_level(0).await.unwrap_err();
    assert!(e.is_vio_off(), "{e}");
}

/// `drive` keeps an output's kind and makes any other pin a push-pull output; `flip` leaves an input alone.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn gpio_drive_and_flip() {
    use portwright_core::ww_gpio::{Level, Mode};
    let (_mock, dongle) = start("core/gpio_drive").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let gpio = dongle.gpio(Side::Header);
    assert_eq!(gpio.flip(3).await.unwrap(), Err(Mode::Analog));
    gpio.drive(3, Level::High).await.unwrap();
    assert_eq!(gpio.mode(3).await.unwrap(), Mode::PushPullOutput);
    assert_eq!(gpio.input_level(3).await.unwrap(), Level::High);
    assert_eq!(gpio.flip(3).await.unwrap(), Ok(()));
    assert_eq!(gpio.input_level(3).await.unwrap(), Level::Low);

    let high = Some(Level::High);
    gpio.set_mode(0, Mode::OpenDrainOutput, high).await.unwrap();
    gpio.drive(0, Level::Low).await.unwrap();
    assert_eq!(gpio.mode(0).await.unwrap(), Mode::OpenDrainOutput);
    assert_eq!(gpio.output_level(0).await.unwrap(), Level::Low);
}

/// The bus gives its pins back after a transfer, a refused one included.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn i2c_as_master_frees_the_pins() {
    use portwright_core::mock::scene::Scene;
    let mock = MockDevice::start_scene("core/as_master", Scene::I2cSensor);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_volts(3.3).await.unwrap();
    let i2c = dongle.i2c(Side::Plug);
    let found = i2c.as_master(100_000, i2c.scan()).await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
    let nobody = portwright_core::ww_i2c::I2cAddress::seven(0x10).unwrap();
    i2c.as_master(100_000, i2c.read(nobody, &[], 1))
        .await
        .unwrap_err();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn adc_channels_are_found_by_name_or_index() {
    use portwright_core::adc::{channels, find};
    let (_mock, dongle) = start("core/adc_find").await;
    let all = channels(&dongle).await.unwrap();
    assert_eq!(find(&all, "VBUS_IN").unwrap().name, "vbus_in");
    assert_eq!(find(&all, "1").unwrap().index, 1);
    assert_eq!(find(&all, "vbus"), None);
    assert_eq!(find(&all, "200"), None);
}

/// Every holder of a disconnected dongle gets an error, not a hang.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_disconnected_dongle_refuses_calls() {
    let (_mock, dongle) = start("core/disconnect").await;
    dongle.disconnect().await.unwrap();
    dongle.device().uid().await.unwrap_err();
}

/// What `inputs.events` brings next: an event with its device time in ms, or the units of a gap.
async fn next_input(
    events: &mut portwright_core::client::observe::Stream<InputEvent>,
) -> (Option<InputEvent>, u64) {
    use wire_weaver_client::StreamEvent;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(10), events.recv_event())
            .await
            .expect("an event is on its way")
            .unwrap();
        match event {
            StreamEvent::Item { value, t, .. } => {
                let t = t.expect("the device stamps its events").to_f64();
                return (Some(value), (t * 1e3).round() as u64);
            }
            StreamEvent::Gap { units, .. } => return (None, units),
            _ => {}
        }
    }
}

/// The button's 32-bit time started over three times before the click.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn input_events_go_on_from_the_clock() {
    let uptime = Duration::from_secs(4 * 60 * 60);
    let mut state = MockState::default();
    state.set_uptime(uptime);
    let (mock, dongle) = start_at("core/input-events-old", state).await;
    let mut clock = dongle.device().clock().await.unwrap();
    let mut events = dongle.inputs().events().await.unwrap();
    mock.with(|s| s.click_button(300)).await;
    let (pressed, pressed_ms) = next_input(&mut events).await;
    assert_eq!(pressed, Some(InputEvent::Pressed));
    let t_s = clock.time_s(&Second::milli(pressed_ms)).unwrap();
    // the turns before the reading are not known (FW-124)
    let since_s = t_s - uptime.as_secs_f64() % (2f64.powi(32) / 1e6);
    assert!((0.0..1.0).contains(&since_s), "{since_s} s after the open");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn input_events_carry_every_edge() {
    let (mock, dongle) = start("core/input-events").await;
    // before the open: not for this host
    mock.with(|s| s.click_button(150)).await;
    let mut events = dongle.inputs().events().await.unwrap();
    mock.with(|s| s.click_button(300)).await;
    let (pressed, pressed_ms) = next_input(&mut events).await;
    assert_eq!(pressed, Some(InputEvent::Pressed));
    let (released, released_ms) = next_input(&mut events).await;
    assert_eq!(released, Some(InputEvent::Released { held: ms(300) }));
    assert_eq!(released_ms - pressed_ms, 300);

    // moved with the button held: seen after the release
    mock.with(|s| {
        s.press_button();
        s.move_switch(SwitchPosition::B);
    })
    .await;
    assert_eq!(next_input(&mut events).await.0, Some(InputEvent::Pressed));
    assert_eq!(dongle.inputs().switch().await.unwrap(), SwitchPosition::A);
    assert!(dongle.inputs().button().await.unwrap().pressed);
    mock.with(|s| s.release_button()).await;
    let (released, _) = next_input(&mut events).await;
    assert!(matches!(released, Some(InputEvent::Released { .. })));
    let to = SwitchPosition::B;
    assert_eq!(
        next_input(&mut events).await.0,
        Some(InputEvent::Switched { to })
    );
    assert_eq!(dongle.inputs().switch().await.unwrap(), to);
}

/// A click of 150 ms and what came of it; panics when the dongle says nothing about an action.
async fn click(
    mock: &MockDevice,
    events: &mut portwright_core::client::observe::Stream<InputEvent>,
) -> (ButtonAction, ActionOutcome, u64) {
    mock.with(|s| s.click_button(150)).await;
    let (mut pressed_ms, mut acted, mut released) = (0, None, false);
    while acted.is_none() || !released {
        match next_input(events).await {
            (Some(InputEvent::Pressed), t_ms) => pressed_ms = t_ms,
            (Some(InputEvent::Released { .. }), _) => released = true,
            (Some(InputEvent::Acted { action, outcome }), t_ms) => {
                acted = Some((action, outcome, t_ms - pressed_ms));
            }
            other => panic!("no part of a click: {other:?}"),
        }
    }
    acted.expect("the loop ends with it")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_toggles_vbus_as_the_computer_left_it() {
    use ButtonAction::ToggleVbus;
    let (mock, dongle) = start("core/button-vbus").await;
    let (inputs, plug) = (dongle.inputs(), dongle.plug());
    let mut events = inputs.events().await.unwrap();
    inputs.set_button_action(ToggleVbus).await.unwrap();
    let force_off = ActionOutcome::Power(PowerError::ForceOff);
    assert_eq!(
        click(&mock, &mut events).await,
        (ToggleVbus, force_off.clone(), 0)
    );

    let on = portwright_core::vbus::force_on(5.5);
    plug.set_vbus_mode(on.clone()).await.unwrap();
    assert_eq!(click(&mock, &mut events).await.1, ActionOutcome::Done);
    assert_eq!(plug.vbus_mode().await.unwrap(), VbusMode::ForceOff);
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);
    assert_eq!(click(&mock, &mut events).await.1, ActionOutcome::Done);
    assert_eq!(plug.vbus_mode().await.unwrap(), on, "the mode put away");
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);

    // the guard refuses a press as it refuses the call, and the mode waits for the next one
    click(&mock, &mut events).await;
    mock.with(|s| s.reading.vbus_in = mv(9_000)).await;
    let over = PowerError::OverVoltage {
        measured: mv(9_000),
    };
    assert_eq!(
        click(&mock, &mut events).await.1,
        ActionOutcome::Power(over)
    );
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);
    mock.with(|s| s.reading.vbus_in = mv(5_000)).await;
    assert_eq!(click(&mock, &mut events).await.1, ActionOutcome::Done);

    // what the computer switches off stays off, also after a press switched it off first
    click(&mock, &mut events).await;
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();
    assert_eq!(click(&mock, &mut events).await.1, force_off);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_cycles_vbus_once_and_never_out_of_a_trip() {
    let (mock, dongle) = start("core/button-cycle").await;
    let (inputs, plug) = (dongle.inputs(), dongle.plug());
    let mut events = inputs.events().await.unwrap();
    inputs
        .set_button_action(ButtonAction::CycleVbus)
        .await
        .unwrap();
    plug.set_vbus_mode(portwright_core::vbus::force_on(5.5))
        .await
        .unwrap();
    assert_eq!(
        click(&mock, &mut events).await,
        (ButtonAction::CycleVbus, ActionOutcome::Done, 500),
        "told at the end of the cycle"
    );
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);
    assert_eq!(mock.state().await.vbus_cycles, 1);

    let tripped = VbusState::Tripped(portwright_core::api::GuardTrip::OverCurrent);
    mock.with(move |s| s.plug_vbus = tripped).await;
    for action in [ButtonAction::CycleVbus, ButtonAction::ToggleVbus] {
        inputs.set_button_action(action).await.unwrap();
        assert_eq!(
            click(&mock, &mut events).await.1,
            ActionOutcome::Power(PowerError::Latched)
        );
    }
    assert_eq!(plug.vbus().await.unwrap(), tripped);
    assert_eq!(mock.state().await.vbus_cycles, 1);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_press_toggles_data_while_the_expander_answers() {
    let (mock, dongle) = start("core/button-data").await;
    let (inputs, plug) = (dongle.inputs(), dongle.plug());
    let mut events = inputs.events().await.unwrap();
    inputs
        .set_button_action(ButtonAction::ToggleData)
        .await
        .unwrap();
    for path in [DataPath::Cut, DataPath::Connected] {
        assert_eq!(click(&mock, &mut events).await.1, ActionOutcome::Done);
        assert_eq!(plug.data().await.unwrap(), path);
    }
    mock.with(|s| s.stop_expander()).await;
    assert_eq!(
        click(&mock, &mut events).await.1,
        ActionOutcome::Refused(portwright_core::api::Cause::ExpanderBus)
    );
    assert_eq!(plug.data().await.unwrap(), DataPath::Connected);
}

/// Held into a start, the button does nothing; the next press does what the setting says.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_button_held_at_the_start_does_not_act() {
    let (mock, dongle) = start("core/button-start").await;
    let settings = dongle.device().settings();
    settings
        .set_plug_vbus_at_boot(portwright_core::vbus::force_on(5.5))
        .await
        .unwrap();
    settings
        .set_button_action(ButtonAction::ToggleVbus)
        .await
        .unwrap();
    let state = mock
        .with(|s| {
            s.press_button();
            s.reset(portwright_core::mock::ResetCause::Watchdog);
            s.hold_inputs(600);
            s.release_button();
            s.plug_vbus
        })
        .await;
    assert_eq!(state, VbusState::On, "as the setting at boot has it");
    mock.with(|s| s.click_button(150)).await;
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::Off);
}

/// The firmware keeps 8 edges for a busy link: the oldest go and the stream tells how many.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn input_events_that_do_not_fit_are_a_gap() {
    let (mock, dongle) = start("core/input-gap").await;
    let mut events = dongle.inputs().events().await.unwrap();
    mock.with(|s| {
        for _ in 0..6 {
            s.click_button(150);
        }
    })
    .await;
    assert_eq!(next_input(&mut events).await, (None, 4));
    for _ in 0..4 {
        assert_eq!(next_input(&mut events).await.0, Some(InputEvent::Pressed));
        let (released, _) = next_input(&mut events).await;
        assert_eq!(released, Some(InputEvent::Released { held: ms(150) }));
    }
    assert_eq!(dongle.inputs().button().await.unwrap().presses, 6);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn inputs_unknown_and_after_a_restart() {
    let (mock, dongle) = start("core/input-unknown").await;
    let inputs = dongle.inputs();
    mock.with(|s| {
        s.click_button(150);
        s.move_switch(SwitchPosition::B);
        s.faults.button_mv = Some(1_000);
        s.hold_inputs(600);
    })
    .await;
    let e = inputs.button().await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Timeout);
    let e = inputs.switch().await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Timeout);
    mock.with(|s| {
        s.faults.button_mv = None;
        s.press_button();
    })
    .await;
    assert_eq!(inputs.button().await.unwrap().presses, 2);

    // held through a restart: no press, and no switch until the release
    dongle
        .device()
        .reboot(ww_dfu::BootTarget::App)
        .await
        .unwrap();
    let (button, switch) = mock.with(|s| (s.button(), s.switch())).await;
    let button = button.expect("the button is read while held");
    assert_eq!((button.pressed, button.presses), (true, 0));
    assert_eq!(switch, None);
    let (button, switch) = mock
        .with(|s| {
            s.release_button();
            (s.button(), s.switch())
        })
        .await;
    assert_eq!(button.expect("released").presses, 0);
    assert_eq!(switch, Some(SwitchPosition::B));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn inputs_hub_swd() {
    let (mock, dongle) = start("core/inputs").await;
    let inputs = dongle.inputs();
    mock.with(|s| {
        for _ in 0..3 {
            s.click_button(150);
        }
        s.move_switch(SwitchPosition::B);
    })
    .await;
    let button = inputs.button().await.unwrap();
    assert_eq!((button.pressed, button.presses), (false, 3));
    assert_eq!(button.last_held, ms(150));
    assert_eq!(inputs.switch().await.unwrap(), SwitchPosition::B);

    let hub = dongle.hub();
    assert_eq!(hub.state().await.unwrap().phase, HubPhase::Attached);
    hub.recover().await.unwrap();
    let state = hub.state().await.unwrap();
    assert_eq!(
        (state.recoveries, state.last_cause),
        (1, Some(HubLoss::Requested))
    );

    let swd = dongle.swd();
    assert_eq!(swd.mode().await.unwrap(), SwdMode::BitBang);
    let e = swd.set_mode(SwdMode::Spi).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    assert_eq!(swd.mode().await.unwrap(), SwdMode::BitBang);
    assert_eq!(swd.session().await.unwrap(), SwdSession::Idle);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn io_levels_served() {
    let (_mock, dongle) = start("core/io").await;
    // the arrays have their shape, the items answer Unimplemented until their pieces land
    let indices = dongle.client().uart_valid_indices().read().await.unwrap();
    assert!(
        format!("{indices:?}").contains('2'),
        "uart[0..2]: {indices:?}"
    );
    // both I2C buses are served (API-16): without `configure` they are not masters
    for side in [Side::Plug, Side::Header] {
        let e = dongle.i2c(side).scan().await.unwrap_err();
        assert_eq!(device_kind(e), DeviceErrorKind::WrongState);
    }
    // both GPIO banks are served (API-15)
    assert_eq!(dongle.gpio(Side::Plug).name().await.unwrap(), "plug");
    assert_eq!(dongle.gpio(Side::Header).name().await.unwrap(), "header");
    dongle.gpio(Side::Header).input_level(3).await.unwrap();
}

/// A reboot opens the relay and switches the header's VBUS_SW off: the enables return to their pull-downs, and rev B's
/// I/O expander resets with the MCU.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reboot_opens_the_relay_and_header_vbus() {
    let (mock, dongle) = start("core/reboot-header").await;
    let header = dongle.header();
    header.set_relay(true).await.unwrap();
    header
        .set_vbus_sw_mode(portwright_core::vbus::force_on(5.5))
        .await
        .unwrap();
    assert_eq!(header.vbus_sw().await.unwrap(), VbusState::On);
    dongle
        .device()
        .reboot(ww_dfu::BootTarget::App)
        .await
        .unwrap();
    let (relay, vbus) = mock.with(|s| (s.relay, s.header_vbus)).await;
    assert_eq!((relay, vbus), (false, VbusState::Off));
}

/// A reset from outside (CORE-30) does what a reboot does: the count goes up and every output is off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reset_from_outside_switches_the_outputs_off() {
    let (mock, dongle) = start("core/reset-outside").await;
    let boots = dongle.device().boot_count().await.unwrap();
    let header = dongle.header();
    header.set_relay(true).await.unwrap();
    header
        .set_vbus_sw_mode(portwright_core::vbus::force_on(5.5))
        .await
        .unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    mock.with(|s| s.reset(ww_firmware_info::ResetCause::Pin))
        .await;
    assert!(!header.relay().await.unwrap());
    assert_eq!(header.vbus_sw().await.unwrap(), VbusState::Off);
    assert_eq!(mock.with(|s| s.vio_mv).await, 0);
    assert_eq!(dongle.device().boot_count().await.unwrap(), boots + 1);
    let reset = dongle.device().last_reset().await.unwrap();
    assert_eq!(reset.cause, ww_firmware_info::ResetCause::Pin);
}

/// A jig's I2C target answers with its byte, and only a dongle set to its way round of the plug finds it (CORE-30).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jig_target_answers_one_way_round() {
    let (mock, dongle) = start("core/outside-i2c").await;
    let target = portwright_core::mock::OutsideTarget {
        address: 0x50,
        byte: 0xA5,
        is_swapped: true,
    };
    mock.with(move |s| s.outside.i2c = Some(target)).await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let address = ww_i2c::I2cAddress::seven(0x50).unwrap();
    let i2c = dongle.i2c(Side::Plug);
    for (way, found) in [
        (Orientation::Normal, vec![]),
        (Orientation::Swapped, vec![address]),
    ] {
        dongle.sbu().release().await.unwrap();
        dongle.sbu().set_pullups(true).await.unwrap();
        dongle.plug().set_orientation(way).await.unwrap();
        i2c.master(400_000).await.unwrap();
        assert_eq!(i2c.scan().await.unwrap(), found, "{way:?}");
    }
    assert_eq!(i2c.read(address, &[0], 2).await.unwrap(), vec![0xA5; 2]);
}

/// What a jig puts on the receptacle's CC shows in UCPD1 alone (CORE-30).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn jig_levels_on_cc_show_in_ucpd1() {
    let (mock, dongle) = start("core/outside-cc").await;
    mock.with(|s| s.outside.ucpd1 = [2, 1]).await;
    let debug = dongle.debug();
    let receptacle = debug.ucpd(UcpdPort::Ucpd1).await.unwrap();
    assert_eq!((receptacle.cc1, receptacle.cc2), (2, 1));
    let plug = debug.ucpd(UcpdPort::Ucpd2).await.unwrap();
    assert_eq!((plug.cc1, plug.cc2), (0, 0));
}

/// An I/O expander that stops answering (FW-96) leaves its switches off and refuses to switch them on, with the reason.
/// Off is always accepted.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expander_that_stops_switches_off_and_refuses() {
    let (mock, dongle) = start("core/expander-down").await;
    let (header, plug) = (dongle.header(), dongle.plug());
    let on = || portwright_core::vbus::force_on(5.5);
    header.set_vbus_sw_mode(on()).await.unwrap();
    header.set_relay(true).await.unwrap();
    plug.set_data(DataPath::Cut).await.unwrap();
    mock.with(|s| s.stop_expander()).await;
    assert_eq!(header.vbus_sw().await.unwrap(), VbusState::Fault);
    assert!(!header.relay().await.unwrap());
    assert_eq!(plug.data().await.unwrap(), DataPath::Connected);

    let off = Second::new(Prefix::Milli, 10);
    for (what, e) in [
        ("relay", header.set_relay(true).await.unwrap_err()),
        ("VBUS_SW", header.set_vbus_sw_mode(on()).await.unwrap_err()),
        ("data", plug.set_data(DataPath::Cut).await.unwrap_err()),
        ("cycle", plug.usb_cycle(off, false).await.unwrap_err()),
    ] {
        let text = e.to_string();
        assert!(
            text.contains("the I/O expander does not answer"),
            "{what}: {text}"
        );
        assert_eq!(device_kind(e), DeviceErrorKind::Refused, "{what}");
    }
    header.set_relay(false).await.unwrap();
    header.set_vbus_sw_mode(VbusMode::ForceOff).await.unwrap();
    plug.set_data(DataPath::Connected).await.unwrap();
}

/// A board that runs from the plug (FW-102) refuses to switch plug VBUS on, with the reason, until the device there
/// stops supplying; the computer that came later has everything else.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_vbus_refused_while_the_device_supplies() {
    let state = || {
        let mut s = MockState::default();
        s.boot_from_plug(5_000);
        s
    };
    let (mock, dongle) = start_at("core/plug-sink", state()).await;
    let (plug, debug) = (dongle.plug(), dongle.debug());
    let on = || portwright_core::vbus::force_on(5.5);
    let source = || PdSource::Source {
        max_current: Ampere::new(Prefix::Milli, 1_000),
        sender_response: None,
    };
    let plug_cc = async || mock.with(|s| s.ucpd_role[1]).await;
    assert_eq!(plug_cc().await, CcRole::Rd);
    assert_eq!(dongle.meter().vbus_plug().await.unwrap(), mv(5_000));
    for (what, e) in [
        ("on", plug.set_vbus_mode(on()).await.unwrap_err()),
        ("pulse", plug.vbus_pulse(ms(1), None).await.unwrap_err()),
        ("usb", plug.usb_cycle(ms(10), true).await.unwrap_err()),
    ] {
        let text = e.to_string();
        assert!(
            text.contains("the device on the plug supplies VBUS"),
            "{what}: {text}"
        );
        assert_eq!(device_kind(e), DeviceErrorKind::Refused, "{what}");
    }
    let e = plug.set_pd_source(source()).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    let e = debug
        .ucpd_role(UcpdPort::Ucpd2, CcRole::Off)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    // off is always accepted, and a cycle of the data lines alone needs no VBUS
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();
    plug.usb_cycle(ms(10), false).await.unwrap();
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);

    mock.with(|s| s.set_plug_supply(0)).await;
    assert_eq!(plug_cc().await, CcRole::Off);
    plug.set_vbus_mode(on()).await.unwrap();
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);

    // a device that supplies a board with a computer already there changes nothing
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();
    mock.with(|s| s.set_plug_supply(5_000)).await;
    assert_eq!(plug_cc().await, CcRole::Off);
    plug.set_pd_source(source()).await.unwrap();
}

/// A device that holds the plug's VBUS above the computer's (FW-112): nothing that drives plug VBUS switches it on; the
/// header's switch is not concerned.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_vbus_never_feeds_the_computer() {
    let (mock, dongle) = start("core/reverse-power").await;
    let (plug, header) = (dongle.plug(), dongle.header());
    let settings = dongle.device().settings();
    let on = || portwright_core::vbus::force_on(5.5);
    let cut = VbusState::Tripped(GuardTrip::ReversePower);

    // the device supplies 9 V before the switch goes on
    mock.with(|s| s.set_plug_supply(9_000)).await;
    let e = plug.set_vbus_mode(on()).await.unwrap_err();
    let text = e.to_string();
    assert!(
        text.contains("plug VBUS at 9 V, above the computer's 5 V"),
        "{text}"
    );
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);
    let source = PdSource::Source {
        max_current: Ampere::new(Prefix::Milli, 1_000),
        sender_response: None,
    };
    let e = plug.set_pd_source(source).await.unwrap_err();
    assert!(e.to_string().contains("above the computer's"), "{e}");
    header.set_vbus_sw_mode(on()).await.unwrap();
    assert_eq!(header.vbus_sw().await.unwrap(), VbusState::On);

    // it starts to supply while the switch is on, which the closed switch hides: the off time of any cycle shows it
    for what in ["cycle", "pulse", "usb"] {
        mock.with(|s| s.set_plug_supply(0)).await;
        plug.set_vbus_mode(on()).await.unwrap();
        mock.with(|s| s.set_plug_supply(9_000)).await;
        assert_eq!(plug.vbus().await.unwrap(), VbusState::On, "{what}");
        let e = match what {
            "cycle" => plug.vbus_cycle(ms(50), false, None).await.unwrap_err(),
            "pulse" => plug.vbus_pulse(ms(50), None).await.unwrap_err(),
            _ => plug.usb_cycle(ms(50), true).await.unwrap_err(),
        };
        let text = e.to_string();
        assert!(text.contains("above the computer's"), "{what}: {text}");
        assert_eq!(plug.vbus().await.unwrap(), cut, "{what}");
        assert_eq!(plug.data().await.unwrap(), DataPath::Connected, "{what}");
    }
    mock.with(|s| s.set_plug_supply(0)).await;
    assert_eq!(plug.vbus().await.unwrap(), cut, "a trip latches");
    // a pulse shorter than two ADC updates ends before the guard can see the supply
    plug.set_vbus_mode(on()).await.unwrap();
    mock.with(|s| s.set_plug_supply(9_000)).await;
    let pulse = plug.vbus_pulse(ms(1), None).await.unwrap();
    assert_eq!(pulse.state, VbusState::On, "a known limit");
    mock.with(|s| s.set_plug_supply(0)).await;

    // the margin is a setting: 6.5 V passes at 2 V and not at 1 V
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();
    settings
        .set_plug_vbus_reverse_margin(mv(2_000))
        .await
        .unwrap();
    mock.with(|s| s.set_plug_supply(6_500)).await;
    plug.set_vbus_mode(on()).await.unwrap();
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();
    settings
        .set_plug_vbus_reverse_margin(mv(1_000))
        .await
        .unwrap();
    plug.set_vbus_mode(on()).await.unwrap_err();
    for margin in [mv(799), mv(5_001)] {
        let e = settings
            .set_plug_vbus_reverse_margin(margin)
            .await
            .unwrap_err();
        assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    }
}

/// `plug_vbus_at_boot` goes through the same check (FW-112).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_vbus_at_boot_never_feeds_the_computer() {
    let (mock, dongle) = start("core/reverse-power-boot").await;
    let settings = dongle.device().settings();
    settings
        .set_plug_vbus_at_boot(portwright_core::vbus::force_on(5.5))
        .await
        .unwrap();
    mock.with(|s| s.set_plug_supply(9_000)).await;
    dongle
        .device()
        .reboot(ww_dfu::BootTarget::App)
        .await
        .unwrap();
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::Off);
}

/// Rev B's hub boots in its default mode (FW-52): attached, nothing on SMBus.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn hub_in_default_mode_on_rev_b() {
    let (_mock, dongle) = start("core/hub-rev-b").await;
    assert_eq!(
        dongle.hub().state().await.unwrap().phase,
        HubPhase::Attached
    );
    let e = dongle.debug().hub_read(0x00, 4).await.unwrap_err();
    let Error::Device { error, .. } = &e else {
        panic!("{e:?}")
    };
    assert_eq!(error.typed::<DebugError>(), Some(&DebugError::Nack));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn debug() {
    let state = MockState {
        // a hub that answers on SMBus, which the board's does not in its default mode (FW-52)
        hub_regs: (0..=255).collect(),
        ..MockState::default()
    };
    let (mock, dongle) = start_at("core/debug", state).await;
    let debug = dongle.debug();
    let net = |name: &str| {
        portwright_core::nets::pin(name).unwrap_or_else(|| panic!("{name} in the table"))
    };
    let free = net("VBUS_PLUG_S");
    let state = debug
        .pin_set(free, PinMode::PushPull, Some(Level::High))
        .await
        .unwrap();
    assert_eq!((state.moder, state.output), (1, true));
    assert_eq!(debug.pin_get(free).await.unwrap(), state);
    let state = debug.pin_af(free, 4).await.unwrap();
    assert_eq!((state.moder, state.af), (2, 4));

    let e = debug.pin_af(free, 8).await.unwrap_err();
    assert!(
        e.to_string().ends_with(": Invalid argument: AF 0..=7"),
        "{e}"
    );
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument, "AF 0..=7");
    for held in ["LED_RED", "GPIO_H1", "RCPT_CC1"] {
        let e = debug
            .pin_set(net(held), PinMode::Input, None)
            .await
            .unwrap_err();
        assert_eq!(device_kind(e), DeviceErrorKind::InUse, "{held}");
    }

    for refused in ["NRST", "USB_DP", "SWDIO", "PWR_EN", "SBU1_GPIO_PP"] {
        let e = debug
            .pin_set(net(refused), PinMode::Input, None)
            .await
            .unwrap_err();
        assert_eq!(device_kind(e), DeviceErrorKind::Refused, "{refused}");
    }
    let bad = McuPin {
        port: GpioPort::B,
        pin: 16,
    };
    assert_eq!(
        device_kind(debug.pin_get(bad).await.unwrap_err()),
        DeviceErrorKind::InvalidArgument
    );

    let pins = debug.pins().await.unwrap();
    assert_eq!(pins.ports.len(), 6);
    let a = &pins.ports[0];
    assert_eq!(
        (a.port, (a.moder >> 10) & 3, (a.odr >> 5) & 1),
        (GpioPort::A, 2, 1),
        "PA5 in the dump"
    );
    let boot = debug.boot_pins().await.unwrap();
    assert_eq!(
        boot.ports[0].moder, 0xEBFF_FFFF,
        "all analog at reset but SWD"
    );
    assert_eq!(boot.ports[1].moder, u32::MAX);

    assert_eq!(
        debug.hub_read(0x10, 4).await.unwrap(),
        vec![0x10, 0x11, 0x12, 0x13]
    );
    debug.hub_write(0x10, &[0xAA, 0xBB]).await.unwrap();
    assert_eq!(debug.hub_read(0x10, 2).await.unwrap(), vec![0xAA, 0xBB]);
    let e = debug.hub_read(0xFF, 8).await.unwrap_err();
    let Error::Device { error, .. } = &e else {
        panic!("{e:?}")
    };
    assert_eq!(error.typed::<DebugError>(), Some(&DebugError::Nack));
    assert!(
        debug.hub_write(0, &[0; 33]).await.is_err(),
        "at most 32 bytes"
    );
    let e = debug.hub_write(0xFF, &[0x01]).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused, "STATUS/COMMAND");

    let e = debug
        .ucpd_role(UcpdPort::Ucpd1, CcRole::Rp3A0)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    assert_eq!(
        debug
            .ucpd_role(UcpdPort::Ucpd2, CcRole::Rd)
            .await
            .unwrap()
            .cr,
        2 << 10 | 1 << 9,
        "CCENABLE CC2 only, ANAMODE sink"
    );
    let cr = debug.ucpd(UcpdPort::Ucpd2).await.unwrap().cr;
    assert_eq!(portwright_core::debug::role_of(cr), Some(CcRole::Rd));

    debug
        .led_set(
            Led::Status,
            LedMode::Blink {
                on: ww_si::Millis::new(100),
                off: ww_si::Millis::new(400),
            },
        )
        .await
        .unwrap();
    assert_eq!(
        mock.state().await.leds[1],
        LedMode::Blink {
            on: ww_si::Millis::new(100),
            off: ww_si::Millis::new(400)
        }
    );

    assert_eq!(
        debug.reg_read(0x4002_1000, 2).await.unwrap(),
        vec![0x4002_1000, 0x4002_1004],
        "RCC: the mock answers addresses"
    );
    assert_eq!(
        debug.reg_read(0x5000_0000, 1).await.unwrap(),
        vec![pins.ports[0].moder],
        "GPIOA_MODER from the pin model"
    );
    let e = debug.reg_read(0x4000_0C00, 1).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused, "a reserved block");
    let e = debug.reg_read(0x2000_0000, 1).await.unwrap_err();
    assert_eq!(
        device_kind(e),
        DeviceErrorKind::Refused,
        "RAM is not peripheral space"
    );
    let e = debug.reg_read(0x4000_0000, 33).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observe_plug_and_meter() {
    let (mock, dongle) = start("core/observe").await;
    let plug = dongle
        .plug()
        .observe(PlugObserve::default().vbus(on_change(Duration::ZERO)))
        .await;
    let mut plug = plug.expect("observe plug.vbus");
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();
    let got = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let update = plug.recv().await.expect("plug update");
            if update.value.vbus == Some(VbusState::On) {
                return;
            }
        }
    })
    .await;
    assert!(got.is_ok(), "no plug.vbus = On update");

    let mut meter = dongle
        .meter()
        .observe(PowerMeterObserve::default().reading(on_change(Duration::ZERO)))
        .await
        .expect("observe meter.reading");
    mock.with(|s| s.reading.vbus_in = mv(5_100)).await;
    let got = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            let update = meter.recv().await.expect("meter update");
            if update
                .value
                .reading
                .as_ref()
                .is_some_and(|r| matches!(r, BatchedOwned::One(r) if r.vbus_in == mv(5_100)))
            {
                return;
            }
        }
    })
    .await;
    assert!(got.is_ok(), "no meter.reading update");
}

/// A client that does not pace the clock, as a generic one: what it observes comes with [MockDevice::play] (CORE-34).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn play_sends_to_a_client_that_does_not_pace() {
    let (mock, dongle) = start_at(
        "core/play",
        portwright_core::mock::scene::Scene::Phone.state(),
    )
    .await;
    let observed = PlugObserve::default().vbus(on_change(Duration::ZERO));
    let mut plug = dongle
        .plug()
        .observe(observed)
        .await
        .expect("observe plug.vbus")
        .into_inner();
    let mut next = async || {
        let update = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                if let ObserveEvent::Update(update) = plug.recv_event().await.expect("a plug event")
                {
                    return update.value.vbus;
                }
            }
        });
        update.await.expect("an update after play")
    };
    assert!(mock.play(Duration::ZERO).await, "the value now");
    assert_eq!(next().await, Some(VbusState::On));
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOff)
        .await
        .unwrap();
    let before = mock.scene_clock().await.expect("the scene's clock");
    assert!(mock.play(Duration::from_millis(5)).await, "the change");
    assert_eq!(next().await, Some(VbusState::Off));
    assert_eq!(mock.scene_clock().await, Some(before + 5_000));
}

/// A firmware without `meter-samples` says so when a host connects: asking for samples fails before sending, by the
/// feature's name, and the other modes work.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn meter_samples_on_an_image_without_them() {
    let mock = MockDevice::start_without_samples("core/meter-no-samples");
    let dongle = mock.open().await.expect("open the mock");
    let Err(e) = dongle
        .meter()
        .observe_samples(Duration::from_millis(20))
        .await
    else {
        panic!("samples on an image without them");
    };
    assert!(e.is_unimplemented(), "{e:?}");
    assert!(e.to_string().contains("meter-samples"), "{e}");
    dongle
        .meter()
        .observe(Default::default())
        .await
        .expect("observe the meter");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn meter_reading_samples() {
    // the mock takes one sample per step of its clock (1 ms), as the firmware takes one per ADC sequence
    let (mock, dongle) = start("core/meter-samples").await;
    mock.with(|s| s.reading.vbus_in = mv(5_200)).await;
    let mut meter = dongle
        .meter()
        .observe_samples(Duration::from_millis(20))
        .await
        .expect("observe meter.reading samples");
    let rows = tokio::time::timeout(Duration::from_secs(2), async {
        let mut rows = vec![];
        while rows.len() < 20 {
            let u = meter.recv().await.expect("meter update");
            if let Some(reading @ BatchedOwned::Samples(_)) = u.value.reading {
                let paired = reading
                    .into_samples(u.t, u.sample_times.as_deref())
                    .expect("one time per sample");
                rows.extend(paired);
            }
        }
        rows
    })
    .await
    .expect("no batch of samples");
    assert!(rows.iter().all(|(r, _)| r.vbus_in == mv(5_200)));
    let times: Vec<f64> = rows
        .iter()
        .map(|(_, t)| t.as_ref().expect("every sample has its time").to_f64())
        .collect();
    assert!(times.windows(2).all(|w| w[0] < w[1]), "{times:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn meter_record_covers_the_span_on_the_dongles_clock() {
    let (mock, dongle) = start("core/meter-record").await;
    mock.with(|s| s.reading.vbus_in = mv(5_200)).await;
    let record = async |span_ms, every_ms| {
        dongle
            .meter()
            .record(
                Duration::from_millis(span_ms),
                Duration::from_millis(every_ms),
            )
            .await
            .expect("record the meter")
    };

    let rows = record(1_000, 100).await;
    assert!((9..=11).contains(&rows.len()), "{} rows", rows.len());
    assert!(
        rows.iter()
            .all(|r| (r.reading.vbus_in.to_f64() - 5.2).abs() < 1e-3)
    );
    assert_eq!(rows[0].time_s, 0.0);
    assert!(rows.iter().all(|r| r.time_s < 1.0));
    assert!(rows.windows(2).all(|w| w[0].time_s < w[1].time_s));

    // every sample: the mock takes one per ms
    let samples = record(50, 0).await;
    assert!(samples.len() > 40, "{} samples", samples.len());
    assert!(record(0, 100).await.is_empty());
    dongle.close().await.expect("close the mock");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stuck_device_times_out() {
    let (mock, dongle) = start("core/stuck").await;
    mock.drop_requests(true);
    let e = dongle.plug().vbus().await.unwrap_err();
    assert!(matches!(e, Error::Timeout(_)), "{e:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn open_missing_in_process_device() {
    let entry = portwright_core::DeviceEntry::in_process("core/nobody");
    let Err(e) = Dongle::open_entry(entry).await else {
        panic!("opened a device that isn't there");
    };
    assert!(matches!(e, Error::NoDevice(_)), "{e:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn counters_report_with_nothing_to_decode() {
    let (_mock, dongle) = start("core/counters").await;
    // the mock's INFO has no used words: nothing to decode, so no ELF is needed at all (CLI-19)
    let report = dongle
        .device()
        .counters(None, false)
        .await
        .expect("decode counters");
    assert!(report.counters.is_empty());
    assert!(report.warning.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn log_dump_before_the_device_ever_logged() {
    let (_mock, dongle) = start("core/log").await;
    // no session yet (API-10 not implemented by the firmware either): an empty report, not an error, no ELF needed
    let report = dongle
        .device()
        .log_dump(None, false)
        .await
        .expect("dump the log");
    assert!(report.lines.is_empty());
    assert_eq!(report.lost, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn reset_cause_and_clear() {
    let (mock, dongle) = start("core/reset_cause").await;
    let device = dongle.device();
    mock.with(|s| {
        s.last_reset_cause = ww_firmware_info::ResetCause::Watchdog;
        s.last_reset_message = "wdg".into();
        s.boot_count = 3;
    })
    .await;
    let record = device.last_reset().await.unwrap();
    assert_eq!(record.cause, ww_firmware_info::ResetCause::Watchdog);
    assert_eq!(record.message.as_str(), "wdg");
    assert_eq!(device.boot_count().await.unwrap(), 3);

    device.clear_last_reset().await.unwrap();
    assert_eq!(
        device.last_reset().await.unwrap().cause,
        ww_firmware_info::ResetCause::PowerOn
    );
    assert_eq!(device.boot_count().await.unwrap(), 0);
}

/// `uart[1]` of the mock loops its tx credit sink back to its counted rx stream, as the firmware does with a jumper
/// on the header: the sink goes on through `disconnect().keep_streams()` and `reconnect()`, and every byte reaches
/// the line exactly once and in order (what the device could not give the host while it was away is a counted gap).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn header_uart_loops_back_and_survives_reconnects() {
    use wire_weaver_client::StreamEvent;
    let (_mock, dongle) = start("mock/uart_loopback").await;
    let uart = dongle.client().uart(1);
    let mut rx = uart.rx().call().await.unwrap();
    let mut tx = uart.tx().await.unwrap();
    let data: Vec<u8> = (0..30_000u32).map(|i| (i * 7 + i / 251) as u8).collect();
    for (n, piece) in data.chunks(256).enumerate() {
        tx.send_bytes(piece).await.unwrap();
        if n % 40 == 39 {
            dongle
                .client()
                .cmd
                .disconnect()
                .keep_streams()
                .await
                .unwrap();
            // the rx stream resumes with the sink
            assert_eq!(dongle.client().cmd.reconnect().await.unwrap(), 2);
        }
    }
    tx.flush().await.unwrap();
    let mut line: Vec<Option<u8>> = vec![None; data.len()];
    let mut seen = 0u64;
    let mut lost = 0u64;
    while seen + lost < data.len() as u64 {
        let event = tokio::time::timeout(Duration::from_secs(5), rx.recv_event())
            .await
            .expect("the line delivers the rest")
            .unwrap();
        match event {
            StreamEvent::Item { pos, value, .. } => {
                for (i, b) in value.bytes.into_inner().into_iter().enumerate() {
                    line[pos as usize + i] = Some(b);
                    seen += 1;
                }
            }
            StreamEvent::Gap { units, .. } => lost += units,
            _ => {}
        }
    }
    assert_eq!(seen + lost, data.len() as u64);
    for (i, b) in line.iter().enumerate() {
        if let Some(b) = b {
            assert_eq!(*b, data[i], "byte {i}");
        }
    }
    // nothing but the in-flight echoes of a drop can be missing
    assert!(lost <= 3 * 2048, "lost {lost}");
}

/// Both `uart[]` share the receive slots (FW-42): a port alone fills all 8 KiB, two get 4 KiB each, and one that opens
/// while the other is full gets its half as that one drains. What finds no room is a counted gap at its place.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn uarts_share_the_receive_buffer() {
    use wire_weaver_client::StreamEvent;
    /// Received and lost units until `$n` are accounted for.
    macro_rules! drain {
        ($rx:expr, $n:expr) => {{
            let (mut events, mut seen, mut lost) = (Vec::new(), 0u64, 0u64);
            while seen + lost < $n {
                match tokio::time::timeout(Duration::from_secs(5), $rx.recv_event())
                    .await
                    .expect("the rest of the bytes")
                    .unwrap()
                {
                    StreamEvent::Item { value, .. } => {
                        let n = value.bytes.into_inner().len() as u64;
                        seen += n;
                        events.push(n as i64);
                    }
                    StreamEvent::Gap { units, .. } => {
                        lost += units;
                        events.push(-(units as i64));
                    }
                    _ => {}
                }
            }
            (seen, lost, events)
        }};
    }
    macro_rules! send {
        ($tx:expr, $n:expr) => {{
            for piece in vec![0x55u8; $n].chunks(256) {
                $tx.send_bytes(piece).await.unwrap();
            }
            $tx.flush().await.unwrap();
        }};
    }
    let (mock, dongle) = start("mock/uart_pool").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let rx_buffer = async |side| {
        let caps = dongle.uart(side).capabilities().await.unwrap();
        caps.rx_buffer.get()
    };
    let (plug, header) = (dongle.client().uart(0), dongle.client().uart(1));
    plug.configure(plug_line(false)).call().await.unwrap();
    let mut header_rx = header.rx().call().await.unwrap();
    let mut header_tx = header.tx().await.unwrap();
    let mut plug_tx = plug.tx().await.unwrap();
    assert_eq!(rx_buffer(Side::Header).await, 8192);
    assert_eq!(rx_buffer(Side::Plug).await, 4096);

    // alone
    mock.with(|s| s.uart_host_reads = false).await;
    send!(header_tx, 10_240);
    // the second one opens while the first is full
    let mut plug_rx = plug.rx().call().await.unwrap();
    assert_eq!(rx_buffer(Side::Header).await, 4096);
    send!(plug_tx, 1024);
    mock.with(|s| s.uart_host_reads = true).await;
    // the oldest slot takes no more bytes, as the device may be sending it: it holds 256 of 512
    send!(header_tx, 256);
    let (seen, lost, events) = drain!(header_rx, 10_240 + 256);
    assert_eq!((seen, lost), (8192, 2304), "{events:?}");
    assert_eq!(events[events.len() - 2..], [-2304, 256]);
    send!(plug_tx, 256);
    let (seen, lost, events) = drain!(plug_rx, 1280);
    assert_eq!((seen, lost), (256, 1024), "{events:?}");

    // both open: half each
    mock.with(|s| s.uart_host_reads = false).await;
    send!(header_tx, 6144);
    send!(plug_tx, 6144);
    mock.with(|s| s.uart_host_reads = true).await;
    send!(header_tx, 256);
    send!(plug_tx, 256);
    for (seen, lost, events) in [drain!(header_rx, 6400), drain!(plug_rx, 6400)] {
        assert_eq!((seen, lost), (4096, 2304), "{events:?}");
    }
}

/// A phone scene (CORE-17): a rev B board with a release firmware, charging current that follows the scene clock, and
/// totals that integrate it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scene_phone_charges() {
    use portwright_core::mock::scene::Scene;
    let mock = MockDevice::start_scene("core/scene_phone", Scene::Phone);
    let dongle = mock.open().await.unwrap();
    let board = dongle.device().board().await.unwrap();
    assert_eq!(board.revision.as_str(), "B");
    let firmware = dongle.device().firmware().await.unwrap();
    assert_eq!(firmware.name.as_str(), "portwright");
    assert_eq!(
        firmware.profile,
        ww_firmware_info::BuildProfileOwned::Release
    );

    let meter = dongle.meter();
    let current = meter.reading().await.unwrap().current.to_f64();
    assert!((1.35..1.47).contains(&current), "{current}");
    let before = meter.totals().await.unwrap();
    assert_eq!(before.since, ms(30_000));
    mock.advance(Duration::from_secs(10)).await;
    let after = meter.totals().await.unwrap();
    assert_eq!(after.since, ms(40_000));
    let charged = after.charge.to_f64() - before.charge.to_f64();
    assert!((13.5..14.6).contains(&charged), "{charged}");

    meter.reset_totals().await.unwrap();
    assert_eq!(meter.totals().await.unwrap().since, ms(0));
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOff)
        .await
        .unwrap();
    assert_eq!(meter.reading().await.unwrap().current.to_f64(), 0.0);
}

/// `console::expect` waits for a boot log line, fails on another and times out on a missing one (CLI-35).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn expect_waits_for_boot_log_lines() {
    use portwright_core::console::expect::{ExpectOptions, ExpectOutcome, Pattern, expect};
    use portwright_core::mock::scene::Scene;
    let options = |pattern: &str, fail_on: &[&str], timeout_ms: u64| ExpectOptions {
        pattern: Pattern::text(pattern),
        fail_on: fail_on.iter().map(|p| Pattern::text(*p)).collect(),
        timeout: std::time::Duration::from_millis(timeout_ms),
    };
    let on = VbusMode::ForceOn {
        max_voltage: mv(5_500),
    };
    let mock = MockDevice::start_scene("core/expect_boot", Scene::BootingBoard);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    // each wait gets its own boot: a parked port, then power
    for (wanted, expected) in [
        (
            options("radio: ready", &[], 20_000),
            Some("radio: ready, channel 11"),
        ),
        (options("app: idle", &["image ok"], 20_000), None),
        (options("never printed", &[], 1_500), None),
    ] {
        dongle
            .plug()
            .set_vbus_mode(VbusMode::ForceOff)
            .await
            .unwrap();
        let (_, mut port) = dongle.uart(Side::Plug).open(plug_line(true)).await.unwrap();
        dongle.plug().set_vbus_mode(on.clone()).await.unwrap();
        let mut log = Vec::new();
        let summary = expect(&mut port, &wanted, &mut log, std::future::pending())
            .await
            .unwrap();
        match (&summary.outcome, expected) {
            (ExpectOutcome::Matched { line }, Some(want)) => assert_eq!(line, want),
            (ExpectOutcome::FailedOn { index: 0, line }, None) => {
                assert_eq!(line, "boot: image ok, jumping to app");
            }
            (ExpectOutcome::Timeout, None) => {
                // the whole boot log was received before giving up
                assert!(String::from_utf8(log).unwrap().contains("app: idle"));
            }
            other => panic!("unexpected outcome {other:?}"),
        }
        assert!(summary.received > 0);
    }
}

/// The booting board prints its boot log on the header UART once VBUS goes on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scene_board_boots_and_prints() {
    use portwright_core::console::{self, ConsoleOptions, End};
    use portwright_core::mock::scene::Scene;
    let mock = MockDevice::start_scene("core/scene_board", Scene::BootingBoard);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    assert_eq!(
        dongle.meter().reading().await.unwrap().current.to_f64(),
        0.0
    );
    // parked by the back-feed guard until the board has VBUS
    let (_, mut port) = dongle.uart(Side::Plug).open(plug_line(true)).await.unwrap();
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();
    let mut log = Vec::new();
    let options = ConsoleOptions {
        until: Some(b"LED heartbeat 1 Hz\r\n".to_vec()),
        ..ConsoleOptions::default()
    };
    let summary = console::run(
        &mut port,
        tokio::io::empty(),
        &mut log,
        &options,
        std::future::pending(),
    )
    .await
    .unwrap();
    assert_eq!(summary.end, End::Until);
    let log = String::from_utf8(log).unwrap();
    assert!(log.starts_with("\r\nbootrom v1.2"), "{log}");
    assert_eq!(log.lines().count(), 9, "{log}");
    // the board's shell answers on the same line
    let mut out = Vec::new();
    let options = ConsoleOptions {
        until: Some(b"> ".to_vec()),
        ..ConsoleOptions::default()
    };
    console::run(
        &mut port,
        &b"version\n"[..],
        &mut out,
        &options,
        std::future::pending(),
    )
    .await
    .unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "version\r\ndemo-board firmware 2.4.1\r\n> "
    );
}

/// The plug UART's line settings for the tests: 115200 8N1.
fn plug_line(prevent_back_feed: bool) -> ww_uart::UartConfig {
    ww_uart::UartConfig {
        baud_rate: ww_si::Baud::new(Prefix::Unit, 115_200u32),
        data_bits: ww_uart::DataBits::Eight,
        parity: ww_uart::Parity::None,
        stop_bits: ww_uart::StopBits::Stop1,
        mode: ww_uart::Mode::Asynchronous,
        prevent_back_feed,
        io_level: None,
        idle_chars: ww_si::Fixed::new(ww_uart::IDLE_CHARS_DEFAULT),
    }
}

/// `uart[0]` takes SBU (API-14): it loops back without a scene, answers `InUse` while SWD or its monitor has SBU,
/// and `sbu.release` ends it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_uart_owns_sbu() {
    use portwright_core::console::{self, ConsoleOptions, End};
    let (mock, dongle) = start("mock/plug_uart").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let uart = dongle.uart(Side::Plug);
    let caps = uart.capabilities().await.unwrap();
    assert!(caps.high_z_mode && caps.test_mode && caps.back_feed_detector);
    let header = dongle.uart(Side::Header).capabilities().await.unwrap();
    assert!(!header.high_z_mode);
    // nobody has a port open: each may have the whole pool
    for caps in [&caps, &header] {
        assert_eq!((caps.rx_buffer.get(), caps.tx_buffer.get()), (8192, 2048));
    }
    mock.with(|s| s.sbu_function = SbuFunction::Swd).await;
    let e = uart.open(plug_line(false)).await.err().unwrap();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    dongle.sbu().release().await.unwrap();
    let (set, mut port) = uart.open(plug_line(false)).await.unwrap();
    assert_eq!(set.baud_rate.to_f64(), 115_108.0);
    assert_eq!(
        dongle.sbu().function().await.unwrap(),
        SbuFunction::Uart {
            owner: UartOwner::WireWeaver
        }
    );
    // a jumper SBU1-SBU2: what goes out comes back
    let mut out = Vec::new();
    let options = ConsoleOptions {
        until: Some(b"!".to_vec()),
        ..ConsoleOptions::default()
    };
    let summary = console::run(
        &mut port,
        &b"hello!"[..],
        &mut out,
        &options,
        std::future::pending(),
    )
    .await
    .unwrap();
    assert_eq!(
        (summary.end, summary.sent, summary.lost),
        (End::Until, 6, 0)
    );
    assert_eq!(out, b"hello!");
    assert_eq!(uart.tx_pending().await.unwrap(), 0);
    uart.send_break(ms(250)).await.unwrap();
    let e = uart.send_break(ms(6_000)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    assert_eq!(mock.state().await.plug_breaks, vec![250]);
    let e = uart
        .set_pin_level(ww_uart::Pin::Tx, false)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);
    let config = ww_uart::MonitorConfig {
        baud_rate: ww_si::Baud::new(Prefix::Unit, 115_200u32),
        data_bits: ww_uart::DataBits::Eight,
        parity: ww_uart::Parity::None,
        stop_bits: ww_uart::StopBits::Stop1,
        io_level: None,
        idle_chars: ww_si::Fixed::new(ww_uart::IDLE_CHARS_DEFAULT),
    };
    let e = uart.monitor(config.clone()).await.err().unwrap();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    dongle.sbu().release().await.unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
    let e = uart.send_break(ms(10)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);
    // the monitor holds SBU in turn
    let (_, monitor) = uart.monitor(config).await.unwrap();
    let e = uart.configure(plug_line(false)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    drop(monitor);
    dongle.close().await.unwrap();
}

/// With `prevent_back_feed` and no plug VBUS, the guard parks the plug UART: nothing goes out, a break answers
/// `NoPower`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_uart_parks_without_vbus() {
    let (_mock, dongle) = start("mock/plug_uart_parked").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let uart = dongle.uart(Side::Plug);
    let (_, mut port) = uart.open(plug_line(true)).await.unwrap();
    port.tx.send_bytes(b"lost").await.unwrap();
    port.tx.flush().await.unwrap();
    let e = uart.send_break(ms(10)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::NoPower);
    let mut test = plug_line(true);
    test.mode = ww_uart::Mode::Test;
    uart.configure(test).await.unwrap();
    let e = uart
        .set_pin_level(ww_uart::Pin::Tx, true)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::NoPower);
    // the header has neither the guard nor the extra modes
    let e = dongle
        .uart(Side::Header)
        .configure(plug_line(true))
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Unsupported);
    dongle.close().await.unwrap();
}

/// The monitor gets the booting board's log on line A (CORE-17).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scene_board_monitor() {
    use portwright_core::console::{self, End};
    use portwright_core::mock::scene::Scene;
    let mock = MockDevice::start_scene("core/scene_monitor", Scene::BootingBoard);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let config = ww_uart::MonitorConfig {
        baud_rate: ww_si::Baud::new(Prefix::Unit, 115_200u32),
        data_bits: ww_uart::DataBits::Eight,
        parity: ww_uart::Parity::None,
        stop_bits: ww_uart::StopBits::Stop1,
        io_level: None,
        idle_chars: ww_si::Fixed::new(ww_uart::IDLE_CHARS_DEFAULT),
    };
    let (_, mut stream) = dongle.uart(Side::Plug).monitor(config).await.unwrap();
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();
    let mut lines = Vec::new();
    let summary = console::monitor(
        &mut stream,
        Some("radio: ready"),
        |l| {
            lines.push(l.clone());
            Ok(())
        },
        std::future::pending(),
    )
    .await
    .unwrap();
    assert_eq!(summary.end, End::Until);
    assert!(lines.iter().all(|l| l.line == ww_uart::MonitorLine::A));
    let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(texts[1], "bootrom v1.2 (c) demo-board");
    assert_eq!(texts.last(), Some(&"radio: ready, channel 11"));
    // a line's time is the board's: the first byte of "boot: reset cause" came 31 ms after power-on
    let t = |i: usize| lines[i].t_us.unwrap();
    assert_eq!(t(2) - t(1), 27_000);
}

/// The sensor board answers at 0x48 on the plug I2C bus while powered, and not after VBUS goes off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scene_i2c_sensor() {
    use portwright_core::mock::scene::Scene;
    let mock = MockDevice::start_scene("core/scene_sensor", Scene::I2cSensor);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let i2c = dongle.i2c(Side::Plug);
    assert!(i2c.capabilities().await.unwrap().master_supported);
    let sensor = ww_i2c::I2cAddress::seven(0x48).unwrap();
    // not configured yet
    let e = i2c.scan().await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);
    i2c.configure(ww_i2c::I2cConfig {
        mode: ww_i2c::I2cMode::Master {
            speed: ww_si::Hertz::kilo(400u16),
            monitor: false,
            stretch_timeout: None,
        },
        io_level: None,
    })
    .await
    .unwrap();
    assert_eq!(i2c.scan().await.unwrap(), vec![sensor]);
    let raw = i2c.read(sensor, &[0x00], 2).await.unwrap();
    let celsius = f64::from(i16::from_be_bytes([raw[0], raw[1]]) >> 4) * 0.0625;
    assert!((23.0..24.5).contains(&celsius), "{celsius}");
    assert_eq!(
        i2c.read(sensor, &[0x01], 2).await.unwrap(),
        vec![0x60, 0xA0]
    );

    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOff)
        .await
        .unwrap();
    assert_eq!(i2c.scan().await.unwrap(), vec![]);
    let e = i2c.read(sensor, &[0x00], 2).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Specific);
}

/// The plug bus idles high only when something pulls it up: `sbu.pullups` (2.2 kOhm to VIO on rev B) or the
/// powered sensor board's own.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_i2c_lines_need_pull_ups() {
    use portwright_core::mock::scene::Scene;
    let idle = async |i2c: &portwright_core::levels::I2c<'_>| {
        let lines = i2c.raw().i2c_lines_state().call().await.unwrap();
        lines.is_scl_high && lines.is_sda_high
    };
    let (_mock, dongle) = start("core/i2c_pullups").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let i2c = dongle.i2c(Side::Plug);
    i2c.configure(i2c_master(100)).await.unwrap();
    assert!(!idle(&i2c).await, "nothing pulls the lines up");
    dongle.sbu().set_pullups(true).await.unwrap();
    assert!(idle(&i2c).await, "sbu.pullups");

    let mock = MockDevice::start_scene("core/i2c_pullups_sensor", Scene::I2cSensor);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let i2c = dongle.i2c(Side::Plug);
    i2c.configure(i2c_master(100)).await.unwrap();
    assert!(idle(&i2c).await, "the sensor board's own pull-ups");
}

fn i2c_master(khz: u16) -> ww_i2c::I2cConfig {
    ww_i2c::I2cConfig {
        mode: ww_i2c::I2cMode::Master {
            speed: ww_si::Hertz::kilo(khz),
            monitor: false,
            stretch_timeout: None,
        },
        io_level: None,
    }
}

/// `i2c[0]` takes SBU through the owner, `i2c[1]` takes H1 / H2 from `uart[1]` and gives them back.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn i2c_owns_the_pins_it_runs_on() {
    let (_mock, dongle) = start("core/i2c_owners").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let plug = dongle.i2c(Side::Plug);
    let header = dongle.i2c(Side::Header);
    plug.configure(i2c_master(100)).await.unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::I2c);
    // nobody answers: NACK on the address
    let e = plug
        .read(ww_i2c::I2cAddress::seven(0x10).unwrap(), &[], 1)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Specific);
    // out of range speed
    let e = plug.configure(i2c_master(2000)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    dongle.sbu().release().await.unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
    let e = plug.scan().await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);

    assert_eq!(
        dongle.header().io_function().await.unwrap(),
        HeaderFunction::Uart
    );
    header.configure(i2c_master(400)).await.unwrap();
    assert_eq!(
        dongle.header().io_function().await.unwrap(),
        HeaderFunction::I2c
    );
    assert!(header.scan().await.unwrap().is_empty());
    header
        .configure(ww_i2c::I2cConfig {
            mode: ww_i2c::I2cMode::Disabled,
            io_level: None,
        })
        .await
        .unwrap();
    assert_eq!(
        dongle.header().io_function().await.unwrap(),
        HeaderFunction::Uart
    );
}

/// GPIO on SBU1 / SBU2 is an SBU function, as in the firmware's claim table: `sbu.function` says Gpio, the plug
/// UART and I2C refuse until both pins are off or `sbu.release` ends it, and the bank waits for them in turn.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_gpio_takes_sbu() {
    use portwright_core::ww_gpio;
    let (_mock, dongle) = start("core/plug_gpio_sbu").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let gpio = dongle.gpio(Side::Plug);
    gpio.set_mode(0, ww_gpio::Mode::Input, None).await.unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Gpio);
    let e = dongle
        .uart(Side::Plug)
        .open(plug_line(false))
        .await
        .err()
        .unwrap();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    let e = dongle
        .i2c(Side::Plug)
        .configure(i2c_master(100))
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    // SBU2 joins, SBU1 lets go: still the bank's until both are off
    gpio.set_mode(1, ww_gpio::Mode::PushPullOutput, None)
        .await
        .unwrap();
    gpio.set_mode(0, ww_gpio::Mode::Analog, None).await.unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Gpio);
    gpio.set_mode(1, ww_gpio::Mode::Analog, None).await.unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);

    // `sbu.release` ends the bank's hold and leaves the pins analog
    gpio.set_mode(0, ww_gpio::Mode::PushPullOutput, None)
        .await
        .unwrap();
    dongle.sbu().release().await.unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
    assert_eq!(gpio.mode(0).await.unwrap(), ww_gpio::Mode::Analog);

    // and the other way round: the bank waits for the plug I2C
    dongle
        .i2c(Side::Plug)
        .configure(i2c_master(100))
        .await
        .unwrap();
    let e = gpio
        .set_mode(1, ww_gpio::Mode::Input, None)
        .await
        .unwrap_err();
    assert!(e.to_string().contains("plug I2C"), "{e}");
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usb_cycle_cuts_data_and_vbus_on_request() {
    use portwright_core::usb::{UsbId, UsbWait};
    let (mock, dongle) = start("core/usb_cycle").await;
    dongle.plug().set_data(DataPath::Cut).await.unwrap();
    let cycle = dongle
        .usb_cycle(Duration::from_millis(300), false, None)
        .await
        .unwrap();
    assert_eq!((cycle.vbus, cycle.wait), (VbusState::Off, None));
    assert_eq!(dongle.plug().data().await.unwrap(), DataPath::Connected);

    // with VBUS it needs a mode to come back to
    let e = dongle
        .usb_cycle(Duration::from_millis(300), true, None)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();
    // no scene: nothing on the receptacle enumerates, so the wait runs out
    let wait = UsbWait {
        device: UsbId::new(0x1209, 0x0001),
        timeout: Duration::from_secs(5),
    };
    let cycle = dongle
        .usb_cycle(Duration::from_millis(300), true, Some(wait))
        .await
        .unwrap();
    assert_eq!(cycle.vbus, VbusState::On);
    assert_eq!(cycle.wait.and_then(|w| w.listed_after), None);
    let state = mock.state().await;
    assert_eq!(
        (state.usb_cycles, state.vbus_cycles, state.sbu_function),
        (2, 1, SbuFunction::Off)
    );

    let e = dongle
        .usb_cycle(Duration::from_secs(61), false, None)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn usb_cycle_waits_for_the_board_in_a_scene() {
    use portwright_core::mock::scene::{BOARD_USB, Scene};
    use portwright_core::usb::{UsbId, UsbWait};
    let mock = MockDevice::start_scene("core/usb_cycle_scene", Scene::BootingBoard);
    let dongle = mock.open().await.unwrap();
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();
    let wait = |timeout| {
        Some(UsbWait {
            device: BOARD_USB,
            timeout,
        })
    };
    let listed = |c: portwright_core::usb::UsbCycle| c.wait.and_then(|w| w.listed_after);
    // the board booted and runs
    mock.advance(Duration::from_secs(2)).await;
    // data only: the board keeps running, the host enumerates it again
    let data = dongle
        .usb_cycle(Duration::from_secs(1), false, wait(Duration::from_secs(5)))
        .await
        .unwrap();
    let data = listed(data).expect("listed again");
    assert!(
        (Duration::from_millis(310)..=Duration::from_millis(400)).contains(&data),
        "{data:?}"
    );
    // with VBUS the board boots first
    let power = dongle
        .usb_cycle(Duration::from_secs(1), true, wait(Duration::from_secs(5)))
        .await
        .unwrap();
    let power = listed(power).expect("listed again");
    assert!(power > data, "{power:?} after a boot vs {data:?}");
    // too short a timeout, or another device: not listed
    let short = dongle
        .usb_cycle(
            Duration::from_secs(1),
            false,
            wait(Duration::from_millis(100)),
        )
        .await
        .unwrap();
    assert_eq!(listed(short), None);
    let other = UsbWait {
        device: UsbId::new(0x0bda, 0x9210),
        timeout: Duration::from_secs(1),
    };
    let other = dongle
        .usb_cycle(Duration::from_secs(1), false, Some(other))
        .await
        .unwrap();
    assert_eq!(listed(other), None);
}

/// `uart pty` (CLI-20): bytes written to the pty's slave leave on TX, come back on RX through the mock's header
/// loopback and can be read from the slave, in order; stopping ends the bridge with what it moved.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pty_round_trip_through_the_header_loopback() {
    use portwright_core::console::{End, pty};
    use std::io::{Read, Write};
    let (_mock, dongle) = start("mock/uart_loopback").await;
    let config = ww_uart::UartConfig {
        baud_rate: ww_si::Baud::new(Prefix::Unit, 115_200u32),
        data_bits: ww_uart::DataBits::Eight,
        parity: ww_uart::Parity::None,
        stop_bits: ww_uart::StopBits::Stop1,
        mode: ww_uart::Mode::Asynchronous,
        prevent_back_feed: false,
        io_level: None,
        idle_chars: ww_si::Fixed::new(ww_uart::IDLE_CHARS_DEFAULT),
    };
    let (_, mut port) = dongle.uart(Side::Header).open(config).await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("pw-uart");
    let mut term = pty::Pty::open().unwrap();
    term.link(&link).unwrap();
    assert!(term.path().starts_with("/dev"), "{:?}", term.path());
    assert_eq!(std::fs::read_link(&link).unwrap(), term.path());
    let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
    let bridge = tokio::spawn(async move {
        let summary = pty::run(&mut port, &term, async {
            let _ = stopped.await;
        })
        .await;
        (summary, port, term)
    });
    // the program on the slave: sends a long text, reads it back
    let text: Vec<u8> = (0..3000u32).map(|i| b'a' + (i % 26) as u8).collect();
    let sent = text.clone();
    let echoed = tokio::task::spawn_blocking(move || {
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&link)
            .unwrap();
        file.write_all(&sent).unwrap();
        let mut got = vec![0u8; sent.len()];
        file.read_exact(&mut got).unwrap();
        got
    });
    let echoed = tokio::time::timeout(Duration::from_secs(10), echoed)
        .await
        .expect("the text comes back")
        .unwrap();
    assert_eq!(echoed, text);
    stop.send(()).unwrap();
    let (summary, port, term) = bridge.await.unwrap();
    let summary = summary.unwrap();
    assert_eq!(summary.end, End::Stopped);
    assert_eq!(summary.sent, text.len() as u64);
    assert_eq!(summary.received, text.len() as u64);
    assert_eq!((summary.lost, summary.discarded), (0, 0));
    drop(term);
    assert!(
        !dir.path().join("pw-uart").exists(),
        "the link goes with the pty"
    );
    drop(port);
    dongle.close().await.unwrap();
}

/// Two measurements in a row on the phone (CORE-20): a host that pauses before it ends each one sees the same scene
/// as a host that does not, because the scene clock moves only as the host takes readings.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn scene_clock_ignores_the_hosts_pauses() {
    use portwright_core::mock::scene::Scene;
    async fn twice(path: &str, pause: Duration) -> (Vec<Measurement>, Option<u64>) {
        let mock = MockDevice::start_scene(path, Scene::Phone);
        let dongle = mock.open().await.unwrap();
        let meter = dongle.meter();
        let mut runs = Vec::new();
        for _ in 0..2 {
            let mut measuring = meter
                .begin_measurement(Duration::from_millis(100))
                .await
                .unwrap();
            measuring
                .wait_device_time(&meter, Duration::from_millis(300))
                .await
                .unwrap();
            // a slow host: a busy runtime or scheduler between its last reading and its next call
            tokio::time::sleep(pause).await;
            runs.push(measuring.finish(&meter).await.unwrap());
        }
        (runs, mock.scene_clock().await)
    }
    let quick = twice("core/pause_none", Duration::ZERO).await;
    let slow = twice("core/pause_200ms", Duration::from_millis(200)).await;
    assert_eq!(quick, slow);
}

/// The mock keeps its introspection data compressed, as the firmware does (FW-78, WireWeaver INT-16): a client
/// still reads the whole tree, names and all.
#[tokio::test]
async fn introspection_of_a_compressed_bundle_is_read() {
    let (_mock, dongle) = start("core/introspect_lz4").await;
    let bundle = dongle
        .client()
        .cmd
        .introspect()
        .download()
        .await
        .expect("download the introspection data")
        .expect("the mock has introspection on");
    let text = format!("{bundle:?}");
    for name in ["vbus_cycle", "reset_totals", "vbus_pulse"] {
        assert!(text.contains(name), "{name} is not in the tree");
    }
}

/// A trace of the sensor node: its log lines and the meter on the dongle's clock, so a line's span holds the
/// current of the phase it announces.
#[tokio::test]
async fn trace_puts_console_and_meter_on_one_clock() {
    use portwright_core::mock::scene::Scene;
    use portwright_core::trace::{self, Event, Header, Trace, record};
    let mock = MockDevice::start_scene("core/trace", Scene::SensorNode);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let (_, mut port) = dongle.uart(Side::Plug).open(plug_line(true)).await.unwrap();
    let start = dongle.device().now().await.unwrap();
    let mut meter = dongle
        .meter()
        .observe_samples(Duration::from_millis(50))
        .await
        .unwrap();
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();
    let mut t = Trace::new(Header {
        start_s: Some(start.to_f64()),
        ..Header::default()
    });
    let options = record::RecordOptions {
        start,
        span: Some(Duration::from_millis(2_500)),
    };
    let summary = record::record(
        &mut port,
        &mut meter,
        options,
        |e: &Event| {
            t.push(e.clone());
            Ok(())
        },
        std::future::pending(),
    )
    .await
    .unwrap();
    assert_eq!(summary.end, record::End::Span);
    assert_eq!(summary.untimed, 0);
    assert_eq!(summary.missed_readings, 0, "{summary:?}");
    let texts: Vec<&str> = t.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(
        texts[0], "node: sensor-node 1.3.0, reset: power-on",
        "{texts:?}"
    );
    assert!(texts.contains(&"wake #2"), "{texts:?}");
    assert!(summary.readings > 1_000, "{summary:?}");
    let covered = t.end_s().unwrap() - t.start_s().unwrap();
    assert_eq!(
        summary.span_s, covered,
        "the summary covers what was recorded"
    );
    assert!(summary.span_s < 2.5, "{summary:?}");
    let spans = trace::spans::spans(&t);
    let tx = spans
        .iter()
        .find(|s| s.text.as_deref() == Some("radio: tx 16 bytes"))
        .expect("a tx line");
    let tx_a = tx.current.peak_a.expect("readings during tx");
    assert!((0.028..0.034).contains(&tx_a), "tx peak {tx_a}");
    let sleep = spans
        .iter()
        .find(|s| s.text.as_deref() == Some("sleep"))
        .expect("a sleep line");
    let sleep_a = sleep.current.mean_a.expect("readings during sleep");
    assert!(sleep_a < 0.001, "sleep mean {sleep_a}");
}

/// A console keeps the boot log, finds lines that came before a wait started, moves on past each match, answers a
/// shell command and keeps only its newest bytes (CORE-9).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn console_keeps_the_log_and_waits_from_the_last_match() {
    use portwright_core::console::Console;
    use portwright_core::console::expect::{ExpectOptions, ExpectOutcome, Pattern};
    use portwright_core::mock::scene::Scene;
    let wait = |pattern: &str, fail_on: &[&str], timeout_ms: u64| ExpectOptions {
        pattern: Pattern::text(pattern),
        fail_on: fail_on.iter().map(|p| Pattern::text(*p)).collect(),
        timeout: std::time::Duration::from_millis(timeout_ms),
    };
    let matched = |line: &str| ExpectOutcome::Matched {
        line: line.to_owned(),
    };
    let mock = MockDevice::start_scene("core/console_log", Scene::BootingBoard);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let line = dongle.uart(Side::Plug).line(None, None).await.unwrap();
    let (_, port) = dongle.uart(Side::Plug).open(line.clone()).await.unwrap();
    let mut console = Console::new(port, std::num::NonZeroUsize::new(4096).unwrap());
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();

    let s = console
        .expect(&wait("app: idle", &[], 20_000), std::future::pending())
        .await
        .unwrap();
    assert_eq!(s.outcome, matched("app: idle, LED heartbeat 1 Hz"));
    // the lines before it are in the log: a later wait for one of them finds nothing new and times out
    let text = String::from_utf8(console.log().to_vec()).unwrap();
    assert!(text.contains("radio: ready, channel 11"), "{text}");
    let s = console
        .expect(&wait("radio: ready", &[], 300), std::future::pending())
        .await
        .unwrap();
    assert_eq!(s.outcome, ExpectOutcome::Timeout);

    console.send(b"version\r").await.unwrap();
    let s = console
        .expect(
            &wait("firmware", &["unknown command"], 20_000),
            std::future::pending(),
        )
        .await
        .unwrap();
    assert!(
        matches!(&s.outcome, ExpectOutcome::Matched { line } if line.contains("2.4.1")),
        "{s:?}"
    );
    // the prompt after the answer came in the same piece: the next wait finds it in the log
    let s = console
        .expect(&wait("> ", &[], 300), std::future::pending())
        .await
        .unwrap();
    assert_eq!(s.outcome, matched("> "));
    assert_eq!(s.received, 0, "found in the log, nothing more received");
    assert_eq!(console.dropped(), 0);
    assert_eq!(console.lost(), 0);
    drop(console);

    // a small log keeps the newest bytes
    let (_, port) = dongle.uart(Side::Plug).open(line).await.unwrap();
    let mut console = Console::new(port, std::num::NonZeroUsize::new(64).unwrap());
    dongle
        .plug()
        .vbus_cycle(ww_si::Second::milli(100), false, None)
        .await
        .unwrap();
    let s = console
        .expect(&wait("app: idle", &[], 20_000), std::future::pending())
        .await
        .unwrap();
    assert_eq!(s.outcome, matched("app: idle, LED heartbeat 1 Hz"));
    assert_eq!(console.log().len(), 64);
    assert!(console.dropped() > 0);
    assert!(
        console
            .log()
            .ends_with(b"app: idle, LED heartbeat 1 Hz\r\n")
    );
}

/// `meter.reading` rows of a sensor node's first `span`, observed as samples one per `every` (zero: every sample),
/// as `(device time in s, current in A)`.
async fn sensor_node_rows(path: &str, every: Duration, span: f64) -> Vec<(f64, f64)> {
    use portwright_core::mock::scene::Scene;
    let mock = MockDevice::start_scene(path, Scene::SensorNode);
    let dongle = mock.open().await.unwrap();
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();
    let mut meter = dongle
        .meter()
        .observe_samples_every(every, Duration::from_millis(50))
        .await
        .unwrap();
    let mut rows: Vec<(f64, f64)> = vec![];
    while rows.last().is_none_or(|r| r.0 - rows[0].0 < span) {
        let u = meter.recv().await.expect("meter update");
        assert_eq!(u.missed, 0, "no row lost");
        if let Some(reading @ BatchedOwned::Samples(_)) = u.value.reading {
            let paired = reading
                .into_samples(u.t, u.sample_times.as_deref())
                .expect("one time per sample");
            rows.extend(paired.into_iter().map(|(r, t)| {
                let t = t.expect("every sample has its time").to_f64();
                (t, r.current.to_f64())
            }));
        }
    }
    rows
}

/// Samples one per 10 ms are each the mean of every sample since the row before (API-71): a decimated trace keeps
/// the charge of the sensor node's short radio bursts.
#[tokio::test]
async fn decimated_meter_samples_are_the_mean_of_their_interval() {
    let every = sensor_node_rows("core/samples_all", Duration::ZERO, 1.2).await;
    let rows = sensor_node_rows("core/samples_10ms", Duration::from_millis(10), 1.0).await;
    assert!(rows.len() >= 100, "{} rows", rows.len());
    let mut bursts = 0;
    for w in rows.windows(2) {
        let ((t0, _), (t1, mean_a)) = (w[0], w[1]);
        assert!(
            (t1 - t0 - 0.010).abs() < 1e-9,
            "rows 10 ms apart: {t0} {t1}"
        );
        let interval: Vec<f64> = every
            .iter()
            .filter(|(t, _)| *t > t0 && *t <= t1)
            .map(|(_, a)| *a)
            .collect();
        assert_eq!(interval.len(), 10, "1 ms samples in ({t0}, {t1}]");
        let expected = interval.iter().sum::<f64>() / 10.0;
        assert!(
            (mean_a - expected).abs() < 2e-6,
            "at {t1}: {mean_a} A, mean {expected} A"
        );
        let peak = interval.iter().copied().fold(f64::MIN, f64::max);
        if peak - mean_a > 1e-3 {
            bursts += 1;
        }
    }
    assert!(bursts > 0, "no interval with a burst shorter than it");
}

/// A recording that follows an earlier observation of the meter on the same connection starts at its own start
/// (CLI-74): the samples the earlier observer left unsent are older than the recording and stay out of it.
#[tokio::test]
async fn trace_after_an_earlier_observation_starts_at_its_own_start() {
    use portwright_core::mock::scene::Scene;
    use portwright_core::trace::{Event, record};
    let mock = MockDevice::start_scene("core/trace_stale", Scene::SensorNode);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let (_, mut port) = dongle.uart(Side::Plug).open(plug_line(true)).await.unwrap();
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOn {
            max_voltage: mv(5_500),
        })
        .await
        .unwrap();
    // console lines until `until_s` of device time
    async fn read_console_until(port: &mut portwright_core::levels::UartPort, until_s: f64) -> f64 {
        loop {
            if let wire_weaver_client::StreamEvent::Item { t: Some(t), .. } =
                port.rx.recv_event().await.unwrap()
                && t.to_f64() >= until_s
            {
                return t.to_f64();
            }
        }
    }
    // an earlier observer goes with its batch half full, as one on a dongle does: the ADC fills the batch all the
    // time, and nothing sends it once the observer went
    let earlier = dongle
        .meter()
        .observe_samples(Duration::from_millis(500))
        .await
        .unwrap();
    let left_s = read_console_until(&mut port, 0.2).await;
    drop(earlier);
    read_console_until(&mut port, left_s + 1.0).await;
    let start = dongle.device().now().await.unwrap();
    let mut meter = dongle
        .meter()
        .observe_samples(Duration::from_millis(50))
        .await
        .unwrap();
    let options = record::RecordOptions {
        start,
        span: Some(Duration::from_millis(1_000)),
    };
    let mut times = vec![];
    let summary = record::record(
        &mut port,
        &mut meter,
        options,
        |e: &Event| {
            match e {
                Event::Line(l) => times.push(l.t_s),
                Event::Meter(r) => times.push(r.t_s),
                Event::Header(_) | Event::Unknown => {}
            }
            Ok(())
        },
        std::future::pending(),
    )
    .await
    .unwrap();
    let first = times.iter().copied().fold(f64::MAX, f64::min);
    assert!(
        first >= start.to_f64(),
        "starts at {first} s, recording began at {} s",
        start.to_f64()
    );
    assert!(summary.lines > 0, "{summary:?}");
    assert!(summary.span_s > 0.9, "{summary:?}");
}

/// VIO is off after a start, waits for its level, goes off with 0 V, with the expander and at a reboot; `adc.read` of
/// SBU needs it (FW-81).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vio_on_and_off() {
    let state = MockState {
        vio_settle_reads: 3,
        ..MockState::default()
    };
    let (mock, dongle) = start_at("vio/on-off", state).await;
    let vio = dongle.vio();
    let channels = portwright_core::adc::channels(&dongle).await.unwrap();
    let sbu1 = channels.iter().find(|c| c.name == "sbu1").unwrap();
    let sbu1 = async || portwright_core::adc::read(&dongle, sbu1).await;
    assert_eq!(vio.level().await.unwrap(), mv(0));
    assert_eq!(
        device_kind(sbu1().await.unwrap_err()),
        DeviceErrorKind::NoPower
    );

    vio.set_level(mv(1800)).await.unwrap();
    assert_eq!(vio.level().await.unwrap(), mv(1800));
    sbu1().await.unwrap();

    vio.set_level(mv(0)).await.unwrap();
    assert_eq!(vio.level().await.unwrap(), mv(0));

    vio.set_level(mv(3300)).await.unwrap();
    mock.with(|s| s.stop_expander()).await;
    let lost = vio.level().await.unwrap_err();
    assert_eq!(device_kind(lost), DeviceErrorKind::Refused);
    let refused = vio.set_level(mv(3300)).await.unwrap_err();
    assert_eq!(device_kind(refused), DeviceErrorKind::Refused);
    // off always works
    vio.set_level(mv(0)).await.unwrap();
    assert_eq!(vio.level().await.unwrap(), mv(0));
}

/// `vio_at_boot` (FW-110) changes nothing until a start, which brings VIO to it, also after `vio.level` switched it
/// off; 0 V and the reset of the settings leave VIO off.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vio_at_boot() {
    let state = MockState {
        vio_settle_reads: 3,
        ..MockState::default()
    };
    let (_mock, dongle) = start_at("vio/at-boot", state).await;
    let (vio, device) = (dongle.vio(), dongle.device());
    let settings = device.settings();
    let restart = async || {
        device.reboot(ww_dfu::BootTarget::App).await.unwrap();
        vio.settled().await.unwrap()
    };
    assert_eq!(settings.vio_at_boot().await.unwrap(), mv(0));
    assert_eq!(restart().await, mv(0));

    settings.set_vio_at_boot(mv(1_800)).await.unwrap();
    assert_eq!(settings.vio_at_boot().await.unwrap(), mv(1_800));
    assert_eq!(vio.level().await.unwrap(), mv(0), "only at a start");
    for out_of_range in [1_199, 3_301, -1_800] {
        let e = settings.set_vio_at_boot(mv(out_of_range)).await;
        assert_eq!(
            device_kind(e.unwrap_err()),
            DeviceErrorKind::InvalidArgument
        );
    }
    assert_eq!(restart().await, mv(1_800));
    vio.set_level(mv(0)).await.unwrap();
    assert_eq!(restart().await, mv(1_800));

    device.reboot(ww_dfu::BootTarget::Updater).await.unwrap();
    assert_eq!(vio.settled().await.unwrap(), mv(0), "off in the ROM");

    settings.set_vio_at_boot(mv(0)).await.unwrap();
    assert_eq!(restart().await, mv(0));
    settings.set_vio_at_boot(mv(3_300)).await.unwrap();
    settings.reset().await.unwrap();
    assert_eq!(settings.vio_at_boot().await.unwrap(), mv(0));
    assert_eq!(restart().await, mv(0));
}

/// A fault at a start leaves VIO off with its usual error, until the next write.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vio_at_boot_with_a_fault() {
    let (mock, dongle) = start("vio/at-boot-fault").await;
    let (vio, device) = (dongle.vio(), dongle.device());
    device.settings().set_vio_at_boot(mv(3_300)).await.unwrap();

    mock.with(|s| s.vio_fault_on_set = Some(VioFault::Level))
        .await;
    device.reboot(ww_dfu::BootTarget::App).await.unwrap();
    let shorted = vio.level().await.unwrap_err();
    assert_eq!(device_kind(shorted), DeviceErrorKind::NoPower);
    mock.with(|s| s.vio_fault_on_set = None).await;
    vio.set_level(mv(3_300)).await.unwrap();

    mock.with(|s| s.stop_expander()).await;
    device.reboot(ww_dfu::BootTarget::App).await.unwrap();
    let lost = vio.level().await.unwrap_err();
    assert_eq!(device_kind(lost), DeviceErrorKind::Refused);
    assert_eq!(mock.with(|s| s.vio_mv).await, 0);
}

/// A level VIO does not get to leaves it off with an error, until the next write.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vio_short() {
    let state = MockState {
        vio_fault_on_set: Some(VioFault::Level),
        ..MockState::default()
    };
    let (mock, dongle) = start_at("vio/short", state).await;
    let vio = dongle.vio();
    let shorted = vio.set_level(mv(3300)).await.unwrap_err();
    assert_eq!(device_kind(shorted), DeviceErrorKind::NoPower);
    assert!(vio.level().await.is_err());

    mock.with(|s| s.vio_fault_on_set = None).await;
    vio.set_level(mv(3300)).await.unwrap();
    assert_eq!(vio.level().await.unwrap(), mv(3300));
}

/// `vio.detect` leaves VIO at the level the target holds a line at (FW-109).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vio_detect_finds_each_level() {
    let (mock, dongle) = start("vio/detect").await;
    let vio = dongle.vio();
    let before = vio.target().await.unwrap().unwrap();
    assert_eq!(before.state, TargetState::NotMeasured);
    for (line_mv, level_mv) in [
        (1_200, 1_200),
        (1_810, 1_800),
        (2_480, 2_500),
        (3_250, 3_300),
    ] {
        mock.with(move |s| s.target.lines_mv = Some([20, line_mv]))
            .await;
        let found = vio.detect().await.unwrap();
        assert_eq!(found.state, TargetState::Found);
        assert_eq!(found.level.as_ref(), Some(&mv(level_mv)));
        assert!((found.sbu2.to_f64() * 1e3 - f64::from(line_mv)).abs() < 1.0);
        assert_eq!(vio.level().await.unwrap(), mv(level_mv));
        assert_eq!(vio.target().await.unwrap(), Some(found));
    }
}

/// Without a clear level `vio.detect` says why and VIO stays; it does not disturb a function on the lines.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vio_detect_never_guesses() {
    let (mock, dongle) = start("vio/detect-none").await;
    let vio = dongle.vio();
    vio.set_level(mv(1_800)).await.unwrap();
    for (lines_mv, state) in [
        ([0, 0], TargetState::Silent),
        ([0, 1_500], TargetState::Unusual),
        ([1_200, 3_300], TargetState::Differ),
    ] {
        mock.with(move |s| s.target.lines_mv = Some(lines_mv)).await;
        let none = vio.detect().await.unwrap();
        assert_eq!((none.state, none.level), (state, None));
        assert_eq!(vio.level().await.unwrap(), mv(1_800));
    }
    dongle
        .uart(Side::Plug)
        .configure(plug_line(false))
        .await
        .unwrap();
    let e = vio.detect().await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
}

/// A firmware with a fixed VIO does not measure the target.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vio_target_needs_the_dac() {
    let state = MockState {
        vio_supply: Supply::Fixed,
        ..MockState::default()
    };
    let (_mock, dongle) = start_at("vio/target-fixed", state).await;
    assert_eq!(dongle.vio().target().await.unwrap(), None);
}

/// The plug UART does not drive a target below VIO, and drives once VIO fits (FW-109).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_uart_parks_above_the_target() {
    let mut state = MockState::default();
    state.target.lines_mv = Some([0, 1_800]);
    let (mock, dongle) = start_at("vio/uart-level", state).await;
    let vio = dongle.vio();
    vio.set_level(mv(3_300)).await.unwrap();
    let uart = dongle.uart(Side::Plug);
    uart.configure(plug_line(false)).await.unwrap();
    let low = vio.below_vio().await.unwrap();
    assert_eq!(low.state, TargetState::BelowVio);
    let e = uart.send_break(ms(10)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);
    assert!(mock.state().await.plug_breaks.is_empty());

    vio.set_level(mv(1_800)).await.unwrap();
    uart.send_break(ms(10)).await.unwrap();
    assert_eq!(mock.state().await.plug_breaks, vec![10]);
    let target = vio.target().await.unwrap().unwrap();
    assert_eq!(target.state, TargetState::Found);

    // a new session says nothing of the old one: no target holds a line now
    mock.with(|s| s.target.lines_mv = None).await;
    uart.configure(plug_line(false)).await.unwrap();
    let target = vio.target().await.unwrap().unwrap();
    assert_eq!(target.state, TargetState::Silent);
    uart.send_break(ms(10)).await.unwrap();
}

/// A target too far below VIO to read high is measured while `Auto` listens, not only once it resolved (FW-109).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_uart_measures_while_auto_listens() {
    let mut state = MockState::default();
    state.target.lines_mv = Some([0, 1_200]);
    let (mock, dongle) = start_at("vio/uart-auto", state).await;
    let vio = dongle.vio();
    vio.set_level(mv(3_300)).await.unwrap();
    let uart = dongle.uart(Side::Plug);
    uart.configure(plug_line(false)).await.unwrap();
    assert_eq!(vio.below_vio().await.unwrap().state, TargetState::BelowVio);
    let e = uart.send_break(ms(10)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);

    // nothing holds a line: not resolved, nothing is sent
    mock.with(|s| s.target.lines_mv = Some([0, 0])).await;
    let e = uart.send_break(ms(10)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::NoPower);
    let target = vio.target().await.unwrap().unwrap();
    assert_eq!(target.state, TargetState::Silent);

    // the target starts
    mock.with(|s| s.target.lines_mv = Some([0, 3_300])).await;
    uart.send_break(ms(10)).await.unwrap();
    assert_eq!(mock.state().await.plug_breaks, vec![10]);
}

/// A port with a fixed orientation measures a silent target again when plug VBUS comes on (FW-109).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_uart_measures_again_with_plug_vbus() {
    let mut state = MockState::default();
    state.target.lines_mv = Some([0, 0]);
    state.orientation = Orientation::Normal;
    let (mock, dongle) = start_at("vio/uart-vbus", state).await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let uart = dongle.uart(Side::Plug);
    uart.configure(plug_line(false)).await.unwrap();
    uart.send_break(ms(10)).await.unwrap();

    mock.with(|s| {
        s.target.lines_mv = Some([0, 1_800]);
        s.plug_vbus = VbusState::On;
    })
    .await;
    let e = uart.send_break(ms(10)).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);
}

/// The SWD session on the path's rules (FW-89): no connect without VIO, the clock capped, and the plug CC shared with
/// the UCPD2 roles and the PD source.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn swd_session_rules() {
    let (mock, dongle) = start("core/swd_rules").await;
    let connect = async |hz: u32| {
        mock.with(move |s| s.swd_connect(hz).map_err(|e| e.to_string()))
            .await
    };
    let drives_cc = async || mock.with(|s| s.swd_drives_cc()).await;
    let debug = dongle.debug();
    let source = PdSource::Source {
        max_current: Ampere::new(Prefix::Milli, 1_500),
        sender_response: None,
    };

    assert!(connect(1_000_000).await.is_err());
    let e = dongle.swd().check_supply().await.unwrap_err();
    assert!(e.is_vio_off(), "{e}");
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);

    dongle.vio().set_level(mv(1_800)).await.unwrap();
    dongle.swd().check_supply().await.unwrap();
    connect(10_000_000).await.unwrap();
    let SwdSession::Connected { clock, .. } = dongle.swd().session().await.unwrap() else {
        panic!("connected");
    };
    assert_eq!(clock.to_f64(), 3e6);
    assert!(drives_cc().await);
    for role in [CcRole::Rd, CcRole::Off] {
        let e = debug.ucpd_role(UcpdPort::Ucpd2, role).await.unwrap_err();
        assert_eq!(device_kind(e), DeviceErrorKind::Refused);
    }
    dongle.plug().set_pd_source(source).await.unwrap_err();
    dongle.sbu().release().await.unwrap();
    assert!(!drives_cc().await);

    // a role that has the CC keeps it, and the session runs without the drive
    debug.ucpd_role(UcpdPort::Ucpd2, CcRole::Rd).await.unwrap();
    connect(400_000).await.unwrap();
    assert!(!drives_cc().await);
    debug.ucpd_role(UcpdPort::Ucpd2, CcRole::Off).await.unwrap();
    dongle.close().await.unwrap();
}

/// SWD on the header (FW-116): chosen by `swd.port`, H1 / H2 from `uart[1]`, H3 only with a reset, the plug left to
/// others, and one session at a time.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn swd_on_the_header() {
    let (mock, dongle) = start("core/swd_header").await;
    let connect = async |hz: u32| {
        mock.with(move |s| s.swd_connect(hz).map_err(|e| e.to_string()))
            .await
    };
    let (swd, header) = (dongle.swd(), dongle.header());
    assert_eq!(swd.port().await.unwrap(), SwdPort::Plug);
    swd.set_port(SwdPort::Header).await.unwrap();
    connect(1_000_000).await.expect_err("VIO is off");
    assert_eq!(header.io_function().await.unwrap(), HeaderFunction::Uart);

    dongle.vio().set_level(mv(3_300)).await.unwrap();
    // a console on the plug, next to the session
    dongle
        .uart(Side::Plug)
        .configure(plug_line(false))
        .await
        .unwrap();
    connect(1_000_000).await.unwrap();
    assert_eq!(header.io_function().await.unwrap(), HeaderFunction::Swd);
    assert!(!mock.with(|s| s.swd_drives_cc()).await);
    assert!(mock.with(|s| s.swd_ready()).await);
    let sbu = dongle.sbu().function().await.unwrap();
    assert!(matches!(sbu, SbuFunction::Uart { .. }), "{sbu:?}");

    let e = swd.set_port(SwdPort::Plug).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    swd.set_port(SwdPort::Header).await.unwrap();
    let e = dongle.vio().detect().await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);

    // H3 is GPIO's until the debugger resets the target, then the session's
    let gpio = dongle.gpio(Side::Header);
    let output = ww_gpio::Mode::PushPullOutput;
    gpio.set_mode(3, output, None).await.unwrap();
    assert!(!mock.with(|s| s.swd_take_reset()).await);
    gpio.set_mode(3, ww_gpio::Mode::Analog, None).await.unwrap();
    assert!(mock.with(|s| s.swd_take_reset()).await);
    let e = gpio.set_mode(3, output, None).await.unwrap_err();
    assert!(e.to_string().contains("SWD"), "{e}");
    let e = gpio.set_mode(1, output, None).await.unwrap_err();
    assert!(e.to_string().contains("SWD"), "{e}");

    // a release of the plug's lines leaves the session, `release_io` ends it
    dongle.sbu().release().await.unwrap();
    assert!(mock.with(|s| s.swd_ready()).await);
    header.release_io().await.unwrap();
    assert_eq!(swd.session().await.unwrap(), SwdSession::Idle);
    assert_eq!(header.io_function().await.unwrap(), HeaderFunction::Uart);
    gpio.set_mode(3, output, None).await.unwrap();
    dongle.close().await.unwrap();
}

/// A session on the header has no CC drive to end, so a silent debugger keeps it for 30 min whatever plug VBUS does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_debugger_loses_the_header_after_half_an_hour() {
    use portwright_core::mock::scene::Scene;
    let mock = MockDevice::start_scene("core/swd_header_silent", Scene::BootingBoard);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    dongle.swd().set_port(SwdPort::Header).await.unwrap();
    mock.with(|s| s.swd_connect(1_000_000).map_err(|e| e.to_string()))
        .await
        .unwrap();
    mock.advance(Duration::from_secs(29 * 60)).await;
    assert!(mock.with(|s| s.swd_connected()).await);
    mock.advance(Duration::from_secs(61)).await;
    assert!(!mock.with(|s| s.swd_connected()).await);
    assert_eq!(
        dongle.header().io_function().await.unwrap(),
        HeaderFunction::Uart
    );
    dongle.close().await.unwrap();
}

/// A debugger that is gone without a disconnect loses its session once it is silent for 5 s with plug VBUS off (FW-71).
/// With VBUS on, or while it still sends, the session stays.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_debugger_loses_its_session_without_plug_vbus() {
    use portwright_core::mock::scene::Scene;
    let mock = MockDevice::start_scene("core/swd_silent", Scene::BootingBoard);
    let dongle = mock.open().await.unwrap();
    let connected = async || {
        dongle
            .swd()
            .session()
            .await
            .is_ok_and(|s| matches!(s, SwdSession::Connected { .. }))
    };
    let connect = async || {
        mock.with(|s| s.swd_connect(1_000_000).map_err(|e| e.to_string()))
            .await
            .unwrap();
    };
    let secs = Duration::from_secs;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let on = || portwright_core::vbus::force_on(5.5);
    dongle.plug().set_vbus_mode(on()).await.unwrap();
    connect().await;

    mock.advance(secs(600)).await;
    assert!(connected().await, "halted in gdb, the target has power");

    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOff)
        .await
        .unwrap();
    for _ in 0..3 {
        mock.advance(secs(4)).await;
        assert!(mock.with(|s| s.swd_ready()).await, "a host that sends");
    }
    mock.advance(Duration::from_millis(4_900)).await;
    assert!(connected().await);
    mock.advance(secs(1)).await;
    assert!(!connected().await);
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
    assert!(!mock.with(|s| s.swd_drives_cc() || s.swd_ready()).await);

    // plug VBUS never on: the target has a supply of its own
    connect().await;
    mock.advance(secs(29 * 60)).await;
    assert!(connected().await);
    mock.advance(secs(61)).await;
    assert!(!connected().await);
    dongle.close().await.unwrap();
}

/// The plug shows an Rp for default USB current while Portwright gives it VBUS, and none otherwise (FW-74). An explicit
/// role, an SWD session and the PD source have the CC first; the Rp is back once they end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_rp_follows_vbus() {
    let (mock, dongle) = start("core/plug_rp").await;
    let shown = async || mock.with(|s| s.plug_cc_role()).await;
    let (plug, debug) = (dongle.plug(), dongle.debug());
    let port = UcpdPort::Ucpd2;
    assert_eq!(shown().await, CcRole::Off);
    plug.set_vbus_mode(portwright_core::vbus::force_on(5.5))
        .await
        .unwrap();
    let cr = debug.ucpd(port).await.unwrap().cr;
    assert_eq!(portwright_core::debug::role_of(cr), Some(CcRole::Rp0A9));

    debug.ucpd_role(port, CcRole::Rp3A0).await.unwrap();
    assert_eq!(shown().await, CcRole::Rp3A0);
    let given_back = debug.ucpd_role(port, CcRole::Off).await.unwrap();
    assert_eq!(given_back.cr, cr, "`off` gives the CC back to the firmware");

    dongle.vio().set_level(mv(3_300)).await.unwrap();
    mock.with(|s| s.swd_connect(1_000_000).map_err(|e| e.to_string()))
        .await
        .unwrap();
    assert!(
        mock.with(|s| s.swd_drives_cc()).await,
        "no claim in its way"
    );
    assert_eq!(shown().await, CcRole::Rp3A0, "a debug accessory's");
    dongle.sbu().release().await.unwrap();
    assert_eq!(shown().await, CcRole::Rp0A9);

    let source = PdSource::Source {
        max_current: Ampere::new(Prefix::Milli, 1_500),
        sender_response: None,
    };
    plug.set_pd_source(source).await.unwrap();
    plug.set_pd_source(PdSource::Off).await.unwrap();
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);
    assert_eq!(shown().await, CcRole::Off);

    mock.with(|s| s.boot_from_plug(5_000)).await;
    assert_eq!(shown().await, CcRole::Rd, "a sink is never a source");
    dongle.close().await.unwrap();
}

/// Every message of the phone's negotiation decodes without a rest or a note (CORE-18).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn records_decode_as_a_negotiation() {
    use portwright_core::pd::{LogItem, LogReader};

    let scene = portwright_core::mock::scene::Scene::Phone.state();
    let (mock, dongle) = start_at("core/pd-negotiation", scene).await;
    let mut records = dongle.pd_log().await.expect("the PD log");
    dongle
        .plug()
        .set_pd_source(PdSource::Source {
            max_current: Ampere::new(Prefix::Milli, 3000),
            sender_response: None,
        })
        .await
        .expect("the PD source on");
    mock.advance(Duration::from_secs(1)).await;
    let mut reader = LogReader::new();
    let mut names = Vec::new();
    while names.len() < 8 {
        let event = tokio::time::timeout(Duration::from_secs(2), records.recv_event())
            .await
            .expect("a record of the negotiation")
            .expect("the log goes on");
        let portwright_core::client::observe::StreamEvent::Item { value: record, .. } = event
        else {
            continue;
        };
        if let LogItem::Message(entry) = reader.read(&record, std::time::SystemTime::UNIX_EPOCH) {
            let message = entry.decoded.expect("a message has bytes");
            assert_eq!(message.undecoded, None, "{message:?}");
            assert_eq!(message.notes, Vec::<String>::new(), "{message:?}");
            names.push(message.name());
        }
    }
    assert_eq!(
        names,
        [
            "Source_Capabilities",
            "GoodCRC",
            "Request",
            "GoodCRC",
            "Accept",
            "GoodCRC",
            "PS_RDY",
            "GoodCRC",
        ]
    );
}
