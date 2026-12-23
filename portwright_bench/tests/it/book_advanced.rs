//! The `pw` transcripts of the book's Advanced part: the PD source and the trip limits, on the mock phone and the
//! booting board. Named `book_output_*` like those in `book.rs`, so `just book-outputs` writes them.

use std::time::Duration;

use portwright_bench::{Bench, Scene};

use super::book::check_session;

#[test]
fn book_output_pd_source() {
    check_session(
        Scene::Phone,
        &[],
        &[
            (
                "advanced/pd_source/start.txt",
                &["pw pd status", "pw pd source on", "pw pd status"],
            ),
            (
                "advanced/pd_source/vbus.txt",
                &["pw power status", "pw power on"],
            ),
            (
                "advanced/pd_source/log.txt",
                &["pw pd log --restart --for 1"],
            ),
            (
                "advanced/pd_source/current.txt",
                &["pw pd source on --current 3", "pw pd status"],
            ),
            (
                "advanced/pd_source/off.txt",
                &["pw pd source off", "pw power on"],
            ),
        ],
    );
}

#[test]
fn book_output_pd_charger() {
    check_session(
        Scene::Charger,
        &[],
        &[
            ("advanced/pd_charger/caps.txt", &["pw pd caps"]),
            (
                "advanced/pd_charger/refused.txt",
                &["pw power on", "pw pd caps"],
            ),
        ],
    );
}

#[test]
fn book_output_pd_limits_inrush() {
    check_session(
        Scene::BootingBoard,
        &[],
        &[
            (
                "advanced/pd_limits/inrush_trip.txt",
                &["pw power on --trip 0.3A", "pw power status"],
            ),
            (
                "advanced/pd_limits/inrush_delay.txt",
                &[
                    "pw power on --trip 0.3A --trip-delay 50ms",
                    "pw power status",
                ],
            ),
            (
                "advanced/pd_limits/inrush_ok.txt",
                &[
                    "pw power on --trip 1A",
                    "pw power watch --interval 200ms --count 3",
                    "pw power totals",
                ],
            ),
        ],
    );
}

/// The booting board running at 5 V while the computer's VBUS goes to 9 V and then to 15 V, as a charger on the
/// computer side would raise it.
fn charger_session() -> Vec<String> {
    let bench = Bench::new(Scene::BootingBoard);
    bench.run("pw power on");
    bench.wait(Duration::from_secs(2));
    bench.set_host_vbus(9.0);
    let nine = bench.transcript(&[
        "pw power status",
        "pw power status --format json",
        "pw power on",
    ]);
    let allowed = bench.transcript(&[
        "pw power on --allow-voltage 12V --trip 1A",
        "pw power status",
    ]);
    bench.set_host_vbus(15.0);
    let fifteen = bench.transcript(&["pw power status"]);
    vec![nine, allowed, fifteen]
}

#[test]
fn book_output_pd_limits_charger() {
    let session = charger_session();
    assert_eq!(session, charger_session(), "two benches print the same");
    for (name, transcript) in [
        "advanced/pd_limits/over_voltage.txt",
        "advanced/pd_limits/allow_voltage.txt",
        "advanced/pd_limits/over_voltage_15v.txt",
    ]
    .iter()
    .zip(&session)
    {
        book_outputs::check(name, transcript);
    }
}

#[path = "../../../portwright-core/examples/trip_finder.rs"]
#[expect(
    dead_code,
    reason = "the example's main opens a real dongle; the test calls find_trip on the mock"
)]
mod trip_finder;

/// What `cargo run --example trip_finder` prints with the booting board on the plug.
fn trip_finder_output() -> String {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a thread can build a tokio runtime");
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // --8<-- [start:mock]
    use portwright_core::mock::MockDeviceExt as _;
    let mock = portwright_core::mock::MockDevice::start_scene(
        &format!("book/rust/{n}"),
        Scene::BootingBoard,
    );
    let found = runtime.block_on(async {
        let dongle = mock.open().await.expect("open the mock");
        let found = trip_finder::find_trip(&dongle).await.expect("find_trip");
        dongle.close().await.expect("close the mock");
        found
    });
    // --8<-- [end:mock]
    format!("$ cargo run --example trip_finder\n{found}")
}

#[test]
fn book_output_rust_trip_finder() {
    let output = trip_finder_output();
    assert_eq!(output, trip_finder_output(), "two mocks print the same");
    book_outputs::check("advanced/rust_library/trip_finder.txt", &output);
}

/// The logs and current page: a trace of the sensor node from its boot, then the current of each of its log lines.
#[test]
fn book_output_logs_and_current() {
    check_session(
        Scene::SensorNode,
        &[],
        &[
            (
                "advanced/logs_and_current/record.txt",
                &[
                    "pw vio set 3.3",
                    "pw power on",
                    "pw trace record --power-cycle --for 4s --out node.jsonl",
                ],
            ),
            (
                "advanced/logs_and_current/view.txt",
                &["pw trace view node.jsonl"],
            ),
            (
                "advanced/logs_and_current/html.txt",
                &["pw trace view node.jsonl --html node.html"],
            ),
        ],
    );
}
