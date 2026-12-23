//! The commands of the labs that wire a board to the header J701 (PKG-5), on the mock.

use portwright_bench::{Bench, FirmwareVariant, Scene};
use portwright_cli::exit::ExitCode;

#[track_caller]
fn ok(bench: &Bench, line: &str) -> String {
    let run = bench.run(line);
    assert_eq!(run.code, ExitCode::Success, "{line}: {run:?}");
    run.stdout
}

/// `target-level` and `serial-console`: measure the idle level on H0, set VIO, then the console on H1 and H2.
#[test]
fn a_header_console_at_the_measured_level() {
    let bench = Bench::new(Scene::BootingBoard);
    ok(&bench, "pw power on");
    let h0 = ok(&bench, "pw adc read h0");
    assert!(h0.contains("h0") && h0.contains(" V"), "{h0}");
    ok(&bench, "pw vio set 1.8");
    ok(
        &bench,
        "pw uart pty --port header --baud 115200 --for 50ms --format jsonl",
    );
}

/// `i2c-on-the-plug`: every command reaches the header's bus, where nothing answers on the mock.
#[test]
fn i2c_on_the_header() {
    let bench = Bench::new(Scene::I2cSensor);
    ok(&bench, "pw vio set 3.3");
    let found = ok(&bench, "pw i2c scan --bus header --format json");
    assert!(!found.contains("72"), "that sensor is on the plug: {found}");
    for line in [
        "pw i2c read 0x76 1 --reg 0xD0 --bus header",
        "pw i2c write 0x76 0xF4 0x27 --bus header",
        "pw i2c read 0x76 8 --reg 0xF7 --bus header -f json",
    ] {
        let run = bench.run(line);
        assert_eq!(run.code, ExitCode::DeviceError, "{line}: {run:?}");
    }
}

/// `can-on-the-plug`: the plug, then CAN FD on the header, the other node acknowledges on both.
#[test]
fn can_on_both_ports() {
    let bench = Bench::new(Scene::BootingBoard).with_variant(FirmwareVariant::Lab);
    for line in [
        "pw power on",
        "pw vio set 3.3",
        "pw can open --port plug --bitrate 500k",
        "pw can dump --for 50ms",
        "pw can send 321#0102030405060708",
        "pw can close",
        "pw can open --port header --bitrate 1M --fd 2M",
        "pw can send 321##10102030405060708",
    ] {
        ok(&bench, line);
    }
}

/// `usb-over-sbu`: the lines carry USB, name it, and are free again.
#[test]
fn usb_on_the_sbu_lines() {
    let bench = Bench::new(Scene::BootingBoard);
    ok(&bench, "pw power on");
    ok(&bench, "pw sbu usb on");
    assert!(ok(&bench, "pw sbu status").starts_with("function: usb\n"));
    let console = bench.run("pw uart pty --port plug --for 50ms");
    assert_eq!(console.code, ExitCode::DeviceError, "{console:?}");
    ok(&bench, "pw sbu usb off");
    assert!(ok(&bench, "pw sbu status").starts_with("function: off\n"));
}
