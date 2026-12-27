//! WireWeaver server: implements `portwright_api::PortwrightApi` (defined in `portwright_api/src/lib.rs` in the repo root) for
//! [ServerState] and serves it over USB, on a composite device built by [start] that also carries the CMSIS-DAP
//! v2 interface (`src/cmsis_dap.rs`, FW-15). The USB driver is created in `main.rs` and handed to [start].
//!
//! The handlers live in one module per level of the API tree (`device.rs`, `plug.rs`, ...), each an
//! `impl ServerState` block: a piece of work on one level touches one file. To add an item: declare it in the API
//! trait, then implement it in its level's module; `ww_codegen!` below regenerates the dispatch code and the compiler
//! lists what is missing (`ww api scaffold portwright_api --use-async --server ServerState` prints every handler). Items
//! not implemented yet answer `Unimplemented`. See https://github.com/vhrdtech/wire_weaver (`docs/`).

#[cfg(feature = "acm")]
mod acm;
#[cfg(feature = "adc-api")]
mod adc;
mod boot;
#[cfg(feature = "can")]
mod can;
mod clients;
mod clock;
mod debug;
mod device;
mod gpio;
mod header;
pub(crate) mod holds;
mod hub;
mod i2c;
mod inputs;
mod leds;
mod meter;
mod pd;
mod plug;
mod sbu;
mod swd;
mod uart;
mod vio;

use clients::{CLIENTS, Context, Servers, StreamOwners};
pub use clients::{Client, ReplyTo};
pub(crate) use debug::common_error;
pub use meter::{MeterMarks, MeterSamples};
pub(crate) use plug::expander_down;

use crate::cmsis_dap::{self, Bridge, CmsisDap};
use crate::rx_pool::Stream;
use crate::{hub as hub_ctl, power, settings};
use bedrock_usb::Usb;
use bedrock_usb::buffer::Double;
use bedrock_usb::control::Handler;
use bedrock_usb::desc::{Device, Function, MsOs20, STRING_FIRST_INTERFACE, STRING_SERIAL, Str};
use bedrock_usb::v4::{BulkIn, BulkOut, Mmio};
use cnt::cnt;
use defmt::{info, unwrap};
use embassy_executor::Spawner;
use embassy_futures::select::{Either5, select5};
use embassy_time::{Duration, Instant, Timer};
use static_cell::{ConstStaticCell, StaticCell};
use wire_weaver::prelude::*;
use wire_weaver::{CallContext, EventQueue, NoopRawMutex, WireWeaverAsyncApiBackend};
use ww_device::{EmbassyClock, FramedRx, FramedTx, LinkConfig, LinkEvent, RxBuffer};
use ww_stream::observe::ObserveLimits;
use ww_stream::sink::SinkCredit;
use ww_stream::tx::Counted;
use ww_uid::{UidKind, UidSource, UniqueId};

/// Every observed update carries the device time it was taken at, so a host stamps readings with the meter's own
/// clock instead of the USB arrival time (CLI-58).
const OBSERVE_LIMITS: ObserveLimits = ObserveLimits {
    timestamps: true,
    ..ObserveLimits::DEFAULT
};

/// Longest WireWeaver message the device accepts and can reply with (reported to the host)
pub(crate) const MAX_MESSAGE_LEN: usize = 1024;

/// USB endpoint registers, fixed so they don't move when an interface is added or cut by a feature (API-8, endpoint
/// table in the design). WireWeaver's bulk endpoints are double-buffered, each takes a whole register.
const EP_WW_OUT: u8 = 1;
const EP_WW_IN: u8 = 2;

/// Biggest `PropertyUpdate` event the link carries; a batch of samples is sealed before it outgrows one.
const OBSERVE_BUF_LEN: usize = 512;
/// Rows of `meter.reading` samples the ADC task can commit between two `poll_properties` (API-39): a DMA half
/// buffer brings 24 at once, so 64 rides out a few late turns of the server task.
#[cfg(feature = "meter-samples")]
const METER_SAMPLES_RING: usize = 64;

/// Observe cells of `meter.reading` (API-39, `observe_cells` in `ww_codegen!`): the ADC task writes one row per
/// sequence through [MeterSamples], `poll_properties` encodes them for hosts observing in `Samples` mode. One per
/// client: the cells have one reader, and each client has its own interval between samples.
#[cfg(feature = "meter-samples")]
static METER_SAMPLES: [server_impl::RootMeterCells<METER_SAMPLES_RING>; CLIENTS] =
    [const { server_impl::RootMeterCells::new() }; CLIENTS];
