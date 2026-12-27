//! `plug.vbus_off_after` (API-89): the plug goes off by itself, whatever runs then and whoever is connected.

use std::time::Duration;

use portwright_core::api::{DataPath, GuardTrip, PdSource, PdState, VbusMode, VbusState};
use portwright_core::client::observe::{ObserveEvent, PlugObserve, on_change};
use portwright_core::mock::{MockDevice, MockDeviceExt as _, scene::Scene};
use portwright_core::vbus::{auto, force_on, milliseconds};
use portwright_core::{DeviceErrorKind, Dongle, Error};

const fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

/// A mock with plug VBUS on and `after` set.
async fn on_for(name: &str, after: Duration) -> (MockDevice, Dongle) {
    let mock = MockDevice::start(name);
    let dongle = mock.open().await.unwrap();
    let plug = dongle.plug();
    let set = plug
        .with_off_after(Some(after), plug.switch_on(force_on(5.5)))
        .await
        .unwrap();
    assert_eq!((set.answer.state, set.ended), (VbusState::On, None));
    (mock, dongle)
}

async fn state(dongle: &Dongle) -> (VbusState, VbusMode, Option<Duration>) {
    let plug = dongle.plug();
    (
        plug.vbus().await.unwrap(),
        plug.vbus_mode().await.unwrap(),
        plug.vbus_off_after().await.unwrap(),
    )
}

