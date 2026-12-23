//! Plug VBUS switched on and judged (CLI-87), with and without the trip delay (FW-114): the booting board charges its
//! input capacitors with 0.62 A for 2 ms, then draws about 90 mA.

use std::time::Duration;

use portwright_core::api::{GuardTrip, VbusMode, VbusState};
use portwright_core::mock::scene::Scene;
use portwright_core::mock::{MockDevice, MockState};
use portwright_core::vbus::{auto, auto_delayed};
use portwright_core::{DeviceErrorKind, Dongle, Error};

use super::{device_kind, ms, start_at};

const OVER_CURRENT: VbusState = VbusState::Tripped(GuardTrip::OverCurrent);
const DELAY: Duration = Duration::from_millis(50);

async fn booting_board(path: &str) -> (MockDevice, Dongle) {
    start_at(path, Scene::BootingBoard.state()).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trip_after_the_switch_on_is_told_with_its_peak() {
    let (mock, dongle) = booting_board("core/on_trips").await;
    let before_us = mock.scene_clock().await.unwrap();
    let judged = dongle.plug().switch_on(auto(5.5, 0.3)).await.unwrap();
    assert_eq!(judged.state, OVER_CURRENT);
    let peak_a = judged.peak.expect("the inrush was read").to_f64();
    assert!((0.61..0.63).contains(&peak_a), "{peak_a}");
    let took_us = mock.scene_clock().await.unwrap() - before_us;
    assert!((75_000..=110_000).contains(&took_us), "{took_us}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trip_delay_lets_the_inrush_pass() {
    let (_mock, dongle) = booting_board("core/on_delayed").await;
    let plug = dongle.plug();
    let mode = auto_delayed(5.5, 0.3, DELAY);
    let judged = plug.switch_on(mode.clone()).await.unwrap();
    assert_eq!((judged.state, judged.peak), (VbusState::On, None));
    assert_eq!(plug.vbus_mode().await.unwrap(), mode);
    // the totals keep the peak that did not trip
    let peak_a = dongle.meter().totals().await.unwrap().peak_current.to_f64();
    assert!(peak_a > 0.6, "{peak_a}");
    // the on edge of a cycle starts the delay again
    let judged = plug.cycle_judged(ms(500), false, None).await.unwrap();
    assert_eq!(judged.state, VbusState::On);
}

/// 60 mA is below what the board draws after its boot loader: a trip that only the end of the delay shows.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_current_still_too_high_after_the_delay_trips() {
    let (_mock, dongle) = booting_board("core/on_after_delay").await;
    let mode = auto_delayed(5.5, 0.06, Duration::from_millis(150));
    let judged = dongle.plug().switch_on(mode).await.unwrap();
    assert_eq!(judged.state, OVER_CURRENT);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cycle_reports_the_trip_after_its_on_edge() {
    let (_mock, dongle) = booting_board("core/cycle_trips").await;
    let plug = dongle.plug();
    plug.switch_on(auto_delayed(5.5, 0.3, DELAY)).await.unwrap();
    // the limit without the delay, taken while the board runs
    let judged = plug.switch_on(auto(5.5, 0.3)).await.unwrap();
    assert_eq!(judged.state, VbusState::On, "a running board is under it");
    let judged = plug.cycle_judged(ms(500), false, None).await.unwrap();
    assert_eq!(judged.state, OVER_CURRENT);
    let peak_a = judged.peak.expect("the inrush was read").to_f64();
    assert!(peak_a > 0.6, "{peak_a}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn too_long_a_trip_delay_is_refused() {
    let (_mock, dongle) = start_at("core/delay_range", MockState::default()).await;
    let mode = auto_delayed(5.5, 0.3, Duration::from_millis(1_001));
    let e = dongle.plug().switch_on(mode.clone()).await.unwrap_err();
    assert!(e.to_string().contains("a trip delay up to 1 s"), "{e}");
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::Off);
    let settings = dongle.device().settings();
    let e = settings.set_plug_vbus_at_boot(mode).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InvalidArgument);
}

/// A firmware before the trip delay skips the field: the host says so instead of leaving the user with a trip.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_firmware_without_the_trip_delay_is_told() {
    let mut state = MockState::default();
    state.faults.trip_delay_skipped = true;
    let (_mock, dongle) = start_at("core/delay_skipped", state).await;
    let mode = auto_delayed(5.5, 0.3, DELAY);
    let on = dongle.plug().set_vbus_mode(mode.clone()).await;
    assert!(matches!(on, Err(Error::Unimplemented { .. })), "{on:?}");
    let boot = dongle.device().settings().set_plug_vbus_at_boot(mode).await;
    assert!(matches!(boot, Err(Error::Unimplemented { .. })), "{boot:?}");
    let without: VbusMode = auto(5.5, 0.3);
    dongle.plug().set_vbus_mode(without).await.unwrap();
}