/// Changes to observed properties, from any task (`src/power.rs`, the ADC task's meter readings) and from the
/// handlers, for every client that observes them ([ServerState::take_marks]),
/// and the wake of the server task (WireWeaver SRV-25): `OBSERVE.mark_changed_<name>()` from any task or interrupt.
pub(crate) static OBSERVE: server_impl::ObserveSignal = server_impl::ObserveSignal::new();
#[cfg(feature = "meter-samples")]
type Batches = server_impl::ObserveBatches<'static>;
#[cfg(feature = "meter-samples")]
type ObserveState = server_impl::ObserveState<&'static mut Batches>;
#[cfg(not(feature = "meter-samples"))]
type ObserveState = server_impl::ObserveState;
// built in place: by value they would take several times their size of stack
#[cfg(feature = "meter-samples")]
static OBSERVE_BATCHES: [StaticCell<Batches>; CLIENTS] = [const { StaticCell::new() }; CLIENTS];
static OBSERVE_STATE: [StaticCell<ObserveState>; CLIENTS] = [const { StaticCell::new() }; CLIENTS];
/// One column of a batch while it is encoded: the biggest is `meter.reading`'s.
#[cfg(feature = "meter-samples")]
const OBSERVE_SCRATCH: usize =
    ww_stream::batch::scratch_bytes::<portwright_api::MeterReading>(server_impl::OBSERVE_BATCH);
#[cfg(feature = "meter-samples")]
static SCRATCH: StaticCell<ww_stream::batch::Scratch<OBSERVE_SCRATCH>> = StaticCell::new();
/// Biggest item of a reliable stream: `device.log.frames`' `DefmtFrames` (512 B of frames and its length).
const STREAM_BUF_LEN: usize = ww_log::MAX_FRAMES_LEN.get() as usize + 16;
/// Bytes of stream items sent per turn of the server task (at least one event), so requests keep being served.
const STREAM_BUDGET: usize = 2048;

