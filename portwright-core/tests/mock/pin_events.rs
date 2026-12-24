//! The edges on GPIO pins (API-15): each with its device time, a lower bound for those that did not fit, and the end
//! of the events when the pin leaves its bank. The refusals are tested through `pw` in `portwright_bench`: strict error
//! lists, on in this binary, know only one of them (API-86).

use std::time::Duration;

use portwright_core::Dongle;
use portwright_core::api::HeaderFunction;
use portwright_core::levels::Side;
use portwright_core::mock::{Bank, MockDevice, MockState};
use portwright_core::pin_watch::{Edges, PinAt, PinChange, PinEvent, PinWatch};
use portwright_core::ww_gpio::{Level, Mode, Pull};

use super::{start, start_at};

const H0: PinAt = (Side::Header, 0);
const H1: PinAt = (Side::Header, 1);
const H3: PinAt = (Side::Header, 3);
const SBU1: PinAt = (Side::Plug, 0);

async fn next(watch: &mut PinWatch) -> PinEvent {
    tokio::time::timeout(Duration::from_secs(10), watch.recv_event())
        .await
        .expect("an event is on its way")
        .expect("the link is up")
}

/// The next edge: its pin, its direction, and its time in µs.
async fn next_edge(watch: &mut PinWatch) -> (PinAt, bool, u64) {
    match next(watch).await {
        PinEvent {
            pin,
            change: PinChange::Edge { is_rising, t_s },
        } => {
            let us = t_s.expect("the dongle stamps its edges") * 1e6;
            (pin, is_rising, us.round() as u64)
        }
        other => panic!("not an edge: {other:?}"),
    }
}

async fn make_input(dongle: &Dongle, (side, pin): PinAt) {
    dongle
        .gpio(side)
        .set_mode(pin, Mode::Input, None)
        .await
        .unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_edge_comes_with_its_time() {
    let (mock, dongle) = start("core/pin-events").await;
    make_input(&dongle, H0).await;
    // before the open: not for this host
    mock.with(|s| s.drive_pin(Bank::Header, 0, true)).await;
    let mut watch = dongle.watch_pins(&[H0, H0], Edges::Both).await.unwrap();
    mock.with(|s| s.play_pin(Bank::Header, 0, false, &[1_000, 1_007, 250_000]))
        .await;
    let (pin, is_rising, start_us) = next_edge(&mut watch).await;
    assert_eq!((pin, is_rising), (H0, false));
    assert_eq!(next_edge(&mut watch).await, (H0, true, start_us + 7));
    assert_eq!(next_edge(&mut watch).await, (H0, false, start_us + 249_000));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn only_the_edges_asked_for() {
    let (mock, dongle) = start("core/pin-events-one-way").await;
    make_input(&dongle, H0).await;
    make_input(&dongle, H3).await;
    let mut rising = dongle.watch_pins(&[H0], Edges::Rising).await.unwrap();
    let mut falling = dongle.watch_pins(&[H3], Edges::Falling).await.unwrap();
    mock.with(|s| {
        for is_high in [true, false, true, false] {
            s.drive_pin(Bank::Header, 0, is_high);
            s.drive_pin(Bank::Header, 3, is_high);
        }
    })
    .await;
    for _ in 0..2 {
        assert!(next_edge(&mut rising).await.1, "rising only");
        assert!(!next_edge(&mut falling).await.1, "falling only");
    }
}

/// A jumper from H0 to H3: the output reports its own edges, the input the same ones, in the order of their times.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_jumper_carries_the_edges_of_an_output() {
    let (mock, dongle) = start("core/pin-events-jumper").await;
    let header = dongle.gpio(Side::Header);
    mock.with(|s| s.jumper_header_pins(0, 3)).await;
    header
        .set_mode(0, Mode::PushPullOutput, Some(Level::Low))
        .await
        .unwrap();
    make_input(&dongle, H3).await;
    let mut watch = dongle.watch_pins(&[H3, H0], Edges::Both).await.unwrap();
    for is_high in [true, false, true] {
        header.toggle(0).await.unwrap();
        let mut both = [next_edge(&mut watch).await, next_edge(&mut watch).await];
        both.sort_by_key(|(pin, ..)| pin.1);
        assert_eq!((both[0].0, both[0].1), (H0, is_high));
        assert_eq!((both[1].0, both[1].1), (H3, is_high));
    }
}

/// The firmware keeps 32 edges of a pin for a busy link. What came after is lost, and the count is a lower bound.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn edges_that_do_not_fit_are_a_loss() {
    let (mock, dongle) = start("core/pin-events-loss").await;
    make_input(&dongle, H0).await;
    let mut watch = dongle.watch_pins(&[H0], Edges::Both).await.unwrap();
    mock.with(|s| {
        for n in 0..100 {
            s.drive_pin(Bank::Header, 0, n % 2 == 0);
        }
    })
    .await;
    for n in 0..32 {
        assert_eq!(next_edge(&mut watch).await.1, n % 2 == 0, "edge {n}");
    }
    // the line is open again a moment later
    mock.with(|s| s.play_pin(Bank::Header, 0, true, &[50_000]))
        .await;
    let PinChange::Lost(lost) = next(&mut watch).await.change else {
        panic!("a loss comes before the next edge");
    };
    assert!((1..=68).contains(&lost), "68 were lost, not {lost}");
    assert!(next_edge(&mut watch).await.1, "the pin is watched again");
}

