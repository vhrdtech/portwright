//! The CAN ports (API-31): set up, frames both ways with the mock's second node, the pins they take, and what stops
//! them.

use portwright_core::can::{
    CanRx, ErrorState, Mode, ProtocolError, Rate, RxEvent, Setup, filter_config, frame_text,
    parse_filter,
};

use portwright_core::FirmwareVariant;
use portwright_core::client::observe::{CanObserve, CanUpdate, Observer};

use super::*;

const LIMIT: Duration = Duration::from_millis(100);

/// A dongle at VIO 3.3 V with VBUS on the plug, and a node on the bus of `side` that answers.
async fn ready(path: &str, side: Side) -> (MockDevice, Dongle) {
    let lab = MockState {
        firmware_variant: FirmwareVariant::Lab,
        ..MockState::default()
    };
    let mock = MockDevice::start_with(path, lab);
    let dongle = mock.open().await.unwrap();
    dongle.vio().set_level(mv(3_300)).await.unwrap();
    let on = VbusMode::ForceOn {
        max_voltage: mv(5_500),
    };
    dongle.plug().set_vbus_mode(on).await.unwrap();
    mock.with(move |s| {
        let node = &mut s.can[side.index() as usize].node;
        node.connected = true;
        node.answers = true;
    })
    .await;
    (mock, dongle)
}

async fn next_frame(rx: &mut CanRx) -> String {
    match rx.recv().await.unwrap() {
        RxEvent::Frame(r) => {
            assert!(r.t_us.is_some());
            frame_text::display(&r.frame).to_string()
        }
        RxEvent::Lost(n) => format!("lost {n}"),
    }
}

