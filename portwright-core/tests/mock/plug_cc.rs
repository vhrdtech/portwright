//! `plug.cc` (API-90): the DUT's pull, seen only while the board has one of its own on the line.

use std::time::Duration;

use portwright_core::Dongle;
use portwright_core::api::{CcPolarity, CcPull, CcRole, CcState, UcpdPort, VbusMode};
use portwright_core::client::observe::{ObserveEvent, PlugObserve, on_change};
use portwright_core::mock::scene::Scene;
use portwright_core::mock::{MockDevice, MockState};
use portwright_core::vbus::force_on;

use super::start_at;

const UNKNOWN: (CcPolarity, CcPull) = (CcPolarity::Unknown, CcPull::Unknown);
const OPEN: (CcPolarity, CcPull) = (CcPolarity::Unknown, CcPull::Open);
const SINK: (CcPolarity, CcPull) = (CcPolarity::Cc1, CcPull::Rd);
const SOURCE: (CcPolarity, CcPull) = (CcPolarity::Cc1, CcPull::Rp);

async fn board(name: &str, state: MockState) -> (MockDevice, Dongle) {
    start_at(&format!("plug_cc/{name}"), state).await
}

async fn cc(dongle: &Dongle) -> (CcPolarity, CcPull) {
    let CcState { polarity, pull } = dongle.plug().cc().await.unwrap();
    (polarity, pull)
}

async fn vbus(dongle: &Dongle, mode: VbusMode) {
    dongle.plug().set_vbus_mode(mode).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_pulls_down_is_seen_while_vbus_is_on() {
    for (i, (pull, seen)) in [
        (CcPull::Open, OPEN),
        (CcPull::Rd, SINK),
        (CcPull::Ra, (CcPolarity::Cc1, CcPull::Ra)),
        // another source looks like nothing at all
        (CcPull::Rp, OPEN),
    ]
    .into_iter()
    .enumerate()
    {
        let state = MockState {
            plug_pull: pull,
            ..MockState::default()
        };
        let (_mock, dongle) = board(&format!("down{i}"), state).await;
        assert_eq!(cc(&dongle).await, UNKNOWN, "{pull:?}, VBUS off");
        vbus(&dongle, force_on(5.5)).await;
        assert_eq!(cc(&dongle).await, seen, "{pull:?}");
        vbus(&dongle, VbusMode::ForceOff).await;
        assert_eq!(cc(&dongle).await, UNKNOWN, "{pull:?}, VBUS off again");
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_charger_is_seen_by_a_sink_only() {
    let (_mock, dongle) = board("charger", Scene::Charger.state()).await;
    let role = async |role| {
        dongle
            .debug()
            .ucpd_role(UcpdPort::Ucpd2, role)
            .await
            .unwrap();
        cc(&dongle).await
    };
    assert_eq!(cc(&dongle).await, UNKNOWN);
    assert_eq!(role(CcRole::Rd).await, SOURCE);
    assert_eq!(role(CcRole::Rp3A0).await, OPEN);
    assert_eq!(role(CcRole::Off).await, UNKNOWN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_board_on_its_plug_sees_the_source() {
    let mut state = MockState::default();
    state.boot_from_plug(5_000);
    let (mock, dongle) = board("from_plug", state).await;
    assert_eq!(cc(&dongle).await, SOURCE);
    mock.with(|s| s.set_plug_supply(0)).await;
    assert_eq!(
        cc(&dongle).await,
        UNKNOWN,
        "the computer supplies the board"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_pd_source_sees_its_sink() {
    let (_mock, dongle) = board("pd", Scene::Phone.state()).await;
    let source = portwright_core::pd::source(1.5, None);
    dongle.plug().set_pd_source(source).await.unwrap();
    assert_eq!(cc(&dongle).await, SINK);
    let off = portwright_core::api::PdSource::Off;
    dongle.plug().set_pd_source(off).await.unwrap();
    assert_eq!(cc(&dongle).await, UNKNOWN);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn observers_hear_the_changes_only() {
    let (mock, dongle) = board("observe", MockState::default()).await;
    let changes = PlugObserve::default().cc(on_change(Duration::ZERO));
    let mut seen = dongle.plug().observe(changes).await.unwrap().into_inner();
    let mut next = async || loop {
        let event = tokio::time::timeout(Duration::from_secs(2), seen.recv_event()).await;
        if let ObserveEvent::Update(update) = event.expect("an update in time").unwrap() {
            return update.value.cc.unwrap().pull;
        }
    };
    // an observer gets one update per ms at most, and only this moves the clock
    const STEP: Duration = Duration::from_millis(15);
    assert!(mock.play(STEP).await, "the value now");
    assert_eq!(next().await, CcPull::Unknown);
    vbus(&dongle, force_on(5.5)).await;
    assert!(mock.play(STEP).await, "VBUS on");
    assert_eq!(next().await, CcPull::Open);
    assert!(!mock.play(Duration::from_secs(1)).await, "nothing changes");
    mock.with(|s| s.plug_pull = CcPull::Rd).await;
    assert!(mock.play(STEP).await, "a device comes");
    assert_eq!(next().await, CcPull::Rd);
    vbus(&dongle, VbusMode::ForceOff).await;
    assert!(mock.play(STEP).await, "VBUS off");
    assert_eq!(next().await, CcPull::Unknown);
}
