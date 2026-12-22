//! Push button and slide switch sharing one ADC input (PA7, [`adc::Readings::button_switch_mv`]): feeds the readings to
//! [`portwright_board::button`], which has the levels and the debounce, and logs the edges.

use cnt::cnt;
use defmt::info;
use embassy_time::{Duration, Instant, Ticker};
use portwright_board::button::{ButtonEvent, Decoder, Reading};

use crate::adc;

/// Shorter than an ADC update (~15 ms), so none is missed.
const POLL_PERIOD: Duration = Duration::from_millis(10);

#[embassy_executor::task]
pub async fn button_task() {
    let mut ticker = Ticker::every(POLL_PERIOD);
    let mut decoder = Decoder::new();
    loop {
        ticker.next().await;
        let reading = adc::latest().map(|r| Reading {
            pin_mv: r.button_switch_mv,
            vdda_mv: r.vdda_mv,
            t_ms: r.t_ms,
        });
        #[cfg(feature = "debug-button")]
        let before = decoder.state();
        let events = decoder.on_reading(reading, Instant::now().as_millis() as u32);
        #[cfg(feature = "debug-button")]
        if decoder.state() != before {
            defmt::debug!(
                "inputs {} ({} mV, VDDA {} mV)",
                decoder.state(),
                reading.map(|r| r.pin_mv),
                reading.map(|r| r.vdda_mv)
            );
        }
        if let Some(switch) = events.switch {
            info!("switch {}", switch);
        }
        match events.button {
            Some(ButtonEvent::Pressed) => info!("button pressed"),
            Some(ButtonEvent::Released { held_ms: Some(ms) }) => {
                info!("button released after {} ms", ms);
                cnt!(button_press: u32);
            }
            Some(ButtonEvent::Released { held_ms: None }) => {
                info!("button released, held since boot")
            }
            None => {}
        }
    }
}
