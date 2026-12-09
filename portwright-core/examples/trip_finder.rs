//! Finds a trip current that lets a board start: tries each limit, watches the meter for half a second, and reads
//! whether the power guard cut the board. Then reads the inrush peak from the totals. The Rust form of
//! `portwright-py/examples/trip_finder.py`, shown on the book's page "The Rust library";
//! `portwright_bench/tests/it/book_advanced.rs` runs it against the mock.
//!
//! ```sh
//! cargo run -p portwright-core --example trip_finder            # the only dongle
//! cargo run -p portwright-core --example trip_finder -- bench-1 # a dongle by label
//! ```

// --8<-- [start:run]
use std::fmt;
use std::time::Duration;

use portwright_core::api::{GuardTrip, MeterReading, VbusMode, VbusState};
use portwright_core::client::observe::{BatchedOwned, ObserveEvent, PowerMeterObserve, periodic};
use portwright_core::{Dongle, vbus};

/// The trip currents to try, in A, lowest first.
const TRIPS_A: [f64; 3] = [0.3, 0.5, 1.0];

/// What the search found: each trip current tried with the state it left VBUS in, and the inrush peak.
pub struct Found {
    pub tried: Vec<(f64, VbusState)>,
    pub peak_a: f64,
}

pub async fn find_trip(dongle: &Dongle) -> anyhow::Result<Found> {
    let (plug, meter) = (dongle.plug(), dongle.meter());
    meter.reset_totals().await?;
    let mut tried = Vec::new();
    for trip_a in TRIPS_A {
        plug.set_vbus_mode(vbus::auto(vbus::DEFAULT_MAX_VOLTAGE_V, trip_a))
            .await?;
        readings(dongle, 5, Duration::from_millis(100)).await?;
        let state = plug.vbus().await?;
        let runs = state == VbusState::On;
        tried.push((trip_a, state));
        if runs {
            break;
        }
    }
    let peak_a = meter.totals().await?.peak_current.to_f64();
    plug.set_vbus_mode(VbusMode::ForceOff).await?;
    Ok(Found { tried, peak_a })
}

/// `count` meter readings, one every `interval`.
async fn readings(
    dongle: &Dongle,
    count: usize,
    interval: Duration,
) -> anyhow::Result<Vec<MeterReading>> {
    let watch = PowerMeterObserve::default().reading(periodic(interval));
    let mut observer = dongle.meter().observe(watch).await?;
    let mut readings = Vec::with_capacity(count);
    while readings.len() < count {
        match observer.recv_event().await? {
            ObserveEvent::Update(u) => {
                if let Some(BatchedOwned::One(r)) = u.value.reading {
                    readings.push(r);
                }
            }
            ObserveEvent::Ended => break,
            _ => {}
        }
    }
    Ok(readings)
}

impl fmt::Display for Found {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (trip_a, state) in &self.tried {
            match state {
                VbusState::Tripped(GuardTrip::OverCurrent) => {
                    writeln!(f, "trip {trip_a:.1} A: cut, over-current")?
                }
                VbusState::On => writeln!(f, "trip {trip_a:.1} A: runs")?,
                other => writeln!(f, "trip {trip_a:.1} A: {other:?}")?,
            }
        }
        writeln!(f, "inrush peak {:.2} A", self.peak_a)
    }
}
// --8<-- [end:run]

// --8<-- [start:main]
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let selector = std::env::args().nth(1).map(|s| s.parse()).transpose()?;
    let dongle = Dongle::open(selector.as_ref()).await?;
    let found = find_trip(&dongle).await;
    dongle.close().await?;
    print!("{}", found?);
    Ok(())
}
// --8<-- [end:main]
