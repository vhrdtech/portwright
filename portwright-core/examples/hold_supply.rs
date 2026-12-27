//! Supplies the device on the plug for as long as this program runs: it holds the plug, so the dongle switches VBUS off
//! by itself when the program is gone. Kill it to see that. Needs the lab firmware. Shown on the book's page "When a
//! program is gone"; `portwright-core/tests/mock/holds.rs` runs it against the mock.
//!
//! ```sh
//! cargo run -p portwright-core --example hold_supply            # the only dongle
//! cargo run -p portwright-core --example hold_supply -- bench-1 # a dongle by label
//! ```

// --8<-- [start:run]
use portwright_core::hold::HoldEnd;
use portwright_core::{Dongle, vbus};

/// Supplies the device while it takes `rounds` readings, and returns the highest current in A.
pub async fn supply(dongle: &Dongle, rounds: usize) -> anyhow::Result<f64> {
    let plug = dongle.plug();
    let hold = dongle.client().plug().hold("burn-in").take().await?;
    plug.set_vbus_mode(vbus::auto(vbus::DEFAULT_MAX_VOLTAGE_V, 1.0))
        .await?;
    let mut highest_a = 0.0_f64;
    for _ in 0..rounds {
        let reading = dongle.meter().reading().await?;
        highest_a = highest_a.max(reading.current.to_f64());
        hold.alive().await?;
        tokio::time::sleep(hold.feed_every()).await;
    }
    hold.end(HoldEnd::Closed).send().await?;
    Ok(highest_a)
}
// --8<-- [end:run]

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let selector = std::env::args().nth(1).map(|s| s.parse()).transpose()?;
    let dongle = Dongle::open(selector.as_ref()).await?;
    let highest_a = supply(&dongle, 20).await?;
    println!("highest current: {highest_a:.3} A");
    dongle.close().await?;
    Ok(())
}