const RAN_OUT: (VbusState, VbusMode, Option<Duration>) =
    (VbusState::TimeUp, VbusMode::ForceOff, None);

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn runs_out() {
    let (mock, dongle) = on_for("off_after/runs_out", secs(600)).await;
    mock.advance(secs(590)).await;
    let (vbus, _, left) = state(&dongle).await;
    assert_eq!(vbus, VbusState::On);
    assert!(left.is_some_and(|left| left < secs(10)), "{left:?}");
    mock.advance(secs(10)).await;
    assert_eq!(state(&dongle).await, RAN_OUT);
    dongle.plug().set_vbus_mode(force_on(5.5)).await.unwrap();
    mock.advance(secs(86_400)).await;
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::On);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn renewed_in_time_and_ended() {
    let (mock, dongle) = on_for("off_after/renewed", secs(10)).await;
    let plug = dongle.plug();
    for _ in 0..3 {
        mock.advance(secs(8)).await;
        plug.set_vbus_off_after(Some(secs(10))).await.unwrap();
    }
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);
    plug.set_vbus_off_after(None).await.unwrap();
    mock.advance(secs(60)).await;
    let (vbus, _, left) = state(&dongle).await;
    assert_eq!((vbus, left), (VbusState::On, None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_write_of_off_ends_it_and_another_mode_does_not() {
    let (mock, dongle) = on_for("off_after/off", secs(10)).await;
    let plug = dongle.plug();
    plug.set_vbus_mode(auto(5.5, 1.0)).await.unwrap();
    assert!(plug.vbus_off_after().await.unwrap().is_some());
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();
    assert_eq!(plug.vbus_off_after().await.unwrap(), None);
    mock.advance(secs(60)).await;
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cycle_that_runs_at_the_end_does_not_switch_on_again() {
    // in the off time, and in the wait before it
    for (off, after) in [(5.0, None), (1.0, Some(5.0))] {
        let (_mock, dongle) = on_for("off_after/cycle", secs(2)).await;
        let ended = dongle
            .plug()
            .vbus_cycle(milliseconds(off), false, after.map(milliseconds))
            .await;
        assert_eq!(ended.unwrap(), VbusState::TimeUp);
        assert_eq!(state(&dongle).await, RAN_OUT);
    }
    let (_mock, dongle) = on_for("off_after/pulse", secs(2)).await;
    let pulse = dongle
        .plug()
        .vbus_pulse(milliseconds(0.5), Some(milliseconds(1.8)))
        .await
        .unwrap();
    assert_eq!(pulse.state, VbusState::TimeUp);
    assert_eq!(state(&dongle).await, RAN_OUT);

    let (_mock, dongle) = on_for("off_after/usb_cycle", secs(2)).await;
    let ended = dongle.plug().usb_cycle(milliseconds(5.0), true).await;
    assert_eq!(ended.unwrap(), VbusState::TimeUp);
    assert_eq!(state(&dongle).await, RAN_OUT);
    let data = dongle.plug().data().await.unwrap();
    assert_eq!(data, DataPath::Connected, "data comes back as ever");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pd_source_ends_first() {
    let mock = MockDevice::start_scene("off_after/pd", Scene::Phone);
    let dongle = mock.open().await.unwrap();
    let plug = dongle.plug();
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();
    let source = portwright_core::pd::source(0.5, None);
    plug.with_off_after(Some(secs(10)), plug.set_pd_source(source))
        .await
        .unwrap();
    mock.advance(secs(5)).await;
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);
    plug.set_vbus_off_after(Some(secs(10))).await.unwrap();
    mock.advance(secs(10)).await;
    assert_eq!(plug.pd_source().await.unwrap(), PdSource::Off);
    assert_eq!(plug.pd_state().await.unwrap(), PdState::Off);
    assert_eq!(state(&dongle).await, RAN_OUT);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_counts_without_the_client() {
    let (mock, dongle) = on_for("off_after/client_gone", secs(10)).await;
    dongle.close().await.unwrap();
    mock.advance(secs(5)).await;
    let dongle = mock.open().await.unwrap();
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::On);
    dongle.close().await.unwrap();
    mock.advance(secs(5)).await;
    assert_eq!(state(&mock.open().await.unwrap()).await, RAN_OUT);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_trip_keeps_its_reason() {
    let (mock, dongle) = on_for("off_after/trip", secs(10)).await;
    let cut = VbusState::Tripped(GuardTrip::OverCurrent);
    mock.with(move |s| s.plug_vbus = cut).await;
    mock.advance(secs(10)).await;
    assert_eq!(state(&dongle).await, (cut, VbusMode::ForceOff, None));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_restart_ends_it() {
    let (mock, dongle) = on_for("off_after/restart", secs(10)).await;
    mock.with(|s| s.reset(portwright_core::mock::ResetCause::Pin))
        .await;
    assert_eq!(dongle.plug().vbus_off_after().await.unwrap(), None);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_time_out_of_the_range_is_refused() {
    let (_mock, dongle) = on_for("off_after/range", secs(10)).await;
    let plug = dongle.plug();
    for wrong in [Duration::from_millis(999), secs(86_401), Duration::MAX] {
        let e = plug.set_vbus_off_after(Some(wrong)).await.unwrap_err();
        assert_eq!(e.device_kind(), Some(DeviceErrorKind::InvalidArgument));
        assert!(e.to_string().contains("1 s to 24 h"), "{e}");
    }
    assert!(plug.vbus_off_after().await.unwrap().is_some());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_time_an_earlier_one_ends() {
    let (mock, dongle) = on_for("off_after/ended", secs(10)).await;
    let plug = dongle.plug();
    let set = plug
        .with_off_after(None, plug.switch_on(force_on(5.5)))
        .await
        .unwrap();
    assert!(set.ended.is_some());
    mock.advance(secs(60)).await;
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_switch_on_puts_the_time_back() {
    let (_mock, dongle) = on_for("off_after/refused", secs(600)).await;
    let plug = dongle.plug();
    for asked in [Some(secs(5)), None] {
        // the mock has 5 V: over this limit
        let refused = plug.with_off_after(asked, plug.switch_on(force_on(4.0)));
        assert!(refused.await.is_err());
        let left = plug.vbus_off_after().await.unwrap();
        assert!(left.is_some_and(|left| left > secs(500)), "{left:?}");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_older_firmware_switches_on_without_a_time_only() {
    let mock = MockDevice::start("off_after/older");
    mock.with(|s| s.faults.no_off_after = true).await;
    let dongle = mock.open().await.unwrap();
    let plug = dongle.plug();
    let e = plug
        .with_off_after(Some(secs(10)), plug.switch_on(force_on(5.5)))
        .await
        .unwrap_err();
    assert!(matches!(e, Error::Unimplemented { .. }), "{e}");
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);
    let set = plug
        .with_off_after(None, plug.switch_on(force_on(5.5)))
        .await
        .unwrap();
    assert_eq!((set.answer.state, set.ended), (VbusState::On, None));
}

/// Told when it is set, renewed and over, and not while it counts.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observers_hear_the_changes_only() {
    let (mock, dongle) = on_for("off_after/observe", secs(10)).await;
    let changes = PlugObserve::default().vbus_off_after(on_change(Duration::ZERO));
    let mut seen = dongle.plug().observe(changes).await.unwrap().into_inner();
    let mut next = async || loop {
        let event = tokio::time::timeout(secs(2), seen.recv_event()).await;
        if let ObserveEvent::Update(update) = event.expect("an update in time").unwrap() {
            return update.value.vbus_off_after.unwrap().map(|ms| ms.value);
        }
    };
    assert!(mock.play(Duration::ZERO).await, "the value now");
    assert!(next().await.is_some());
    assert!(!mock.play(secs(5)).await, "nothing while it counts");
    let plug = dongle.plug();
    plug.set_vbus_off_after(Some(secs(20))).await.unwrap();
    assert!(mock.play(Duration::ZERO).await, "renewed");
    assert!(next().await.is_some_and(|ms| ms > 19_000));
    assert!(mock.play(secs(20)).await, "the end");
    assert_eq!(next().await, None);
}