async fn send(dongle: &Dongle, side: Side, frames: &[&str]) -> bool {
    let mut tx = dongle.can(side).tx().await.unwrap();
    for frame in frames {
        tx.send(frame_text::parse(frame).unwrap()).await.unwrap();
    }
    tx.flush_within(LIMIT).await.unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn frames_go_both_ways_on_both_ports() {
    for (side, path) in [(Side::Plug, "can/plug"), (Side::Header, "can/header")] {
        let (_mock, dongle) = ready(path, side).await;
        let can = dongle.can(side);
        let set = can
            .configure(Setup::fd(500_000, 2_000_000).to_config())
            .await
            .unwrap();
        let data = Rate::of(&set.fd.unwrap().data).unwrap();
        assert_eq!((data.bit_rate, data.sample_point), (2_000_000, 800));
        let mut rx = can.rx().await.unwrap();
        // the node answers with the same data on the next ID
        assert!(
            send(
                &dongle,
                side,
                &["123#0102", "1F334455#AA", "200##1DEADBEEF"]
            )
            .await
        );
        assert_eq!(next_frame(&mut rx).await, "124#0102");
        assert_eq!(next_frame(&mut rx).await, "1F334456#AA");
        assert_eq!(next_frame(&mut rx).await, "201##1DEADBEEF");
        assert_eq!(can.status().await.unwrap().state, ErrorState::Active);
        can.disable().await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn nobody_acknowledges() {
    let (mock, dongle) = ready("can/no-ack", Side::Plug).await;
    mock.with(|s| s.can[0].node.connected = false).await;
    let can = dongle.can(Side::Plug);
    can.configure(Setup::classic(500_000).to_config())
        .await
        .unwrap();
    assert!(!send(&dongle, Side::Plug, &["123#01"]).await);
    let status = can.status().await.unwrap();
    assert_eq!(status.state, ErrorState::Passive);
    assert_eq!(status.last_error, Some(ProtocolError::Ack));
    assert_eq!(can.tx_abort().await.unwrap(), 1);

    // one try only: done, and lost
    let one_shot = Setup {
        one_shot: true,
        ..Setup::classic(500_000)
    };
    can.configure(one_shot.to_config()).await.unwrap();
    let mut tx = can.tx().await.unwrap();
    let classic = || frame_text::parse("123#01").unwrap();
    tx.send(classic()).await.unwrap();
    assert!(tx.flush_within(LIMIT).await.unwrap());
    assert_eq!(tx.sent().failed, 1);

    // the port is not set up for CAN FD, and then only listens
    tx.send(frame_text::parse("123##0").unwrap()).await.unwrap();
    can.set_mode(Mode::ListenOnly).await.unwrap();
    tx.send(classic()).await.unwrap();
    assert!(tx.flush_within(LIMIT).await.unwrap());
    assert_eq!(tx.sent().rejected, 2);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn bus_off_and_back() {
    let (mock, dongle) = ready("can/bus-off", Side::Header).await;
    let can = dongle.can(Side::Header);
    let manual = Setup {
        recovery: None,
        ..Setup::classic(1_000_000)
    };
    can.configure(manual.to_config()).await.unwrap();
    let e = can.recover().await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::WrongState);
    mock.with(|s| s.can[1].go_bus_off(0)).await;
    assert_eq!(can.status().await.unwrap().state, ErrorState::BusOff);
    can.recover().await.unwrap();
    assert_eq!(can.status().await.unwrap().state, ErrorState::Active);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn lost_frames_are_counted_where_they_are_missing() {
    let (mock, dongle) = ready("can/lost", Side::Plug).await;
    let can = dongle.can(Side::Plug);
    can.configure(Setup::classic(500_000).to_config())
        .await
        .unwrap();
    let mut rx = can.rx().await.unwrap();
    assert!(send(&dongle, Side::Plug, &["100#"]).await);
    assert_eq!(next_frame(&mut rx).await, "101#");
    mock.with(|s| s.can[0].lose(7)).await;
    assert!(send(&dongle, Side::Plug, &["110#"]).await);
    assert_eq!(next_frame(&mut rx).await, "lost 7");
    assert_eq!(next_frame(&mut rx).await, "111#");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn filters_choose_the_frames() {
    let (_mock, dongle) = ready("can/filters", Side::Plug).await;
    let can = dongle.can(Side::Plug);
    let filters = vec![
        parse_filter("101").unwrap(),
        parse_filter("200-20F").unwrap(),
    ];
    can.set_filters(filter_config(filters).unwrap())
        .await
        .unwrap();
    can.configure(Setup::classic(500_000).to_config())
        .await
        .unwrap();
    let mut rx = can.rx().await.unwrap();
    assert!(send(&dongle, Side::Plug, &["100#", "110#", "204#", "00000100#"]).await);
    assert_eq!(next_frame(&mut rx).await, "101#");
    assert_eq!(next_frame(&mut rx).await, "205#");
    can.set_filters(filter_config(vec![]).unwrap())
        .await
        .unwrap();
    assert!(send(&dongle, Side::Plug, &["110#"]).await);
    assert_eq!(next_frame(&mut rx).await, "111#");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_target_without_power_is_not_driven() {
    let (_mock, dongle) = ready("can/no-power", Side::Plug).await;
    let can = dongle.can(Side::Plug);
    let normal = Setup::classic(500_000).to_config();
    can.configure(normal.clone()).await.unwrap();
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOff)
        .await
        .unwrap();
    let state = can.state().await.unwrap();
    assert_eq!(state.config.mode, Mode::ListenOnly);
    assert!(state.silenced.unwrap().to_string().contains("plug VBUS"));
    can.disable().await.unwrap();
    let e = can.configure(normal).await.unwrap_err();
    assert_eq!(device_kind(e), DeviceErrorKind::NoPower);
    // listening drives nothing
    let quiet = Setup {
        mode: Mode::ListenOnly,
        ..Setup::classic(500_000)
    };
    can.configure(quiet.to_config()).await.unwrap();
    assert!(can.state().await.unwrap().silenced.is_none());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn refusals_say_why() {
    let (_mock, dongle) = ready("can/refusals", Side::Plug).await;
    let asked = |side: Side, setup: Setup| {
        let can = dongle.can(side);
        async move {
            can.configure(setup.to_config())
                .await
                .unwrap_err()
                .to_string()
        }
    };
    let tight = asked(Side::Plug, Setup::fd(500_000, 8_000_000)).await;
    assert!(
        tight.contains("a data sample point of 60 % fits"),
        "{tight}"
    );
    let fast = asked(Side::Header, Setup::fd(1_000_000, 4_000_000)).await;
    assert!(fast.contains("3 Mbit/s"), "{fast}");
    let odd = asked(Side::Plug, Setup::classic(333_333)).await;
    assert!(odd.contains("40 MHz"), "{odd}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_port_holds_its_pins() {
    let (_mock, dongle) = ready("can/pins", Side::Plug).await;
    let config = Setup::classic(500_000).to_config();
    dongle
        .can(Side::Plug)
        .configure(config.clone())
        .await
        .unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Can);
    let e = dongle
        .uart(Side::Plug)
        .open(plug_line(true))
        .await
        .err()
        .unwrap();
    assert!(e.to_string().contains("the plug CAN"), "{e}");
    assert_eq!(device_kind(e), DeviceErrorKind::InUse);
    dongle.can(Side::Plug).disable().await.unwrap();
    assert_eq!(dongle.sbu().function().await.unwrap(), SbuFunction::Off);
}

/// The standard firmware has no CAN (API-85): the error names it and the command that switches.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_standard_firmware_names_the_switch_to_lab() {
    let mock = MockDevice::start("core/can_standard");
    let dongle = mock.open().await.unwrap();
    let variant = dongle.device().firmware_variant().await.unwrap();
    assert_eq!(variant, Some(FirmwareVariant::Standard));
    let changes = CanObserve::default().status(on_change(Duration::ZERO));
    let e = dongle.can(Side::Plug).observe(changes).await.err().unwrap();
    assert!(
        e.to_string().contains("the standard firmware has no CAN"),
        "{e}"
    );
    let e = dongle.can(Side::Plug).status().await.unwrap_err();
    let text = e.to_string();
    assert!(
        text.contains("the standard firmware has no CAN; `pw fw update --variant lab` switches"),
        "{text}"
    );
    assert_eq!(text.lines().count(), 1, "{text}");
}

/// Longer than the pause between two updates of a port's state.
const PAUSE: Duration = Duration::from_millis(150);

/// An observer of `side`, past its first value.
async fn observed(mock: &MockDevice, dongle: &Dongle, side: Side) -> Observer<CanUpdate> {
    let changes = CanObserve::default().status(on_change(Duration::ZERO));
    let mut seen = dongle.can(side).observe(changes).await.unwrap();
    assert_eq!(next_state(mock, &mut seen).await, ErrorState::Stopped);
    seen
}

/// The state in the next update: one that is here, or the clock moves on until one comes.
async fn next_state(mock: &MockDevice, seen: &mut Observer<CanUpdate>) -> ErrorState {
    mock.play(PAUSE).await;
    loop {
        let event = tokio::time::timeout(Duration::from_secs(5), seen.recv_event()).await;
        if let ObserveEvent::Update(update) = event.expect("an update").unwrap() {
            return update.value.status.unwrap().state;
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_sees_the_error_states() {
    let (mock, dongle) = ready("can/observe-errors", Side::Header).await;
    let can = dongle.can(Side::Header);
    let mut seen = observed(&mock, &dongle, Side::Header).await;
    let manual = Setup {
        recovery: None,
        ..Setup::classic(500_000)
    };
    can.configure(manual.to_config()).await.unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
    // frames that go through are no change
    assert!(send(&dongle, Side::Header, &["123#01", "124#02"]).await);
    assert!(!mock.play(PAUSE).await, "nothing changed");
    // nobody acknowledges
    mock.with(|s| s.can[1].node.connected = false).await;
    assert!(!send(&dongle, Side::Header, &["123#01"]).await);
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Passive);
    can.tx_abort().await.unwrap();
    mock.with(|s| s.can[1].go_bus_off(0)).await;
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::BusOff);
    can.recover().await.unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
}

/// A bus-off that ends by itself reaches an observer without any request.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_sees_the_recovery() {
    let (mock, dongle) = ready("can/observe-recovery", Side::Header).await;
    let mut seen = observed(&mock, &dongle, Side::Header).await;
    let slow = Setup {
        recovery: Some(Duration::from_millis(500)),
        ..Setup::classic(500_000)
    };
    let can = dongle.can(Side::Header);
    can.configure(slow.to_config()).await.unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
    // off the bus since the clock's zero: the updates before took 300 ms of it
    mock.with(|s| s.can[1].go_bus_off(0)).await;

    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::BusOff);
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_sees_the_configuration() {
    let (mock, dongle) = ready("can/observe-config", Side::Plug).await;
    let can = dongle.can(Side::Plug);
    let mut seen = observed(&mock, &dongle, Side::Plug).await;
    let classic = Setup::classic(500_000).to_config();
    can.configure(classic.clone()).await.unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
    // the same again is no change
    can.configure(classic).await.unwrap();
    assert!(!mock.play(PAUSE).await, "nothing changed");
    // another bit rate, another mode: the state is the same, the port is not
    can.configure(Setup::classic(250_000).to_config())
        .await
        .unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
    can.set_mode(Mode::ListenOnly).await.unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
    can.disable().await.unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Stopped);
}

/// A read of a silenced port gives the reason; its observers get an update when it starts and when it ends.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_observer_sees_that_the_port_is_silenced() {
    let (mock, dongle) = ready("can/observe-silenced", Side::Plug).await;
    let can = dongle.can(Side::Plug);
    let mut seen = observed(&mock, &dongle, Side::Plug).await;
    can.configure(Setup::classic(500_000).to_config())
        .await
        .unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
    dongle
        .plug()
        .set_vbus_mode(VbusMode::ForceOff)
        .await
        .unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
    let state = can.state().await.unwrap();
    assert_eq!(state.config.mode, Mode::ListenOnly);
    assert_eq!(
        device_kind(state.silenced.unwrap()),
        DeviceErrorKind::NoPower
    );
    let on = VbusMode::ForceOn {
        max_voltage: mv(5_500),
    };
    dongle.plug().set_vbus_mode(on).await.unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
    assert!(can.state().await.unwrap().silenced.is_none());
}

/// The state goes back and forth every 10 ms for a second: ten updates or so, and the last one has the last state.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_flapping_state_is_limited() {
    const FLAPS: u32 = 100;
    let (mock, dongle) = ready("can/observe-flapping", Side::Header).await;
    let can = dongle.can(Side::Header);
    let manual = Setup {
        recovery: None,
        ..Setup::classic(500_000)
    };
    let mut seen = observed(&mock, &dongle, Side::Header).await;
    can.configure(manual.to_config()).await.unwrap();
    assert_eq!(next_state(&mock, &mut seen).await, ErrorState::Active);
    let mut updates = 0;
    for flap in 0..FLAPS {
        if flap % 2 == 0 {
            mock.with(|s| s.can[1].go_bus_off(0)).await;
        } else {
            can.recover().await.unwrap();
        }
        updates += u32::from(mock.play(Duration::from_millis(10)).await);
    }
    assert!((2..=11).contains(&updates), "{updates} updates");
    mock.with(|s| s.can[1].go_bus_off(0)).await;
    updates += u32::from(mock.play(PAUSE).await);
    let mut last = None;
    for _ in 0..updates {
        let ObserveEvent::Update(update) = seen.recv_event().await.unwrap() else {
            panic!("only updates");
        };
        last = update.value.status;
    }
    assert_eq!(last.unwrap().state, ErrorState::BusOff);
}