/// Everything the API implementation needs that isn't a global of its driver module (LEDs, SWD, hub keep their
/// state in `src/led.rs`, `src/swd.rs`, `src/hub.rs`, shared with their tasks).
pub struct ServerState {
    /// Observed properties (SRV-18) and batches of samples (API-39): what each client observes and when it is due,
    /// see [server_task].
    observe: [&'static mut ObserveState; CLIENTS],
    /// The client whose request is served, or that events are sent to ([ServerState::select_client]).
    active: Client,
    /// Which client has which stream open (`clients.rs`).
    owners: StreamOwners,
    /// Sessions of counted and reliable streams opened so far, see `new_stream_session`.
    stream_sessions: u32,
    /// State handed out for a counted stream that this client may not have or that is not implemented: its open is
    /// refused, so this one is never opened.
    unopened: Counted,
    /// Closed stand-ins of `uart[].rx` and `uart[].tx` for a client while another one has them open.
    rx_refused: uart::RxState,
    tx_refused: SinkCredit,
    /// `device.log.frames`: the defmt log (API-10, `src/log.rs`).
    log_frames: clients::LogFrames,
    /// `uart[].tx` credit, per index (API-14).
    uart_tx_credit: [SinkCredit; uart::COUNT],
    /// `uart[].rx`, the counted receive streams: `uart[1]`'s compresses for hosts that decode LZ4 (FW-42).
    uart_rx: [uart::RxState; uart::COUNT],
    /// `uart[0].monitor`: both SBU lines (API-14).
    uart_monitor: uart::RxState,
    /// `pd_log`: the PD log of both ports (FW-58, `src/pd.rs`).
    pd_log: Counted,
    /// `inputs.events`: edges of the button and the slide switch (API-13, `src/button.rs`).
    inputs_events: Counted,
    /// `gpio[].pin[].event`: edges of the bank pins (API-15, `src/pin_events.rs`).
    pin_events: gpio::PinStreams,
    #[cfg(feature = "can")]
    can: can::CanStreams,
    /// `lifecycle`: who holds a level, and what happened last (API-88, `holds.rs`).
    #[cfg(feature = "holds")]
    held: holds::Shown,
    /// `device.uid.IDS`: the STM32 96-bit UID.
    uid: [UniqueId<'static>; 1],
    /// `device.last_reset`: reset cause and crash record read at boot (`src/last_reset.rs`).
    last_reset: bedrock_crash::Snapshot,
    /// `device.counters.read`: one page of counter words, copied at once.
    counters_page: [UVlq32; ww_counters::MAX_WORDS],
    /// `device.settings` and `device.label`, kept in flash (API-19, `src/settings.rs`).
    user: &'static mut settings::User,
    store: &'static mut settings::Store,
    /// A record was written: erase ahead in the next turn of the server task, after the answer went out.
    settings_maintain: bool,
    /// `leds`: global mode, brightness and the end of a running identify.
    leds: leds::LedsState,
    /// `clock`: the sync line's configuration (always `Off`, no line) and whether `time_map` is subscribed
    /// (API-57, FW-44). The shared clock itself is `crate::sync::SYNC`, read by the LED task too.
    clock: clock::ClockState,
    /// `debug`: answer buffers and the SMBus request number (API-18).
    debug: debug::DebugState,
    /// `i2c[]`: answer buffers (API-16).
    i2c: i2c::I2cState,
    /// Answer buffers of the `uart` and `gpio` capabilities: VIO now (FW-81).
    uart_levels: [ww_si::Volt; 1],
    gpio_levels: [ww_gpio::IoLevel; 1],
    /// The serial port's session of `uart[0]` (API-20).
    #[cfg(feature = "acm")]
    serial: acm::SerialPort,
}

impl ServerState {
    /// Not `async` and not inlined: the state goes straight into its static, not through the boot task's stack frame.
    #[inline(never)]
    fn init(
        uid: &'static [u8],
        last_reset: bedrock_crash::Snapshot,
        (store, user): (&'static mut settings::Store, &'static mut settings::User),
        stream_sessions: u32,
        log: crate::log::Stream,
        #[cfg(feature = "acm")] serial: bedrock_usb::acm::Port,
    ) -> &'static mut Self {
        meter::init_deadband(&user.get().meter_deadband);
        // without `with_signal`: a signal has one taker, `take_marks` hands the changes to all of them
        let observe = core::array::from_fn(|i| {
            ObserveState::init(
                OBSERVE_STATE[i].uninit(),
                OBSERVE_LIMITS,
                #[cfg(feature = "meter-samples")]
                server_impl::ObserveBatches::init(
                    OBSERVE_BATCHES[i].uninit(),
                    ww_stream::batch::DEFAULT_POLICY,
                    unwrap!(METER_SAMPLES[i].reader()),
                ),
            )
        });
        uart::RxState::init_lz4();
        SERVER_STATE.init_with(|| ServerState {
            observe,
            active: Client::Usb,
            owners: StreamOwners::new(),
            stream_sessions,
            unopened: Counted::new(),
            rx_refused: uart::RxState::new(None),
            tx_refused: SinkCredit::new(0),
            log_frames: clients::LogFrames {
                stream: log,
                refused: false,
            },
            // each accepts what its TX pipe holds, items of up to `UART_TX_MAX`
            uart_tx_credit: [
                SinkCredit::sized_for(
                    crate::uart::TX_BUF as u32,
                    Some(ww_uart::UART_TX_MAX.get().into()),
                ),
                SinkCredit::sized_for(
                    crate::uart::TX_BUF as u32,
                    Some(ww_uart::UART_TX_MAX.get().into()),
                ),
            ],
            uart_rx: [
                uart::RxState::new(Some(Stream::PlugRx)),
                uart::RxState::new(Some(Stream::HeaderRx)),
            ],
            uart_monitor: uart::RxState::new(Some(Stream::PlugMonitor)),
            pd_log: Counted::new(),
            inputs_events: Counted::new(),
            pin_events: gpio::PinStreams::new(),
            #[cfg(feature = "can")]
            can: can::CanStreams::new(),
            #[cfg(feature = "holds")]
            held: holds::Shown::new(&holds::HOLDS),
            uid: [UniqueId {
                kind: UidKind::ChipUnique,
                source: UidSource::InternalIc,
                value: MaxLen::new_unchecked(RefVec::new_bytes(uid)),
            }],
            last_reset,
            counters_page: [UVlq32(0); ww_counters::MAX_WORDS],
            leds: leds::LedsState::new(),
            clock: clock::ClockState::new(),
            debug: debug::DebugState::new(),
            i2c: i2c::I2cState::new(),
            uart_levels: [ww_si::Volt::milli(0)],
            gpio_levels: [ww_gpio::IoLevel::new(0)],
            #[cfg(feature = "acm")]
            serial: acm::SerialPort::new(serial),
            user,
            store,
            settings_maintain: false,
        })
    }

    /// Number of a new session of a counted or reliable stream, when a host opens one.
    fn new_stream_session(&mut self) -> u32 {
        // the first one went to the log at boot ([start])
        self.stream_sessions = self.stream_sessions.wrapping_add(1);
        self.stream_sessions
    }

    /// Settings and send state of the active client's observed properties, for `Observe` requests and
    /// `poll_properties`.
    fn observe_state(&mut self) -> &mut ObserveState {
        self.observe[self.active as usize]
    }
}

mod server_impl {
    // Re-parses the API trait and generates request dispatch + serdes for ServerState.
    // To see the generated code, add: debug_to_file = "./target/ww_server.rs"
    // `const_model`: the board record and the chip ids are read at boot, the build id and the counter buffers are
    // known at link time, the defmt encoding at run time (`device.rs`). The optional build record (`bedrock_build_info`) is left out.
    // one invocation: the introspection with or without the API's doc comments (feature `api-docs`, 54.8 KiB), and with
    // or without the observe cells of `meter.reading`'s samples (feature `meter-samples`, API-39), rows of samples per
    // batch: ~20 ms of its sequences; no cells: no batcher, outbox or encoder, `Samples` refused (SRV-56)
    macro_rules! server {
        ($introspect:tt, [$($left_out:tt)?], $($cells:tt)*) => {
            wire_weaver::ww_codegen!(
                portwright_api :: PortwrightApi for super::ServerState,
                server = true, no_alloc = true, use_async = true,
                medium = "crate::ww::Client",
                // handlers that await (flash writes, ADC readings, the VBUS cycle, the log flood, clock.steer's time_map
                // push) are async, all others plain `fn`s (SRV-21): an `async fn` that never awaits still costs flash as a
                // state of the dispatcher
                handler_model = "debug.log_flood|debug.hub_read|debug.hub_write|device.label.*|device.settings.*|sbu.release|header.release_io|i2c.i2c_configure|i2c.i2c_write|i2c.i2c_read|i2c.i2c_scan|i2c.i2c_transaction|i2c.i2c_lines_state|i2c.i2c_wiggle_clock|gpio.pin.set_mode|can.configure|can.set_mode|can.recover|can.tx_abort|can.set_filters|adc.read|plug.vbus_cycle|plug.usb_cycle|plug.vbus_pulse|meter.reading|meter.temperature|meter.vbus_plug|meter.store_calibration|clock.steer|vio.detect|plug.vbus_mode|plug.pd.source|header.vbus_sw_mode|swd.port=async, _=sync",
                method_model = "plug_vbus_cycle=deferred, plug_usb_cycle=deferred, plug_vbus_pulse=deferred, plug_pd_caps=deferred, _=immediate",
                property_model = "_=get_set",
                const_model = "BOARD|IDS|INFO|BUILD_ID|DEFMT=fn",
                // no I2C slave mode on Portwright (ww_i2c STD-35): the group answers Unimplemented, clients see it omitted;
                // the board's reworks list (ww_board_info STD-24, STD-98) isn't served yet
                omit = [
                    $($left_out,)?
                    "device.board.REWORKS",
                    "device.board.set_reworks",
                    "device.firmware.BUILD_RECORD",
                    "i2c.slave",
                    // no transceiver, termination or dedicated buffers on this board, and no use for the rest yet
                    "can.bus_errors",
                    "can.bus_load",
                    "can.detect_timing",
                    "can.set_layout",
                    "can.rx_buffer",
                    "can.tx_buffer",
                    "can.set_transceiver",
                    "can.transceiver_state",
                    "can.set_termination",
                    "can.termination",
                    "can.test_pins"
                ],
                // its channel units pull the SIExpr decoder and the channel table, 18.9 KiB
                omit_if(not(feature = "adc-api")) = ["adc"],
                omit_if(not(feature = "can")) = ["can"],
                introspect = $introspect,
                // the bundle is kept as LZ4 blocks made at build time, no decoder on the device (WireWeaver INT-16);
                // clients tell the formats apart and decompress, the API hashes stay those of the plain bundle
                introspect_compression = "lz4",
                $($cells)*
            );
        };
    }
    // `lifecycle.choices`, what a person chose for a level, costs about 8.5 KiB, more than the lab firmware has left (FW-127).
    // Not in `omit_if`: the properties of a trait left out there are not observed in either build
    #[cfg(feature = "holds")]
    macro_rules! server_with_holds {
        ($introspect:tt, $($cells:tt)*) => { server!($introspect, ["lifecycle.choices"], $($cells)*); };
    }
    #[cfg(not(feature = "holds"))]
    macro_rules! server_with_holds {
        ($introspect:tt, $($cells:tt)*) => { server!($introspect, ["lifecycle"], holds = false, $($cells)*); };
    }
    #[cfg(feature = "meter-samples")]
    macro_rules! server_with_cells {
        ($introspect:tt) => {
            server_with_holds!(
                $introspect,
                observe_cells = "root_meter",
                observe_batch = 32,
                observe_outbox = 1024,
            );
        };
    }
    #[cfg(not(feature = "meter-samples"))]
    macro_rules! server_with_cells {
        ($introspect:tt) => {
            server_with_holds!($introspect, observe_samples = false,);
        };
    }
    #[cfg(feature = "api-docs")]
    server_with_cells!("with_docs");
    #[cfg(not(feature = "api-docs"))]
    server_with_cells!("no_docs");
}

impl WireWeaverAsyncApiBackend for ServerState {
    type Medium = Client;
    // thread-mode task: the queue needs no critical section
    type Lock = NoopRawMutex;

