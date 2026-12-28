//! Encodes the answers of `src/lib.rs` from the values in `portwright_board`.

#[path = "src/can_queues.rs"]
mod can_queues;

use can_queues::{CAN_RX_FRAMES, CAN_TX_FRAMES};
use portwright_board::gpio::Bank;
use portwright_board::{adc, can, clock, gpio};
use wire_weaver_core::answers::AnswersError;
use wire_weaver_core::encode_answers;

fn main() -> Result<(), AnswersError> {
    println!("cargo::rerun-if-changed=src/can_queues.rs");
    encode_answers!("answers.rs";
        ADC: ww_adc::AdcCapabilities<'static> = adc::capabilities(false);
        ADC_CALIBRATED: ww_adc::AdcCapabilities<'static> = adc::capabilities(true);
        CAN: ww_can_bus::Capabilities<'static> = can::capabilities(CAN_RX_FRAMES, CAN_TX_FRAMES);
        CLOCK: ww_timebase::ClockInfo<'static> = clock::info();
        PLUG_PINS: [ww_gpio::PinCapabilities<'static>] = Bank::Plug.pins().iter().map(gpio::capabilities);
        HEADER_PINS: [ww_gpio::PinCapabilities<'static>] = Bank::Header.pins().iter().map(gpio::capabilities);
    )
}
