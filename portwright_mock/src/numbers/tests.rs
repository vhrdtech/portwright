//! Raw requests to the mock's backend, with numbers of every type.

use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use portwright_api::{MeterDeadband, VbusMode};
use wire_weaver::prelude::*;
use wire_weaver::shrink_wrap::tail_bytes::TailBytesOwned;
use wire_weaver::shrink_wrap::{SerializeShrinkWrap, SerializeShrinkWrapOwned, UVlq32Backfill};
use wire_weaver::{CallContext, CriticalSectionRawMutex, EventBuffer, WireWeaverAsyncApiBackend};
use wire_weaver_client::ww_error::RawCommonErrorOwned;
use wire_weaver_client::ww_numeric::NumericValue;
use wire_weaver_client::ww_self::{ApiItemOwned, TypeLocationOwned, TypeOwned};
use ww_client_server::{
    ErrorKindOwned, EventKindOwned, EventOwned, MultiArgsOwned, MultiIndexOwned, PathKindOwned,
    RequestKindOwned, RequestOwned, ResourceIndex,
};
use ww_si::{Ampere, Baud, Prefix, Second, Volt, Watt};

use super::{FIRMWARE_NUMBERS, MODEL, as_firmware_reads};
use crate::{Backend, MAX_MESSAGE_LEN, MockServer, MockState, pace};

const SEQ: u32 = 5;

/// A number of each type the firmware lacks.
fn refused_numbers() -> Vec<NumericValue> {
    vec![
        NumericValue::Nibble(Nibble::new_masked(5)),
        NumericValue::UNib32(UNib32(50)),
        NumericValue::U64(50),
        NumericValue::F32(50.0),
        NumericValue::U128(50),
        NumericValue::I8(50),
        NumericValue::I16(50),
        NumericValue::I64(50),
        NumericValue::I128(50),
        NumericValue::F64(50.0),
        NumericValue::UVlq32(UVlq32(50)),
        NumericValue::UVlq64(UVlq64(50)),
        NumericValue::INib32(INib32(50)),
    ]
}

/// The same number in each type the firmware reads.
const ACCEPTED: [NumericValue; 4] = [
    NumericValue::U8(50),
    NumericValue::U16(50),
    NumericValue::U32(50),
    NumericValue::I32(50),
];

fn backend(state: MockState) -> Backend {
    Backend {
        server: MockServer::new(state),
        drop_requests: Arc::default(),
        sent: pace::SentCount::default(),
        sent_us: Arc::new(AtomicU64::new(0)),
    }
}

/// The path of `name` (`plug.vbus_mode`), index 0 in an array.
fn path(name: &str) -> Vec<ResourceIndex> {
    let mut level = &MODEL.root;
    let mut path = vec![];
    let mut names = name.split('.').peekable();
    while let Some(name) = names.next() {
        let is_named = |item: &&ApiItemOwned| item.ident == name;
        let item = level.items.iter().find(is_named).expect("in the API");
        path.push(ResourceIndex::new(item.id));
        if item.is_array() {
            path.push(ResourceIndex::new(UNib32(0)));
        }
        if names.peek().is_some() {
            level = item.get_as_level(&MODEL).expect("a trait");
        }
    }
    path
}

fn request(name: &str, kind: RequestKindOwned) -> Vec<u8> {
    let request = RequestOwned {
        seq: UVlq32Backfill(SEQ),
        priority: wire_weaver::Priority::NORMAL.to_wire(),
        context: None,
        path_kind: PathKindOwned::Absolute { path: path(name) },
        kind,
    };
    request.to_ww_bytes_owned().expect("serializes")
}

/// `value` as the payload of a request.
fn payload(value: &impl SerializeShrinkWrap) -> TailBytesOwned {
    let mut buf = [0u8; 256];
    let bytes = value.to_ww_bytes(&mut buf).expect("fits");
    TailBytesOwned(bytes.to_vec())
}

fn write(name: &str, value: &impl SerializeShrinkWrap) -> Vec<u8> {
    let data = payload(value);
    request(name, RequestKindOwned::Write { data })
}

