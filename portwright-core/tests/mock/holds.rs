//! Holds on `plug`, `vio` and `header` (API-88): what the dongle does when the program that holds one is lost. The order
//! of the safe values is the generated one, the same as in the firmware.

use portwright_core::FirmwareVariant;
use portwright_core::hold::{Hold, HoldEnd, Millis};
use portwright_core::mock::scene::Scene;
use wire_weaver::shrink_wrap::UNib32;
use wire_weaver_client::Error as LinkError;
use ww_client_server::ErrorKindOwned;
use ww_lifecycle::{Event, HoldTime, LastActionOwned, Outcome};

use super::*;

#[path = "../../examples/hold_supply.rs"]
#[expect(dead_code, reason = "its `main` is for a dongle")]
mod hold_supply;

/// The program of the book's page: VBUS is on while it runs, and off after its end.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_example_supplies_the_device_while_it_runs() {
    let (_mock, dongle) = lab("core/hold-example", Scene::BootingBoard).await;
    let highest_a = hold_supply::supply(&dongle, 2).await.unwrap();
    assert!(highest_a > 0.0, "{highest_a}");
    assert_done(&last_action(&dongle).await, Event::Closed, "burn-in");
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::Off);
}

/// The shortest hold time a device grants.
pub(super) const SHORTEST: Millis<u32> = Millis::new(10);

pub(super) async fn lab(path: &str, scene: Scene) -> (MockDevice, Dongle) {
    let mut state = scene.state();
    state.firmware_variant = FirmwareVariant::Lab;
    start_at(path, state).await
}

/// What `lifecycle.last_action` says once the device is done with it.
pub(super) async fn last_action(dongle: &Dongle) -> LastActionOwned {
    let done = async {
        loop {
            let read = dongle.client().lifecycle().read_last_action().read();
            let last = read.await.expect("the lab firmware has `lifecycle`");
            let is_over = matches!(
                &last,
                LastActionOwned::Action { outcome, .. } if *outcome != Outcome::Acting
            );
            if is_over {
                return last;
            }
        }
    };
    let limit = Duration::from_secs(20);
    tokio::time::timeout(limit, done)
        .await
        .expect("the hold ends")
}

/// Asserts how the last hold ended, and that every safe value was written.
#[track_caller]
pub(super) fn assert_done(last: &LastActionOwned, expected: Event, holder: &str) {
    let LastActionOwned::Action {
        event,
        who,
        outcome,
        failed,
        ..
    } = last
    else {
        panic!("nothing happened");
    };
    assert_eq!((*event, *outcome), (expected, Outcome::Done), "{last:?}");
    assert_eq!(who, holder, "{last:?}");
    assert_eq!(failed.get().0, 0, "a safe value was refused: {last:?}");
}

/// The phone charges from the PD source: plug VBUS is on, and only the source may switch it.
pub(super) async fn charge(mock: &MockDevice, dongle: &Dongle) {
    let plug = dongle.plug();
    let source = portwright_core::pd::source(0.5, None);
    plug.set_pd_source(source).await.unwrap();
    mock.advance(Duration::from_secs(1)).await;
    assert_eq!(plug.vbus().await.unwrap(), VbusState::On);
    // so the source has to go off first: VBUS alone is refused
    let refused = plug.set_vbus_mode(VbusMode::ForceOff).await;
    assert!(refused.is_err(), "the source holds VBUS");
}

pub(super) async fn assert_plug_off(dongle: &Dongle) {
    let plug = dongle.plug();
    assert_eq!(plug.pd_source().await.unwrap(), PdSource::Off);
    assert_eq!(plug.vbus_mode().await.unwrap(), VbusMode::ForceOff);
    assert_eq!(plug.vbus().await.unwrap(), VbusState::Off);
}

/// A program that stops giving signs of life, as a killed one does.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_silent_program_ends_the_pd_source_and_then_vbus() {
    let (mock, dongle) = lab("core/hold-pd-silent", Scene::Phone).await;
    charge(&mock, &dongle).await;
    let hold = dongle.client().plug().hold("charger").time(SHORTEST);
    let hold = hold.take().await.unwrap();
    assert_done(&last_action(&dongle).await, Event::Lost, "charger");
    assert_plug_off(&dongle).await;
    // nothing switches on again by itself, and the program hears of its loss
    let e = hold.alive().await.unwrap_err();
    assert!(matches!(e, LinkError::HoldLost(_)), "{e:?}");
}

