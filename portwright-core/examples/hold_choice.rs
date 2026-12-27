//! Gives a program that holds the plug more time between its signs of life. Portwright keeps the choice in its flash.
//! Needs the lab firmware. Shown on the book's page "When a program is gone"; `portwright-core/tests/mock/hold_choices.rs`
//! runs it against the mock.
//!
//! ```sh
//! cargo run -p portwright-core --example hold_choice            # the only dongle
//! cargo run -p portwright-core --example hold_choice -- bench-1 # a dongle by label
//! ```

// --8<-- [start:run]
use portwright_core::Dongle;
use portwright_core::hold::{Millis, PLUG, WithoutHost, hold_time};

/// A program that holds the plug without asking for a time gets 10 s from now on.
pub async fn give_more_time(dongle: &Dongle) -> anyhow::Result<()> {
    let time = Some(hold_time(Millis::new(10_000)));
    let lifecycle = dongle.client().lifecycle();
    lifecycle
        .set_level(PLUG.to_vec(), time, WithoutHost::Stop)
        .call()
        .await?;
    Ok(())
}
// --8<-- [end:run]

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let selector = std::env::args().nth(1).map(|s| s.parse()).transpose()?;
    let dongle = Dongle::open(selector.as_ref()).await?;
    give_more_time(&dongle).await?;
    println!("the plug waits for 10 s");
    dongle.close().await?;
    Ok(())
}