    async fn process_bytes<'a>(
        &mut self,
        origin: &CallContext,
        out: &mut EventQueue<'_, Self::Lock>,
        medium: Client,
        data: &[u8],
        scratch: &'a mut [u8],
    ) -> Result<&'a [u8], shrink_wrap::Error> {
        self.select_client(medium);
        let reply = self
            .process_request_from(origin, data, scratch, out, medium)
            .await;
        self.settle_streams(medium);
        reply
    }

    fn version(&self) -> FullVersion<'_> {
        portwright_api::PORTWRIGHT_API_FULL_GID
    }

    #[cfg(feature = "holds")]
    fn levels(&mut self) -> Option<&mut dyn wire_weaver::lifecycle::Levels> {
        Some(self)
    }
}

pub(crate) fn link_config() -> LinkConfig<'static> {
    LinkConfig::new(
        portwright_api::PORTWRIGHT_API_FULL_GID,
        portwright_api::PORTWRIGHT_API_WIRE_VERSION,
        server_impl::api_hash(),
        server_impl::image_facts(),
        ww_client_server::COMPACT_VERSION,
    )
}

/// Watches the composite device's own USB state for the hub (U301, port 1 carries the MCU's own USB) bouncing
/// after a brown-out (`src/hub.rs`, FW-18): a reset before the first configuration is normal enumeration, but once
/// the device has been configured, any later bus reset or loss of the configuration means something upstream
/// bounced the link without the host asking for it: exactly what the hub's own reset does to its downstream ports.
/// Also serves the strings only known at run time: the serial number and the WireWeaver interface's API id with
/// the board and the user label.
struct UsbControl {
    serial: &'static str,
    api_id: &'static str,
    was_configured: bool,
}

