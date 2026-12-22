//! Push button and slide switch sharing one ADC input (PA7, [`adc::Readings::button_switch_mv`]): feeds the readings to
//! [`portwright_board::button`], which has the levels, the debounce and the counts, tells the API server what changed,
//! logs the edges and does what `inputs.button_action` says at a press ([`power::press`]).

use core::cell::RefCell;

use cnt::cnt;
use defmt::{info, warn};
use embassy_sync::blocking_mutex::Mutex;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_time::{Duration, Ticker};
use portwright_api::{ButtonState, SwitchPosition};
use portwright_board::button::{ButtonEvent, Edge, Inputs, Reading};
use portwright_board::shortcut::{Action, Refused};

use crate::{adc, power, target};

/// Shorter than an ADC update (~15 ms), so none is missed.
const POLL_PERIOD: Duration = Duration::from_millis(10);

/// The inputs, their counts and the edges not sent yet (API-13).
static INPUTS: Mutex<CriticalSectionRawMutex, RefCell<Inputs>> =
    Mutex::new(RefCell::new(Inputs::new()));

/// `inputs.button`, `None` while it is unknown.
pub fn button() -> Option<ButtonState> {
    INPUTS.lock(|i| i.borrow().button())
}

/// `inputs.switch`, `None` while it is unknown.
pub fn switch() -> Option<SwitchPosition> {
    INPUTS.lock(|i| i.borrow().switch())
}

/// The oldest edge not sent yet, with how many were dropped before it.
pub fn take_edge() -> Option<(Edge, u32)> {
    INPUTS.lock(|i| i.borrow_mut().take_edge())
}

/// `inputs.button_action`, `None` for `Off`.
pub fn action() -> Option<Action> {
    INPUTS.lock(|i| i.borrow().action())
}

/// Sets what a press does from now on.
pub fn set_action(action: Option<Action>) {
    INPUTS.lock(|i| i.borrow_mut().set_action(action));
}

/// Tells the computer what came of a press, and counts one that was refused.
pub fn acted(action: Action, result: Result<(), Refused>) {
    // what a press did is in the log of the power module already
    if let Err(e) = result {
        warn!("button action refused: {}", power::press_refused_name(e));
        cnt!(button_action_refused: u32);
    }
    let now_ms = target::now_ms();
    INPUTS.lock(|i| i.borrow_mut().acted(now_ms, action, result));
    // no observed property changes with it
    crate::ww::OBSERVE.wake();
}

fn press() {
    let Some(action) = action() else {
        return;
    };
    match power::press(action) {
        // the end of the cycle tells
        Ok(false) => {}
        done => acted(action, done.map(|_| ())),
    }
}

#[embassy_executor::task]
pub async fn button_task() {
    let mut ticker = Ticker::every(POLL_PERIOD);
    loop {
        ticker.next().await;
        let reading = adc::latest().map(|r| Reading {
            pin_mv: r.button_switch_mv,
            vdda_mv: r.vdda_mv,
            t_ms: r.t_ms,
        });
        let now_ms = target::now_ms();
        let update = INPUTS.lock(|i| i.borrow_mut().on_reading(reading, now_ms));
        // a mark also wakes the server, which sends the edges: none comes without a change
        if update.button {
            crate::ww::OBSERVE.mark_changed_inputs_button();
        }
        if update.switch {
            crate::ww::OBSERVE.mark_changed_inputs_switch();
        }
        #[cfg(feature = "debug-button")]
        if update.button || update.switch {
            defmt::debug!(
                "inputs {} ({} mV, VDDA {} mV)",
                INPUTS.lock(|i| i.borrow().state()),
                reading.map(|r| r.pin_mv),
                reading.map(|r| r.vdda_mv)
            );
        }
        if let Some(switch) = update.events.switch {
            info!("switch {}", switch);
        }
        match update.events.button {
            Some(ButtonEvent::Pressed) => {
                info!("button pressed");
                press();
            }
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