/// Edges from before the end arrive before it, and the pin can be watched again.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_pin_that_leaves_the_bank_ends_its_events() {
    let (mock, dongle) = start("core/pin-events-end").await;
    let header = dongle.gpio(Side::Header);
    for end in ["analog", "release_io"] {
        make_input(&dongle, H1).await;
        let mut watch = dongle.watch_pins(&[H1], Edges::Both).await.unwrap();
        mock.with(|s| s.drive_pin(Bank::Header, 1, true)).await;
        if end == "analog" {
            header.set_mode(1, Mode::Analog, None).await.unwrap();
        } else {
            dongle.header().release_io().await.unwrap();
        }
        assert!(next_edge(&mut watch).await.1, "{end}: the edge before it");
        assert_eq!(next(&mut watch).await.change, PinChange::Ended, "{end}");
        watch.recv_event().await.unwrap_err();
        let function = dongle.header().io_function().await.unwrap();
        assert_eq!(function, HeaderFunction::Uart, "{end}");
    }
}

/// Closing a watch frees the pin for the next one.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_dropped_watch_frees_its_pin() {
    let (mock, dongle) = start("core/pin-events-again").await;
    make_input(&dongle, H0).await;
    for is_high in [true, false] {
        let mut watch = dongle.watch_pins(&[H0], Edges::Both).await.unwrap();
        mock.with(move |s| s.drive_pin(Bank::Header, 0, is_high))
            .await;
        assert_eq!(next_edge(&mut watch).await.1, is_high);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn plug_pins_need_vio_all_the_time() {
    let (mock, dongle) = start("core/pin-events-plug").await;
    dongle.vio().set_volts(3.3).await.unwrap();
    make_input(&dongle, SBU1).await;
    let mut watch = dongle.watch_pins(&[SBU1], Edges::Both).await.unwrap();
    mock.with(|s: &mut MockState| s.drive_pin(Bank::Plug, 0, true))
        .await;
    assert_eq!(next_edge(&mut watch).await.0, SBU1);
    dongle.sbu().release().await.unwrap();
    assert_eq!(next(&mut watch).await.change, PinChange::Ended);
}

/// A pull-up holds the pin until something drives it, and a mode change that moves the level is an edge.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_change_of_the_pull_is_an_edge() {
    let (_mock, dongle) = start("core/pin-events-pull").await;
    make_input(&dongle, H0).await;
    let mut watch = dongle.watch_pins(&[H0], Edges::Both).await.unwrap();
    let header = dongle.gpio(Side::Header);
    header.set_pull(0, Pull::Up).await.unwrap();
    assert!(next_edge(&mut watch).await.1);
    header.set_pull(0, Pull::Down).await.unwrap();
    assert!(!next_edge(&mut watch).await.1);
}

/// One turn of the 32-bit µs the dongle stamps its edges with.
const WRAP_US: u64 = 1 << 32;

/// A mock that has run for `uptime_us`, with H0 and H1 as inputs.
async fn start_after(path: &str, uptime_us: u64) -> (MockDevice, Dongle) {
    let mut state = MockState::default();
    state.set_uptime(Duration::from_micros(uptime_us));
    let (mock, dongle) = start_at(path, state).await;
    make_input(&dongle, H0).await;
    make_input(&dongle, H1).await;
    (mock, dongle)
}

/// The low 32 bits, as the firmware answers (FW-124).
async fn now_us(dongle: &Dongle) -> u64 {
    (dongle.device().now().await.unwrap().to_f64() * 1e6).round() as u64
}

/// After three turns of the 32-bit clock the times go on from what `clock.now` answers: the turns before are not known
/// (FW-124).
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn times_go_on_from_the_clock_after_three_wraps() {
    let uptime_us = 3 * WRAP_US + 5_000_000;
    let (mock, dongle) = start_after("core/pin-events-old", uptime_us).await;
    let mut watch = dongle.watch_pins(&[H0], Edges::Both).await.unwrap();
    let before_us = now_us(&dongle).await;
    assert!((5_000_000..60_000_000).contains(&before_us), "{before_us}");
    mock.with(|s| s.play_pin(Bank::Header, 0, true, &[1_000, 251_000]))
        .await;
    let (_, _, first_us) = next_edge(&mut watch).await;
    let since_us = first_us.checked_sub(before_us).expect("after the open");
    assert!(since_us < 1_000_000, "{since_us} us late");
    assert_eq!(next_edge(&mut watch).await, (H0, false, first_us + 250_000));
}

/// The 32-bit time starts over during a watch of two pins, between edges and between the pins: the edges come in the
/// order they happened, their times count on.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn edges_of_two_pins_keep_their_order_across_a_wrap() {
    let start_us = WRAP_US - 1_000_000;
    let (mock, dongle) = start_after("core/pin-events-wrap", 2 * WRAP_US + start_us).await;
    let mut watch = dongle.watch_pins(&[H1, H0], Edges::Both).await.unwrap();
    mock.with(|s| {
        s.play_pin(Bank::Header, 0, true, &[500_000, 1_500_000]);
        s.play_pin(Bank::Header, 1, true, &[600_000, 1_400_000]);
    })
    .await;
    // all four are on the host before the first is taken
    mock.play(Duration::from_secs(2)).await;
    now_us(&dongle).await;
    let (pin, _, first_us) = next_edge(&mut watch).await;
    assert_eq!(pin, H0);
    assert!((start_us..WRAP_US).contains(&first_us), "{first_us}");
    assert_eq!(next_edge(&mut watch).await, (H1, true, first_us + 100_000));
    assert_eq!(next_edge(&mut watch).await, (H1, false, first_us + 900_000));
    assert_eq!(
        next_edge(&mut watch).await,
        (H0, false, first_us + 1_000_000)
    );
    assert!(first_us + 900_000 > WRAP_US, "a wrap is between them");
}
