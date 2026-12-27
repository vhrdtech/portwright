//! What a person chose for a level that a program holds (`lifecycle.choices`, FW-127), on the mock: the longer hold time,
//! going on without a host, and what a restart, a damaged store and a reset make of it.

use std::time::Instant;

use portwright_core::FirmwareVariant;
use portwright_core::hold::{
    ChoiceError, HEADER, HoldEnd, Millis, PLUG, PathId, StoreState, VIO, WithoutHost, hold_time,
};
use portwright_core::mock::{HOLD_CHOICES, ResetCause};
use wire_weaver::shrink_wrap::UNib32;
use ww_lifecycle::{Event, HoldTime, LastActionOwned, LevelChoicesOwned, Outcome};

use super::holds::{SHORTEST, assert_done, assert_plug_off, charge, granted, lab, last_action};
use super::*;
use portwright_core::mock::scene::Scene;
use wire_weaver_client::CallError;

#[path = "../../examples/hold_choice.rs"]
#[expect(dead_code, reason = "its `main` is for a dongle")]
mod hold_choice;

fn time(ms: u32) -> Option<HoldTime> {
    Some(hold_time(Millis::new(ms)))
}

async fn choose(
    dongle: &Dongle,
    level: [PathId; 1],
    time: Option<HoldTime>,
    without_host: WithoutHost,
) -> Result<(), CallError<ChoiceError>> {
    let lifecycle = dongle.client().lifecycle();
    lifecycle
        .set_level(level.to_vec(), time, without_host)
        .call()
        .await
}

async fn levels(dongle: &Dongle) -> LevelChoicesOwned {
    let read = dongle.client().lifecycle().read_levels().read();
    read.await.expect("the lab firmware has the choices")
}

/// What was chosen, by level: the time in ms and whether it keeps going. Nothing for a level as the API declares it.
async fn chosen(dongle: &Dongle) -> Vec<([PathId; 1], Option<u32>, bool)> {
    let levels = levels(dongle).await;
    assert_eq!(levels.stored, StoreState::Loaded);
    assert_eq!(levels.levels.len(), 3, "{levels:?}");
    let chosen = levels.levels.iter().map(|level| {
        assert!(level.keep_going_allowed);
        let (default, max) = (level.time_default.get().0, level.time_max.get().0);
        assert_eq!((default, max), (2_000, 60_000));
        let time = level.time.map(|time| time.get().0);
        let keeps_going = level.without_host == WithoutHost::KeepGoing;
        ([level.level[0]], time, keeps_going)
    });
    let is_changed = |(_, time, keeps): &([PathId; 1], Option<u32>, bool)| time.is_some() || *keeps;
    chosen.filter(is_changed).collect()
}

/// The dongle loses its power and starts again with what is in its flash.
async fn power_cycle(mock: &MockDevice) {
    mock.with(|s| s.reset(ResetCause::PowerOn)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_choice_counts_after_a_restart_and_after_the_other_firmware() {
    let (mock, dongle) = lab("core/choice-restart", Scene::Phone).await;
    assert!(chosen(&dongle).await.is_empty());
    let set = choose(&dongle, PLUG, time(10_000), WithoutHost::Stop);
    set.await.unwrap();
    let set = choose(&dongle, VIO, None, WithoutHost::KeepGoing);
    set.await.unwrap();
    let expected = [(PLUG, Some(10_000), false), (VIO, None, true)];
    assert_eq!(chosen(&dongle).await, expected);

    let device = dongle.device();
    let restart = device.reboot(ww_dfu::BootTarget::App);
    restart.await.unwrap();
    assert_eq!(chosen(&dongle).await, expected);
    power_cycle(&mock).await;
    assert_eq!(chosen(&dongle).await, expected);
    let hold = dongle.client().plug().hold("bench").auto_feed();
    let hold = hold.take().await.unwrap();
    assert_eq!(granted(&hold).await, 10_000);
    hold.end(HoldEnd::Closed).send().await.unwrap();

    // the standard firmware stores a setting of its own meanwhile
    let mut state = mock.state().await;
    state.firmware_variant = FirmwareVariant::Standard;
    let (standard, other) = start_at("core/choice-standard", state).await;
    let settings = other.device().settings();
    settings.set_meter_window(ms(20)).await.unwrap();
    let refused = choose(&other, PLUG, None, WithoutHost::KeepGoing).await;
    assert!(refused.is_err(), "standard has no holds");
    let mut state = standard.state().await;
    state.firmware_variant = FirmwareVariant::Lab;
    let (_back, dongle) = start_at("core/choice-back", state).await;
    assert_eq!(chosen(&dongle).await, expected);
}

/// The program of the book's page, and what the device under test gets from it: the plug has 10 s from then on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_example_gives_the_plug_a_longer_time() {
    let (_mock, dongle) = lab("core/choice-example", Scene::Phone).await;
    hold_choice::give_more_time(&dongle).await.unwrap();
    assert_eq!(chosen(&dongle).await, [(PLUG, Some(10_000), false)]);
}

/// A silent program loses the plug after the chosen time, not after the 2 s of the API.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_program_has_the_longer_time() {
    const CHOSEN: Duration = Duration::from_millis(2_500);
    let (mock, dongle) = lab("core/choice-longer", Scene::Phone).await;
    let set = choose(&dongle, PLUG, time(2_500), WithoutHost::Stop);
    set.await.unwrap();
    charge(&mock, &dongle).await;
    let taken = Instant::now();
    let hold = dongle.client().plug().hold("charger").take().await.unwrap();
    assert_done(&last_action(&dongle).await, Event::Lost, "charger");
    // the host saw the end after the dongle did, and asked before the dongle granted the hold
    assert!(taken.elapsed() >= CHOSEN);
    assert_plug_off(&dongle).await;
    drop(hold);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_level_that_keeps_going_stays_on_without_its_program() {
    let (mock, dongle) = lab("core/choice-keep", Scene::Phone).await;
    let set = choose(&dongle, PLUG, None, WithoutHost::KeepGoing);
    set.await.unwrap();
    charge(&mock, &dongle).await;
    let hold = dongle.client().plug().hold("charger").time(SHORTEST);
    let hold = hold.take().await.unwrap();
    let last = last_action(&dongle).await;
    let is_kept = matches!(
        &last,
        LastActionOwned::Action {
            event: Event::Lost,
            outcome: Outcome::Kept,
            ..
        }
    );
    assert!(is_kept, "{last:?}");
    let plug = dongle.plug();
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);
    assert_ne!(plug.pd_source().await.unwrap(), PdSource::Off);
    drop(hold);

    // the choice is for this level only
    let header = dongle.header();
    header.set_relay(true).await.unwrap();
    let hold = dongle.client().header().hold("bench").time(SHORTEST);
    let _hold = hold.take().await.unwrap();
    while header.relay().await.unwrap() {
        tokio::task::yield_now().await;
    }
}

