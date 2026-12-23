//! What a charger on the plug offers (`plug.pd.caps`, API-24), and what the dongle refuses while its PD sink has the plug.

use std::time::Duration;

use portwright_core::api::*;
use portwright_core::mock::scene::Scene;
use portwright_core::mock::{Charger, MockDevice, MockState};
use portwright_core::pd::PowerObject;
use portwright_core::vbus::{auto, auto_delayed};
use portwright_core::{DeviceErrorKind, Dongle, Error};

use super::{click, device_kind, ms, start_at};

const WAIT: Duration = Duration::from_secs(10);

async fn on_a_charger(path: &str, charger: Charger) -> (MockDevice, Dongle) {
    let mut state = Scene::Charger.state();
    state.charger = Some(charger);
    start_at(path, state).await
}

/// A charger that leaves its VBUS on after the reading: the sink keeps the plug.
async fn held(path: &str) -> (MockDevice, Dongle) {
    let charger = Charger {
        keeps_vbus: true,
        ..Charger::wall_65w()
    };
    let (mock, dongle) = on_a_charger(path, charger).await;
    dongle.plug().pd_caps(WAIT).await.unwrap();
    (mock, dongle)
}

#[track_caller]
fn names_the_sink(what: &str, e: Error) {
    let text = e.to_string();
    assert!(text.contains("PD sink"), "{what}: {text}");
    assert_eq!(device_kind(e), DeviceErrorKind::Refused, "{what}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charger_shows_every_offer_and_the_plug_is_free_again() {
    let (_mock, dongle) = on_a_charger("core/caps", Charger::wall_65w()).await;
    let plug = dongle.plug();
    for _ in 0..2 {
        let charger = plug.pd_caps(WAIT).await.unwrap();
        assert_eq!(charger.end, PdCapsEnd::Contract);
        assert_eq!((charger.rp, charger.revision), (RpCurrent::A3_0, Some(3)));
        assert!((charger.vbus_v - 5.12).abs() < 0.01, "{}", charger.vbus_v);
        assert_eq!(charger.offers.len(), 6);
        let most = charger.offers.iter().filter_map(|o| o.max_power_mw).max();
        assert_eq!(most, Some(65_000));
        assert!(matches!(
            charger.offers[4].object,
            PowerObject::SprPps { .. }
        ));
    }
    let judged = plug.switch_on(auto(5.5, 1.0)).await.unwrap();
    assert_eq!(judged.state, VbusState::On);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charger_without_pd_shows_its_type_c_current() {
    let (_mock, dongle) = on_a_charger("core/caps_no_pd", Charger::without_pd()).await;
    let charger = dongle.plug().pd_caps(WAIT).await.unwrap();
    assert_eq!(charger.end, PdCapsEnd::NoPd);
    assert_eq!(charger.rp_current_ma, Some(1_500));
    assert_eq!((charger.revision, charger.offers.len()), (None, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn without_a_charger_the_wait_ends_and_the_plug_is_free() {
    let (mock, dongle) = start_at("core/caps_none", Scene::Charger.state()).await;
    mock.with(MockState::unplug_charger).await;
    let e = dongle.plug().pd_caps(WAIT).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Timeout);
    let judged = dongle.plug().switch_on(auto(5.5, 1.0)).await.unwrap();
    assert_eq!(judged.state, VbusState::On);
    // and now the dongle gives the plug VBUS
    let e = dongle.plug().pd_caps(WAIT).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::Refused);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nothing_switches_the_plug_on_while_the_sink_has_it() {
    let (mock, dongle) = held("core/caps_held").await;
    let plug = dongle.plug();
    for mode in [
        portwright_core::vbus::force_on(5.5),
        auto(5.5, 1.0),
        auto_delayed(5.5, 1.0, Duration::from_millis(50)),
    ] {
        names_the_sink("mode", plug.set_vbus_mode(mode).await.unwrap_err());
    }
    names_the_sink(
        "cycle",
        plug.vbus_cycle(ms(500), false, None).await.unwrap_err(),
    );
    names_the_sink(
        "source",
        plug.set_pd_source(portwright_core::pd::source(0.5, None))
            .await
            .unwrap_err(),
    );
    names_the_sink("second reading", plug.pd_caps(WAIT).await.unwrap_err());
    // off stays possible
    plug.set_vbus_mode(VbusMode::ForceOff).await.unwrap();

    mock.with(MockState::unplug_charger).await;
    let judged = plug.switch_on(auto(5.5, 1.0)).await.unwrap();
    assert_eq!(judged.state, VbusState::On);
}

/// `pw power on` judges the first load only after a switch-on: a refusal does not wait for it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_refused_switch_on_is_told_at_once() {
    let (mock, dongle) = held("core/caps_on_refused").await;
    let before_us = mock.scene_clock().await.unwrap();
    for mode in [
        auto(5.5, 1.0),
        auto_delayed(5.5, 1.0, Duration::from_secs(1)),
    ] {
        names_the_sink(
            "switch on",
            dongle.plug().switch_on(mode).await.unwrap_err(),
        );
    }
    assert_eq!(mock.scene_clock().await.unwrap(), before_us);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_button_and_the_boot_setting_leave_the_plug_off() {
    let (mock, dongle) = held("core/caps_button").await;
    let settings = dongle.device().settings();
    settings
        .set_plug_vbus_at_boot(auto(5.5, 1.0))
        .await
        .unwrap();
    let inputs = dongle.inputs();
    let mut events = inputs.events().await.unwrap();
    for action in [ButtonAction::ToggleVbus, ButtonAction::CycleVbus] {
        inputs.set_button_action(action).await.unwrap();
        let (acted, outcome, _) = click(&mock, &mut events).await;
        assert_ne!(outcome, ActionOutcome::Done, "{acted:?}");
    }
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::Off);
    // a restart does not forget the charger
    mock.with(|s| s.reset(portwright_core::mock::ResetCause::Software))
        .await;
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::Off);
    names_the_sink(
        "after a restart",
        dongle
            .plug()
            .set_vbus_mode(portwright_core::vbus::force_on(5.5))
            .await
            .unwrap_err(),
    );
}
