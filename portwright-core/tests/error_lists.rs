//! What the functions on the SBU lines answer without VIO, without the I/O expander or while another function has the
//! lines, on the in-process mock. The calls reach every error that ww_stdlib added to its `#[errors(..)]` lists for the
//! SBU path (API-76). They are in a test binary of their own: strict error lists are one switch per process, and every
//! test of `mock.rs` turns it on.

use std::fmt::Debug;

use portwright_core::api::{SbuFunction, Volt};
use portwright_core::console::line::default_line;
use portwright_core::levels::Side;
use portwright_core::mock::MockDevice;
use portwright_core::ww_gpio::{Mode, Pull};
use portwright_core::ww_i2c::{I2cAddress, I2cOpOwned};
use portwright_core::{DeviceErrorKind, Dongle, Error};
use wire_weaver::shrink_wrap::MaxLen;
use wire_weaver_client::CallError;

fn mv(v: i32) -> Volt {
    Volt::new(ww_si::Prefix::Milli, v)
}

async fn start(path: &str) -> (MockDevice, Dongle) {
    // TODO(API-76): true with the ww_stdlib release that has the new lists
    wire_weaver_client::set_strict_error_lists(false);
    let mock = MockDevice::start(path);
    let dongle = mock.open().await.expect("open the mock");
    (mock, dongle)
}

#[track_caller]
fn assert_kind<T>(what: &str, result: Result<T, Error>, kind: DeviceErrorKind) {
    let Err(e) = result else {
        panic!("{what} works, expected {kind:?}");
    };
    assert_eq!(e.device_kind(), Some(kind), "{what}: {e}");
}

/// The plug UART's monitor at 115200 8N1.
fn monitor_config() -> ww_uart::MonitorConfig {
    let line = default_line(false);
    ww_uart::MonitorConfig {
        baud_rate: line.baud_rate,
        data_bits: line.data_bits,
        parity: line.parity,
        stop_bits: line.stop_bits,
        io_level: line.io_level,
        idle_chars: line.idle_chars,
    }
}

/// The name of the common error a call of the generated client failed with.
#[track_caller]
fn common_name<T, E: Debug>(result: Result<T, CallError<E>>) -> &'static str {
    let e = result.err().expect("the call is refused");
    e.common()
        .unwrap_or_else(|| panic!("expected a common error, got {e:?}"))
        .name()
}

/// VIO is off after boot: every function of the SBU lines that needs it says so and takes nothing.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sbu_functions_need_vio() {
    let (_mock, dongle) = start("core/sbu_no_vio").await;
    let uart = dongle.uart(Side::Plug);
    let port = uart.open(default_line(false)).await;
    let monitor = uart.monitor(monitor_config()).await;
    let i2c = dongle.i2c(Side::Plug);
    let master = i2c.master(100_000).await;
    let gpio = dongle.gpio(Side::Plug);
    let input = gpio.set_mode(0, Mode::Input, None).await;
    let pull_ups = dongle.sbu().set_pullups(true).await;
    for (what, e) in [
        ("uart", port.err()),
        ("uart monitor", monitor.err()),
        ("i2c", master.err()),
        ("gpio", input.err()),
        ("pull-ups", pull_ups.err()),
    ] {
        let e = e.unwrap_or_else(|| panic!("{what} works without VIO"));
        assert!(e.is_vio_off(), "{what}: {e}");
    }
    let i2c_pull_ups = i2c.raw().i2c_set_pullups(true).call().await;
    assert_eq!(common_name(i2c_pull_ups), "NoPower");
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
    assert!(!dongle.sbu().pullups().await.unwrap());

    // VIO goes off under an input: its pull-up has no supply
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    gpio.set_mode(0, Mode::Input, None).await.unwrap();
    dongle.vio().set_level(mv(0)).await.unwrap();
    let e = gpio.set_pull(0, Pull::Up).await.unwrap_err();
    assert!(e.is_vio_off(), "gpio pull: {e}");

    // the header does not run on the SBU path
    let header = dongle.gpio(Side::Header);
    header.set_mode(0, Mode::Input, None).await.unwrap();
}

/// The I/O expander switches the SBU path: while it does not answer, what already runs on the lines is refused.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn sbu_functions_need_the_expander() {
    let (mock, dongle) = start("core/sbu_no_expander").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let refused = DeviceErrorKind::Refused;

    let i2c = dongle.i2c(Side::Plug);
    i2c.master(100_000).await.unwrap();
    mock.with(|s| s.expander_down = true).await;
    let addr = I2cAddress::seven(0x48).unwrap();
    assert_kind("i2c_write", i2c.write(addr, &[0]).await, refused);
    assert_kind("i2c_read", i2c.read(addr, &[], 1).await, refused);
    assert_kind("i2c_scan", i2c.scan().await, refused);
    let ops = MaxLen::new(vec![I2cOpOwned::Read(ww_si::Bytes::new(1))]).unwrap();
    let transaction = i2c.raw().i2c_transaction(addr, ops).call().await;
    assert_eq!(common_name(transaction), "Refused");
    let clocks = ww_si::Count::new(9);
    let lines = i2c.raw().i2c_wiggle_clock(clocks).call().await;
    assert_eq!(common_name(lines), "Refused");

    mock.with(|s| s.expander_down = false).await;
    dongle.sbu().release().await.unwrap();
    let uart = dongle.uart(Side::Plug);
    let mut test = default_line(false);
    test.mode = ww_uart::Mode::Test;
    uart.configure(test).await.unwrap();
    uart.set_pin_level(ww_uart::Pin::Tx, true).await.unwrap();
    mock.with(|s| s.expander_down = true).await;
    let level = uart.set_pin_level(ww_uart::Pin::Tx, false).await;
    assert_kind("uart set_pin_level", level, refused);

    mock.with(|s| s.expander_down = false).await;
    dongle.sbu().release().await.unwrap();
    let gpio = dongle.gpio(Side::Plug);
    gpio.set_mode(0, Mode::Input, None).await.unwrap();
    mock.with(|s| s.expander_down = true).await;
    assert_kind("gpio pull", gpio.set_pull(0, Pull::Up).await, refused);
    let monitor = uart.monitor(monitor_config()).await;
    assert_kind("uart monitor", monitor, refused);
}

/// While SWD has the lines, neither the I2C bus nor the GPIO bank switches a pull-up on them.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn pull_ups_wait_for_the_holder_of_sbu() {
    let (mock, dongle) = start("core/sbu_held").await;
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let gpio = dongle.gpio(Side::Plug);
    gpio.set_mode(0, Mode::Input, None).await.unwrap();
    mock.with(|s| s.sbu_function = SbuFunction::Swd).await;
    let pull = gpio.set_pull(0, Pull::Up).await;
    assert_kind("gpio pull", pull, DeviceErrorKind::InUse);
    let i2c = dongle.i2c(Side::Plug);
    let i2c_pull_ups = i2c.raw().i2c_set_pullups(true).call().await;
    assert_eq!(common_name(i2c_pull_ups), "InUse");
}
