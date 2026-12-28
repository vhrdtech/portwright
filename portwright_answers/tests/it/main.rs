//! The ready bytes are those the ordinary encoder makes of the same values, so hosts see no difference (FW-136).

use portwright_board::gpio::{self, Bank};
use portwright_board::{adc, can, clock};
use wire_weaver::Encoded;
use wire_weaver::shrink_wrap::SerializeShrinkWrap;

/// `answer` is `value` as a handler that returns the value itself puts it on the wire.
#[track_caller]
fn assert_same<T: SerializeShrinkWrap>(answer: Encoded<T>, value: &T) {
    let mut buf = [0; 1024];
    let bytes = value.to_ww_bytes(&mut buf).expect("the answer fits");
    assert_eq!(answer.as_bytes(), bytes);
}

#[test]
fn adc_capabilities_are_the_same_bytes() {
    assert_same(portwright_answers::ADC, &adc::capabilities(false));
    assert_same(portwright_answers::ADC_CALIBRATED, &adc::capabilities(true));
    // the two differ, so a board with a calibration can't answer as one without
    assert_ne!(
        portwright_answers::ADC.as_bytes(),
        portwright_answers::ADC_CALIBRATED.as_bytes()
    );
}

#[test]
fn can_capabilities_are_the_same_bytes() {
    let (rx, tx) = (
        portwright_answers::CAN_RX_FRAMES,
        portwright_answers::CAN_TX_FRAMES,
    );
    assert_same(portwright_answers::CAN, &can::capabilities(rx, tx));
}

#[test]
fn clock_info_is_the_same_bytes() {
    assert_same(portwright_answers::CLOCK, &clock::info());
}

#[test]
fn pin_capabilities_are_the_same_bytes() {
    let banks: [(Bank, &[Encoded<_>]); 2] = [
        (Bank::Plug, &portwright_answers::PLUG_PINS),
        (Bank::Header, &portwright_answers::HEADER_PINS),
    ];
    for (bank, answers) in banks {
        assert_eq!(answers.len(), bank.pins().len(), "{bank:?}");
        for (answer, pin) in answers.iter().zip(bank.pins()) {
            assert_same(*answer, &gpio::capabilities(pin));
        }
    }
}