async fn answer(backend: &mut Backend, request: &[u8]) -> Result<EventKindOwned, ErrorKindOwned> {
    let mut events = [0u8; MAX_MESSAGE_LEN];
    let events = EventBuffer::<CriticalSectionRawMutex>::new(&mut events);
    let mut scratch = [0u8; MAX_MESSAGE_LEN];
    let origin = CallContext::new(SEQ);
    let bytes = backend
        .process_bytes(&origin, &mut events.queue(), (), request, &mut scratch)
        .await
        .expect("answers");
    let event = EventOwned::from_ww_bytes_owned(bytes).expect("an event");
    assert_eq!(event.seq.0, SEQ, "the request's sequence number");
    event.result.map_err(|e| e.kind)
}

#[tokio::test]
async fn a_property_write_is_refused() {
    let mut backend = backend(MockState::default());
    let before = backend.server.state.meter_window;
    for value in refused_numbers() {
        let request = write("meter.window", &Second::new(Prefix::Milli, value));
        let r = answer(&mut backend, &request).await;
        assert!(
            matches!(r, Err(ErrorKindOwned::PropertyDesFailed)),
            "{value:?}: {r:?}"
        );
        assert_eq!(backend.server.state.meter_window, before, "{value:?}");
    }
}

#[tokio::test]
async fn numbers_the_firmware_has_are_taken() {
    for value in ACCEPTED {
        let mut backend = backend(MockState::default());
        let window = Second::new(Prefix::Milli, value);
        let request = write("meter.window", &window);
        assert!(matches!(
            as_firmware_reads(&request),
            std::borrow::Cow::Borrowed(_)
        ));
        let r = answer(&mut backend, &request).await;
        assert!(matches!(r, Ok(EventKindOwned::Written)), "{value:?}: {r:?}");
        assert_eq!(
            backend.server.state.meter_window.to_f64(),
            0.05,
            "{value:?}"
        );
    }
}

/// `plug.vbus_pulse(off, after)`: the second argument is an `Option`.
#[tokio::test]
async fn a_method_argument_is_refused() {
    let mut backend = backend(MockState::default());
    let good = Second::new(Prefix::Milli, NumericValue::U8(50));
    let bad = Second::new(Prefix::Milli, NumericValue::F64(50.0));
    for args in [(bad, None), (good, Some(bad)), (bad, Some(bad))] {
        let args = payload(&args);
        let request = request("plug.vbus_pulse", RequestKindOwned::Call { args });
        let r = answer(&mut backend, &request).await;
        assert!(matches!(r, Err(ErrorKindOwned::ArgsDesFailed)), "{r:?}");
        assert_eq!(backend.server.state.vbus_pulses, 0);
    }
}

#[tokio::test]
async fn a_nested_value_is_refused() {
    let mut backend = backend(MockState::default());
    let before = backend.server.state.clone();
    let good = NumericValue::I32(1_000);
    let bad = NumericValue::I16(1_000);
    let auto = |volt, ampere, watt| VbusMode::Auto {
        max_voltage: Volt::new(Prefix::Milli, volt),
        max_current: Ampere::new(Prefix::Milli, ampere),
        max_power: Watt::new(Prefix::Milli, watt),
        trip_delay: ww_si::Millis::new(0),
    };
    for mode in [auto(bad, good, good), auto(good, good, bad)] {
        let r = answer(&mut backend, &write("plug.vbus_mode", &mode)).await;
        assert!(matches!(r, Err(ErrorKindOwned::PropertyDesFailed)), "{r:?}");
    }
    let deadband = MeterDeadband {
        voltage: Volt::new(Prefix::Milli, good),
        current: Ampere::new(Prefix::Milli, bad),
    };
    let r = answer(&mut backend, &write("meter.deadband", &deadband)).await;
    assert!(matches!(r, Err(ErrorKindOwned::PropertyDesFailed)), "{r:?}");
    let state = &backend.server.state;
    assert_eq!(state.plug_vbus_mode, before.plug_vbus_mode);
    assert_eq!(state.meter_deadband, before.meter_deadband);
}

fn open_stream(name: &str, args: TailBytesOwned) -> Vec<u8> {
    request(
        name,
        RequestKindOwned::StreamOpen {
            resume: None,
            max_age: None,
            raw: false,
            args,
        },
    )
}