impl UsbControl {
    fn lost(&mut self) {
        if self.was_configured {
            self.was_configured = false;
            hub_ctl::request_recovery();
        }
    }
}

impl Handler for UsbControl {
    fn reset(&mut self) {
        self.lost();
    }

    fn configured(&mut self, configured: bool) {
        if configured {
            self.was_configured = true;
            crate::boot::usb_configured();
        } else {
            self.lost();
        }
    }

    fn string(&self, index: u8) -> Option<&str> {
        match index {
            STRING_SERIAL => Some(self.serial),
            STRING_API_ID => Some(self.api_id),
            _ => None,
        }
    }
}

const MAX_USB_PACKET_LEN: usize = 64; // Full Speed

/// The WireWeaver function: vendor interface, API id as its string (with board and label, so `Str::Runtime`), the
/// double-buffered bulk endpoints: the USB peripheral takes the next packet while the previous one is processed,
/// instead of making the host retry (through the board's hub that costs ~half the throughput, FW-24).
const WW_FUNCTION: Function = bedrock_usb::ww_function! {
    out: EP_WW_OUT, in: EP_WW_IN, max_packet: MAX_USB_PACKET_LEN as u16, buffering: bedrock_usb::Buffering::Double,
    user_crate: portwright_api::PORTWRIGHT_API_FULL_GID.crate_id,
    user_version: (
        portwright_api::PORTWRIGHT_API_FULL_GID.version.major.0,
        portwright_api::PORTWRIGHT_API_FULL_GID.version.minor.0,
        portwright_api::PORTWRIGHT_API_FULL_GID.version.patch.0
    ),
    api_id: Str::Runtime,
};
/// CMSIS-DAP v2 (`src/cmsis_dap.rs`), the network interface (feature `net`, `src/net/`) and the serial port (feature
/// `acm`, `src/acm.rs`) after it: a function each for Windows' WinUSB, network and serial drivers.
const FUNCTIONS: &[Function] = &[
    WW_FUNCTION,
    crate::cmsis_dap::FUNCTION,
    #[cfg(feature = "net")]
    bedrock_usb::ncm_function! {
        data: crate::net::EP_DATA, notify: crate::net::EP_NOTIFY,
        max_packet: MAX_USB_PACKET_LEN as u16, notify_packet: crate::net::NOTIFY_PACKET
    },
    // the last one, so the interface numbers of the others stay: Windows binds its drivers to them
    #[cfg(feature = "acm")]
    crate::acm::FUNCTION,
];
/// WinUSB in the subsets of the WireWeaver and the CMSIS-DAP function only: at device level it would take the network
/// function too.
const MS_OS_20: MsOs20 = MsOs20 {
    vendor_code: 0x01,
    windows_version: bedrock_usb::desc::WINDOWS_10,
    device: &[],
};