/// The end of a program that still runs: both ends switch the plug off, and `Leave` keeps it as it is.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_end_of_a_hold_says_what_the_plug_does() {
    for (path, how, event) in [
        ("core/hold-lost", HoldEnd::Lost, Event::Lost),
        ("core/hold-closed", HoldEnd::Closed, Event::Closed),
    ] {
        let (mock, dongle) = lab(path, Scene::Phone).await;
        charge(&mock, &dongle).await;
        let hold = dongle.client().plug().hold("charger").auto_feed();
        let hold = hold.take().await.unwrap();
        hold.end(how).send().await.unwrap();
        assert_done(&last_action(&dongle).await, event, "charger");
        assert_plug_off(&dongle).await;
    }
    let (mock, dongle) = lab("core/hold-leave", Scene::Phone).await;
    charge(&mock, &dongle).await;
    let hold = dongle.client().plug().hold("charger").auto_feed();
    let hold = hold.take().await.unwrap();
    hold.end(HoldEnd::Leave).send().await.unwrap();
    assert_eq!(dongle.plug().vbus().await.unwrap(), VbusState::On);
    let source = dongle.plug().pd_source().await.unwrap();
    assert_ne!(source, PdSource::Off);
}

pub(super) async fn granted(hold: &Hold) -> u32 {
    hold.alive().await.unwrap();
    hold.time().get()
}

/// VIO goes to 0 V and the relay opens. The header's VBUS switch has no safe value and stays on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn vio_and_the_relay_go_off_and_header_vbus_stays() {
    let (mock, dongle) = lab("core/hold-header", Scene::Phone).await;
    let (vio, header) = (dongle.vio(), dongle.header());
    let client = dongle.client();
    let on_vio = client.vio().hold("bench").auto_feed().take();
    let on_vio = on_vio.await.unwrap();
    let on_header = client.header().hold("bench").auto_feed().take();
    let on_header = on_header.await.unwrap();
    assert_eq!(granted(&on_vio).await, 2_000);
    vio.set_level(mv(3_300)).await.unwrap();
    header.set_relay(true).await.unwrap();
    let on = portwright_core::vbus::force_on(5.5);
    header.set_vbus_sw_mode(on.clone()).await.unwrap();

    let open = client.lifecycle().read_open_holds().read().await.unwrap();
    assert_eq!(open.len(), 2, "{open:?}");
    for hold in &open {
        assert_eq!(hold.who, "bench");
        assert_eq!(hold.time, HoldTime::new(UNib32(2_000)));
    }

    on_vio.end(HoldEnd::Lost).send().await.unwrap();
    assert_done(&last_action(&dongle).await, Event::Lost, "bench");
    assert_eq!(vio.level().await.unwrap().to_f64(), 0.0);
    assert!(header.relay().await.unwrap(), "held on its own");
    on_header.end(HoldEnd::Lost).send().await.unwrap();
    while header.relay().await.unwrap() {
        tokio::task::yield_now().await;
    }
    assert_eq!(header.vbus_sw_mode().await.unwrap(), on);
    let open = client.lifecycle().read_open_holds().read().await.unwrap();
    assert!(open.is_empty(), "{open:?}");
    assert_eq!(mock.with(|s| s.hold_changes).await, 4);
}

/// A longer time than the API allows is cut to 60 s, and a restart waits until the hold is over.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_hold_lasts_a_minute_at_most_and_blocks_a_restart() {
    let (_mock, dongle) = lab("core/hold-limits", Scene::Phone).await;
    let hold = dongle.client().plug().hold("bench");
    let hold = hold.time(Millis::new(600_000)).take().await.unwrap();
    assert_eq!(granted(&hold).await, 60_000);
    let e = dongle
        .device()
        .reboot(ww_dfu::BootTarget::App)
        .await
        .unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    hold.end(HoldEnd::Leave).send().await.unwrap();
}

/// The standard firmware has the same API and takes no hold: the program learns that nothing protects its outputs.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_standard_firmware_refuses_a_hold() {
    let (mock, dongle) = start("core/hold-standard").await;
    let client = dongle.client();
    for hold in [
        client.plug().hold("bench"),
        client.vio().hold("bench"),
        client.header().hold("bench"),
    ] {
        let e = hold.take().await.unwrap_err();
        let is_unsupported = matches!(
            &e,
            LinkError::RemoteError(e) if matches!(e.kind, ErrorKindOwned::OperationNotSupported)
        );
        assert!(is_unsupported, "{e:?}");
    }
    let read = client.lifecycle().read_last_action().read().await;
    assert!(read.is_err(), "{read:?}");
    assert_eq!(mock.with(|s| s.hold_changes).await, 0);
}