/// The plug was to keep going, but its record is damaged: it goes off with its program, as the API declares.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_damaged_choice_never_leaves_an_output_on() {
    let (mock, dongle) = lab("core/choice-damaged", Scene::Phone).await;
    let set = choose(&dongle, PLUG, None, WithoutHost::KeepGoing);
    set.await.unwrap();
    mock.with(|s| s.settings_flash.write_record(HOLD_CHOICES, &[0xa5; 24]))
        .await;
    power_cycle(&mock).await;
    let shown = levels(&dongle).await;
    assert_eq!(shown.stored, StoreState::Unreadable);
    let is_declared = |level: &ww_lifecycle::LevelChoiceOwned| {
        level.time.is_none() && level.without_host == WithoutHost::Stop
    };
    assert!(shown.levels.iter().all(is_declared), "{shown:?}");

    charge(&mock, &dongle).await;
    let hold = dongle.client().plug().hold("charger").time(SHORTEST);
    let _hold = hold.take().await.unwrap();
    assert_done(&last_action(&dongle).await, Event::Lost, "charger");
    assert_plug_off(&dongle).await;

    // nothing is stored over it unasked
    let refused = choose(&dongle, PLUG, None, WithoutHost::KeepGoing).await;
    let refused = refused.unwrap_err();
    assert!(
        matches!(refused, CallError::Device(ChoiceError::StoreUnreadable)),
        "{refused:?}"
    );
    let reset = dongle.client().lifecycle().reset_levels().call();
    reset.await.unwrap();
    assert!(chosen(&dongle).await.is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_choice_the_api_does_not_allow_is_refused_and_changes_nothing() {
    let (mock, dongle) = lab("core/choice-refused", Scene::Phone).await;
    for ms in [9, 60_001] {
        let refused = choose(&dongle, VIO, time(ms), WithoutHost::KeepGoing).await;
        let refused = refused.unwrap_err();
        let is_range = matches!(
            refused,
            CallError::Device(ChoiceError::TimeOutOfRange { .. })
        );
        assert!(is_range, "{refused:?}");
    }
    // the meter has no hold
    let meter = [PathId::new(UNib32(3))];
    let refused = choose(&dongle, meter, None, WithoutHost::Stop).await;
    let refused = refused.unwrap_err();
    assert!(
        matches!(refused, CallError::Device(ChoiceError::NoSuchLevel)),
        "{refused:?}"
    );
    mock.with(|s| s.settings_fault = Some(1)).await;
    let refused = choose(&dongle, VIO, None, WithoutHost::KeepGoing).await;
    assert!(refused.is_err(), "the flash failed");
    assert!(chosen(&dongle).await.is_empty());
}

/// `device.settings.reset` takes every setting back to its default, what was chosen for a hold too, on both firmwares.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_settings_reset_forgets_the_choices() {
    for (path, variant) in [
        ("core/choice-reset-lab", FirmwareVariant::Lab),
        ("core/choice-reset-standard", FirmwareVariant::Standard),
    ] {
        let (mock, dongle) = lab(&format!("{path}-before"), Scene::Phone).await;
        let set = choose(&dongle, HEADER, time(30_000), WithoutHost::KeepGoing);
        set.await.unwrap();
        let mut state = mock.state().await;
        state.firmware_variant = variant;
        let (mock, dongle) = start_at(path, state).await;
        dongle.device().settings().reset().await.unwrap();
        let mut state = mock.state().await;
        state.firmware_variant = FirmwareVariant::Lab;
        let (_mock, dongle) = start_at(&format!("{path}-after"), state).await;
        assert!(chosen(&dongle).await.is_empty(), "{path}");
    }
}