/// The composite USB device: descriptors, endpoint registers and USB SRAM are fixed at build time (bedrock_usb).
/// One IAD per function, as Windows needs for a composite device.
const DEVICE: Device = Device {
    manufacturer: Str::Const("vhrd.tech"),
    product: Str::Const(crate::board::PRODUCT),
    serial: Str::Runtime,
    ms_os_20: Some(MS_OS_20),
    functions: FUNCTIONS,
    ..Device::new(0xc0de, 0xcafe)
};
bedrock_usb::descriptors!(pub Desc = DEVICE);
bedrock_usb::state!(pub static USB_STATE: Desc);

/// String index of the WireWeaver interface's API id: the first interface with a string.
const STRING_API_ID: u8 = STRING_FIRST_INTERFACE;
const _: () = assert!(matches!(DEVICE.string(STRING_API_ID), Some(Str::Runtime)));

/// The USB driver, created in `main.rs` and handed to [start].
pub type UsbDriver = bedrock_usb::v4::Driver<Desc, Mmio>;
#[cfg(not(feature = "net"))]
type NetHandler = UsbControl;
#[cfg(feature = "net")]
type NetHandler = (bedrock_usb::ncm::Control, UsbControl);
#[cfg(not(feature = "acm"))]
type UsbHandler = NetHandler;
#[cfg(feature = "acm")]
type UsbHandler = (bedrock_usb::acm::Control, NetHandler);
type UsbDevice = Usb<Desc, UsbDriver, UsbHandler>;
type WwTx = FramedTx<'static, bedrock_usb::ww::Sender<BulkIn<Mmio, EP_WW_IN, Double>, Duration>>;
type WwRx = FramedRx<'static, bedrock_usb::ww::Receiver<BulkOut<Mmio, EP_WW_OUT, Double>>>;
/// The WireWeaver server on the USB function.
type UsbServer = ww_device::Server<'static, WwTx, WwRx, EmbassyClock, Client, 1, holds::Requests>;

/// Messages are held this long to share a frame; the host is told the same. Full speed, for throughput (what
/// `wire_weaver_usb_embassy::UsbTimings::fs_higher_speed` sets).
const ACCUMULATION_TIME: core::time::Duration = core::time::Duration::from_micros(1000);
/// A packet the host doesn't take within this time: the host is gone without disconnecting.
const PACKET_SEND_TIMEOUT: Duration = Duration::from_millis(250);

/// The server's packet and message buffers.
struct ServerBuffers {
    /// USB packets in, messages put together from them
    rx: RxBuffer<MAX_USB_PACKET_LEN, MAX_MESSAGE_LEN>,
    /// The packet being filled for sending
    tx: [u8; MAX_USB_PACKET_LEN],
    /// Replies and link messages
    scratch: [u8; MAX_MESSAGE_LEN],
    /// Events sent from handlers and through `server.sink()`
    event_scratch: [u8; MAX_MESSAGE_LEN],
}

static SERVER_BUFFERS: ConstStaticCell<ServerBuffers> = ConstStaticCell::new(ServerBuffers {
    rx: RxBuffer::new(),
    tx: [0; MAX_USB_PACKET_LEN],
    scratch: [0; MAX_MESSAGE_LEN],
    event_scratch: [0; MAX_MESSAGE_LEN],
});
static USB: StaticCell<UsbDevice> = StaticCell::new();
static SERVER_STATE: StaticCell<ServerState> = StaticCell::new();
/// `server_impl::API_ID` with the board and the user label (API-19), as the WireWeaver interface's string descriptor.
static API_ID_LABELED: StaticCell<[u8; 256]> = StaticCell::new();