/// `uart.monitor(config)`: with a good baud rate the request reaches the handler, which finds no I/O voltage; with a
/// number type the firmware lacks it does not.
#[tokio::test]
async fn a_stream_argument_is_refused() {
    let mut backend = backend(MockState::default());
    let open = |value| {
        let config = ww_uart::MonitorConfig {
            baud_rate: Baud::new(Prefix::Unit, value),
            data_bits: ww_uart::DataBits::Eight,
            parity: ww_uart::Parity::None,
            stop_bits: ww_uart::StopBits::Stop1,
            io_level: None,
            idle_chars: ww_si::Count::new(10),
        };
        // `write` and not `payload`: an argument that may grow comes with its length
        let mut buf = [0u8; 64];
        let mut wr = BufWriter::new(&mut buf);
        wr.write(&config).expect("fits");
        let args = TailBytesOwned(wr.finish().expect("fits").to_vec());
        open_stream("uart.monitor", args)
    };
    let r = answer(&mut backend, &open(NumericValue::F32(9600.0))).await;
    assert!(matches!(r, Err(ErrorKindOwned::ArgsDesFailed)), "{r:?}");
    let r = answer(&mut backend, &open(NumericValue::U16(9600))).await;
    let no_power = matches!(
        r,
        Err(ErrorKindOwned::Common(RawCommonErrorOwned::NoPower { .. }))
    );
    assert!(no_power, "{r:?}");
}

/// `device.counters.watch` is in `omit`, as in the firmware: the server has no handler for it.
#[tokio::test]
async fn the_counters_have_no_stream() {
    let mut backend = backend(MockState::default());
    let period = payload(&Second::new(Prefix::Milli, NumericValue::U8(100)));
    let r = answer(&mut backend, &open_stream("device.counters.watch", period)).await;
    assert!(matches!(r, Err(ErrorKindOwned::Unimplemented)), "{r:?}");
}

/// The firmware serves no request of several items: it is refused before any number is read.
#[tokio::test]
async fn a_multi_request_is_not_supported() {
    let mut backend = backend(MockState::default());
    let bad = Second::new(Prefix::Milli, NumericValue::F64(50.0));
    let method = path("plug.vbus_pulse");
    let method = *method.last().expect("ends in the method");
    let kind = RequestKindOwned::MultiCall {
        multi_idx: MultiIndexOwned::List(vec![method]),
        in_each_array_id: None,
        multi_args: MultiArgsOwned::Same(payload(&(bad, None::<Second>)).0),
    };
    let request = request("plug", kind);
    let r = answer(&mut backend, &request).await;
    assert!(
        matches!(r, Err(ErrorKindOwned::OperationNotSupported)),
        "{r:?}"
    );
    assert_eq!(backend.server.state.vbus_pulses, 0);
}

/// The number features of the `ww_si` line in the manifest at `path`, as variants.
fn number_features(path: &str, variants: &[String]) -> Vec<String> {
    let path = format!("{}/../{path}", env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(&path).expect("the manifest is in the repo");
    let line = manifest.lines().find(|line| line.starts_with("ww_si = "));
    let line = line.expect("depends on ww_si");
    assert!(line.contains("default-features = false"), "{path}: {line}");
    let (_, features) = line.split_once(", features = [").expect("lists features");
    let (features, _) = features.split_once(']').expect("the list ends");
    let features = features.split(',').map(|f| f.trim().trim_matches('"'));
    assert!(features.clone().all(|f| f != "all"), "{path}: {line}");
    let variant = |f: &str| variants.iter().find(|v| v.eq_ignore_ascii_case(f)).cloned();
    features.filter_map(variant).collect()
}

/// The firmware's number types are those of its manifest and of `portwright_board`'s, and `U8`.
#[test]
fn the_set_is_the_firmwares() {
    let types = MODEL.types.iter().filter_map(|location| match location {
        TypeLocationOwned::InLine { ty, .. } => Some(ty),
        _ => None,
    });
    let number = types.into_iter().find_map(|ty| match ty {
        TypeOwned::Enum(def) if def.ident == super::NUMBER => Some(def),
        _ => None,
    });
    let variants = &number.expect("the API has numbers").variants;
    let variants: Vec<String> = variants.iter().map(|v| v.ident.clone()).collect();
    let mut firmware = vec!["U8".to_owned()];
    firmware.extend(number_features("fw/portwright/Cargo.toml", &variants));
    firmware.extend(number_features("portwright_board/Cargo.toml", &variants));
    firmware.sort();
    firmware.dedup();
    let mut set = FIRMWARE_NUMBERS.map(str::to_owned).to_vec();
    set.sort();
    assert_eq!(set, firmware);
}