/// Takes the endpoints of the composite USB device from `driver`, connects it and spawns the USB and WireWeaver
/// server tasks. `last_reset` is what `last_reset::boot` read, served as `device.last_reset`. `settings` is the open
/// settings store (`src/settings.rs`): its boot values are applied here.
pub async fn start(
    spawner: Spawner,
    driver: UsbDriver,
    last_reset: bedrock_crash::Snapshot,
    settings: (&'static mut settings::Store, &'static mut settings::User),
) {
    // in a static, not on the task's future: the observe tables and stream states are a few hundred bytes
    // the boot count in the high half: a session of this boot never takes a host's cursor of an earlier boot
    // for its own (the boot count restarts at a power-on, the log store is lost with it then)
    let stream_sessions = last_reset.view().boot_count << 16 | 1;
    let log = crate::log::stream(stream_sessions).await;
    let uid = embassy_stm32::uid::uid();
    #[cfg(feature = "acm")]
    let (acm, serial, serial_endpoints) = crate::acm::split(&driver);
    let state = ServerState::init(
        uid,
        last_reset,
        settings,
        stream_sessions,
        log,
        #[cfg(feature = "acm")]
        serial,
    );
    state.apply_boot_settings().await;
    #[cfg(feature = "holds")]
    state.show_levels();

    // server_impl::API_ID is reported in a USB string descriptor, `ww list` shows it without opening the device,
    // with the board, and the label from the settings (as it was at boot: a new label shows after the next one).
    // The longest label fits whole: portwright_mock's `the_usb_text_has_the_board_and_the_longest_label`
    let board = wire_weaver::api_id::Board::new(crate::board::NUMBER, crate::board::REVISION).ok();
    let api_id = wire_weaver::api_id::with_board(
        server_impl::API_ID,
        board,
        state.user.get().label.as_str(),
        API_ID_LABELED.init([0; 256]),
    );

    let ww_out = driver.bulk_out::<EP_WW_OUT, Double>();
    let ww_in = driver.bulk_in::<EP_WW_IN, Double>();
    static BRIDGE: StaticCell<Bridge> = StaticCell::new();
    let bridge = BRIDGE.init_with(|| Bridge::new(CmsisDap::new(&driver)));
    let control = UsbControl {
        serial: crate::boot::usb_serial(),
        api_id,
        was_configured: false,
    };
    #[cfg(feature = "net")]
    let (control, interface) = {
        let (ncm, interface) = crate::net::Interface::new(&driver, embassy_stm32::uid::uid());
        ((ncm, control), interface)
    };
    #[cfg(feature = "acm")]
    let control = (acm, control);
    driver.connect();
    let usb = USB.init(Usb::new(driver, control));

    let mut link_cfg = link_config();
    link_cfg.accumulation_time = ACCUMULATION_TIME;
    let ServerBuffers {
        rx,
        tx,
        scratch,
        event_scratch,
    } = SERVER_BUFFERS.take();
    let server = ww_device::Server::new(
        link_cfg,
        FramedTx::new(bedrock_usb::ww::Sender::new(ww_in, PACKET_SEND_TIMEOUT), tx),
        FramedRx::new(
            bedrock_usb::ww::Receiver::new(ww_out),
            rx.assembly_buf(MAX_USB_PACKET_LEN),
        ),
        EmbassyClock,
        scratch,
        event_scratch,
    )
    .with_medium(Client::Usb);
    #[cfg(feature = "holds")]
    let server = server.with_lifecycle(&holds::HOLDS);

    spawner.spawn(unwrap!(usb_task(usb)));
    spawner.spawn(unwrap!(cmsis_dap::dap_task(bridge)));
    #[cfg(feature = "acm")]
    spawner.spawn(unwrap!(crate::acm::acm_task(serial_endpoints)));
    // not an argument by value: the task would hold it twice
    static SERVERS: StaticCell<Servers> = StaticCell::new();
    let servers = SERVERS.init(Servers {
        usb: server,
        #[cfg(feature = "net")]
        net: interface.start(spawner),
        #[cfg(feature = "net")]
        net_first: false,
    });
    spawner.spawn(unwrap!(server_task(servers, state)));
}

/// The bus and EP0 (bedrock_usb's `Usb::run`); the class endpoints are served by their own tasks.
#[embassy_executor::task]
async fn usb_task(usb: &'static mut UsbDevice) -> ! {
    usb.run().await
}

/// Serves requests; every [PUMP_PERIOD](crate::log::PUMP_PERIOD) moves the defmt log into its store
/// (`src/log.rs`) and lets the settings store tidy up; sends what reliable streams have; sends observed properties
/// (SRV-18) when they are due: the task sleeps until `next_wake` or until something changes outside it
/// ([OBSERVE]: `src/power.rs`, the ADC task's meter readings and samples), no fixed tick (SRV-25). Observing stops
/// when a client's link goes down: a host that comes back asks again; the log stays in its store for a host that resumes
/// it. Also wakes for the deferred answers of `plug.vbus_cycle`, `plug.usb_cycle` and `plug.vbus_pulse`
/// (`src/power.rs`).
#[embassy_executor::task]
async fn server_task(servers: &'static mut Servers, state: &'static mut ServerState) {
    let mut buf = [0u8; OBSERVE_BUF_LEN];
    #[cfg(feature = "meter-samples")]
    let scratch = SCRATCH.init(ww_stream::batch::Scratch::new());
    let mut stream_buf = [0u8; STREAM_BUF_LEN];
    let mut next_pump = Instant::now() + crate::log::PUMP_PERIOD;
    loop {
        state.take_marks();
        // nothing is observed by a client whose link is down (reset at LinkEvent::Down)
        let observe_at = state.observe_wake().map(ww_device::Instant::from_micros);
        match select5(
            servers.wait(observe_at),
            Timer::at(next_pump),
            power::wait_event(),
            OBSERVE.wait(),
            crate::uart::wait_event(),
        )
        .await
        {
            // a due `Ready` (observe_at came) leaves `handle` nothing to do
            Either5::First((client, ready)) => {
                if let Some(event) = servers.handle(client, ready, state).await {
                    info!("{}: {:?}", client, event);
                    if matches!(event, LinkEvent::Down(_)) {
                        state.client_down(client);
                    }
                }
            }
            Either5::Second(()) => {
                next_pump += crate::log::PUMP_PERIOD;
                state.settings_idle().await;
            }
            Either5::Third(()) => {
                while let Some(done) = power::take_cycle_done() {
                    let Some(reply_to) = done.reply_to.filter(|to| servers.is_up(to.medium)) else {
                        continue;
                    };
                    let mut out = servers.out(reply_to.medium);
                    let sent = match done.method {
                        // one arm: an answer is the call's number and the value, and both return the same type.
                        // Each `_send_return` of its own is 500 bytes of flash.
                        power::CycleMethod::VbusCycle | power::CycleMethod::UsbCycle => {
                            ServerState::plug_vbus_cycle_send_return(
                                &mut out,
                                reply_to,
                                plug::cycle_result(done.result),
                            )
                            .await
                        }
                        power::CycleMethod::VbusPulse => {
                            ServerState::plug_vbus_pulse_send_return(
                                &mut out,
                                reply_to,
                                plug::pulse_result(&done),
                            )
                            .await
                        }
                        // never here: src/button.rs tells its end
                        power::CycleMethod::Button => continue,
                    };
                    if sent.is_err() {
                        cnt!(vbus_cycle_answer_errors: u32, warn);
                    }
                }
            }
            // a change of an observed property (taken by take_marks) or a batch of samples
            Either5::Fourth(()) => {}
            Either5::Fifth(()) => state.uart_pump(servers).await,
        }
        #[cfg(feature = "acm")]
        state.acm_step();
        crate::log::pump(&mut state.log_frames.stream).await;
        // the reading of a charger on the plug, woken through OBSERVE
        if let Some((reply_to, report)) = crate::pd::caps::take_done()
            && let Some(reply_to) = reply_to.filter(|to| servers.is_up(to.medium))
        {
            let result = plug::caps_result(&report);
            let mut out = servers.out(reply_to.medium);
            if ServerState::plug_pd_caps_send_return(&mut out, reply_to, result)
                .await
                .is_err()
            {
                cnt!(pd_caps_answer_errors: u32, warn);
            }
        }
        // the PD source's records (woken through OBSERVE): sent, or counted as lost while no host is there
        state.pd_pump(servers).await;
        // the edges of the button and the switch, the same way
        state.inputs_pump(servers).await;
        state.pin_events_pump(servers).await;
        #[cfg(feature = "holds")]
        state.mark_held();
        #[cfg(feature = "can")]
        state.can_pump(servers).await;
        state.take_marks();
        for &client in Client::ALL {
            if !servers.is_up(client) {
                continue;
            }
            state.select_client(client);
            let mut out = servers.out(client);
            let now_us = Instant::now().as_micros();
            if state
                .observe_state()
                .next_wake(now_us)
                .is_some_and(|at| at <= now_us)
                && state
                    .poll_properties(
                        &mut out,
                        client,
                        now_us,
                        &mut buf,
                        #[cfg(feature = "meter-samples")]
                        scratch,
                    )
                    .await
                    .is_err()
            {
                cnt!(observe_send_errors: u32);
            }
            if state
                .poll_streams(&mut out, now_us / 1000, &mut stream_buf, STREAM_BUDGET)
                .await
                .is_err()
            {
                cnt!(stream_send_errors: u32);
            }
        }
    }
}
