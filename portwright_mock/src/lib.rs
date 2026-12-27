//! A Portwright in the same process (CORE-3): the generated `PortwrightApi` server on [ww_device::Server], reached through
//! wire_weaver_client's `in_process` transport. The host side is exactly the one used over USB (link setup, version
//! check, timeouts, observe), so the CLI, the GUI and the Python bindings are tested against it instead of a
//! hand-written transport trait.
//!
//! ```no_run
//! # async fn demo() {
//! let mock = portwright_mock::MockDevice::start_scene("tests/phone", portwright_mock::scene::Scene::Phone);
//! // a wire_weaver_client connects to the in-process path `tests/phone`; what it observes comes with `play`
//! mock.play(std::time::Duration::from_millis(100)).await;
//! # }
//! ```
//!
//! `portwright_core::mock` (its feature `mock`) re-exports this crate and adds what needs that library: a mock opened as
//! its `Dongle`, the simulated ROM bootloader of an update, firmware releases and the debug probe.
//!
//! The mock is a B153B Main ([MockState::default]). What it models ([MockState]), with the rules the firmware keeps:
//! - `device`: variant, board, UID, label with notes, settings (in RAM; `settings_fault` makes the next write or
//!   `reset` answer `Fault { code }`, as the real flash store does, CLI-47); last reset (cause, message, boot
//!   count, `clear`); counters and the log report their `INFO`/`DEFMT` (zero used words, no build id, no session),
//!   their RPCs (`read`, `reset`, `watch`, the log stream) answer `Unimplemented` until API-10/the real counter
//!   layout land in the firmware.
//! - `leds`: mode, brightness, identify (`Unsupported` above 60 s).
//! - `meter`: the reading, temperature and totals the test puts into the state; window 1 ms..=1 s.
//! - `plug` / `header`: `vbus_mode` with the guard against the meter's `vbus_in` (above the mode's `max_voltage`
//!   a write is `Refused` and changes nothing, CORE-6; a `max_voltage` above 21 V is `InvalidArgument`, an `Auto`
//!   `max_current` above 3.3 A, the 3 A rating with a margin, is `CurrentAbove`, FW-90), `vbus_cycle`
//!   (`WrongState` in `ForceOff`, `OverVoltage` above the limit), data, `usb_cycle` (the same rules with
//!   `with_vbus`; in a [scene::Scene] the device under test attaches anew), orientation, relay. A reboot opens the
//!   relay and switches the header's VBUS_SW off: the I/O expander resets with the MCU.
//!   `vbus_off_after` (API-89) counts on the mock's clock, which [`MockDevice::advance`] moves on.
//!   While the device on the plug supplies the board ([`MockState::boot_from_plug`], FW-102) nothing switches plug
//!   VBUS on: modes and cycles are `Refused` (`Cause::PlugVbus`), the PD source is `InUse`.
//!   After `plug.pd.caps` (API-24) a charger that keeps its VBUS ([`Charger::keeps_vbus`]) holds the switch open: modes,
//!   cycles, the setting at boot and the PD source are `Refused` (`Cause::PdSink`) until [`MockState::unplug_charger`].
//!   While a device's supply ([`MockState::set_plug_supply`]) is above `vbus_in` by more than
//!   `device.settings.plug_vbus_reverse_margin` (FW-112), modes and the PD source are refused, and a cycle or pulse
//!   ends in `Tripped(ReversePower)`. A switch that is on stays on: closed, it ties both sides, and in a scene the
//!   device feeds current back until U601's limit latches it off (`Fault`). The header's VBUS_SW is not concerned.
//!   With `expander_down` header VBUS_SW, the relay, a data cut and `usb_cycle` are `Refused` (`Cause::ExpanderBus`).
//! - `sbu`: function, release, pull-ups, `route_usb`, on the firmware's own rules of the SBU path (FW-97, module `sbu`).
//!   `uart[0]`, `i2c[0]`, `gpio[0]` and the pull-ups answer `NoPower` (`Cause::Vio`) while VIO is off, and a push-pull
//!   output beside an open-drain or pulled line is `Refused` (`Cause::SbuShifter`).
//! - `vio` (FW-81): the level of SBU and H1..H3, 1.2 to 3.3 V, or 3.3 V only as from a firmware that does not drive the
//!   DAC (`vio_supply`, `VioError::Fixed`). After a start it is off (0 V) or at the level of the setting `vio_at_boot`
//!   (FW-110), with `expander_down` off with the fault. `sbu.level`, the header bank and the UART and I2C levels follow
//!   it. After a write `vio_settle_reads` reads answer `Busy`; [`MockState::fail_vio`] and
//!   `vio_fault_on_set` switch it off. `adc.read` of SBU is `NoPower` (`Cause::Vio`) while it is off.
//!   `vio.detect` and the measurement before `uart[0]` drives (FW-109, module `target`) read the levels of the scene's
//!   board, or those a test sets in [`PlugTarget::lines_mv`]. A target below VIO keeps `uart[0]` from driving: sent
//!   bytes are dropped, `send_break` / `set_pin_level` answer `WrongState` (`Cause::TargetLevel`), it still receives.
//!   So does one that `Auto` cannot resolve, as no line reads high at VIO; the calls answer `NoPower` then.
//! - `inputs` (API-13): the firmware's decoder reads a simulated button and slide switch, which a test moves with
//!   [`MockState::click_button`], [`MockState::press_button`], [`MockState::release_button`] and
//!   [`MockState::move_switch`]; the edges go out on `events` at once. A press does what
//!   `button_action` says, through the code of the matching call.
//! - `swd`: `mode`, `port`, and the session of [`MockState::swd_connect`] on SBU or on H1 / H2.
//! - `hub`: state and `recover`. The hub runs in its default mode (FW-52): it
//!   attaches by itself and its SMBus registers answer `Nack` unless a test fills `hub_regs`.
//! - `debug`: a register model of the pins under the firmware's own rules (`portwright_board::pins`: refused pins,
//!   the claim table with what runs at boot and an SWD session, the electrical rules), hub registers (`hub_write`
//!   refuses STATUS/COMMAND), UCPD roles with the real UCPD_CR bits (UCPD1 stays `Rd`), `reg_read` in
//!   the firmware's peripheral blocks (GPIO from the model, other words answer their address).
//! - `uart[0]` (the plug, SBU, [PlugUart]): `configure` takes SBU (`InUse` while another function has it) with the
//!   firmware's modes and back-feed guard: with `prevent_back_feed` and plug VBUS not on the port is parked, sent
//!   bytes are dropped and `send_break` / `set_pin_level` answer `NoPower`. Bytes sent go to the scene's board (its
//!   shell echoes and answers) or, without a scene, loop back as a jumper between SBU1 and SBU2 does; `monitor`
//!   receives the scene board's boot log on line A. The serial port (API-20, [`MockState::serial_open`]) is its other
//!   door, under the firmware's rule of who has the UART.
//! - `uart[1]` (the header): the `tx` credit sink takes 2048 bytes ahead and loops them back to the counted `rx`
//!   stream, as a jumper between H1 and H2 does on the firmware.
//! - What both ports receive goes through the firmware's shared slots (`portwright_board::rx_pool`): 8 KiB for a port
//!   alone, 4 KiB each while both are open. [`MockState::uart_host_reads`] stops the host.
//! - `can[]` (module `can`): the plug and the header under the firmware's rules of bit timing, clock tolerance, pins and
//!   back-feed. [`can::CanNode`] is the second node of each bus: it acknowledges, and answers a data frame on the next ID.
//! - `i2c[]`, `gpio[]`, `adc`: the scene's devices and levels, under the firmware's rules of who holds a pin.
//!
//! A number of a type the firmware lacks, a float for one, is refused as the dongle refuses it (CORE-36): the write
//! answers `PropertyDesFailed`, the call or stream `ArgsDesFailed`, and nothing changes. [FIRMWARE_NUMBERS] has the types
//! it reads. There is no switch for this: a client that fails here fails on a dongle.

pub mod can;
mod charger;
mod inputs;
mod numbers;
mod other_line;
mod other_protocol;
pub mod pace;
mod pd_sink;
mod pin_events;
mod plug_switch;
mod sbu;
pub mod scene;
mod serial;
mod server;
mod swd;
mod target;
mod uart_rx;

pub use portwright_board::boot::image::FirmwareVariant;
use portwright_board::boot::image::PageInfo;
pub use portwright_board::gpio::Bank;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use portwright_api::*;
/// How the mock makes VIO ([MockState::vio_supply]).
pub use portwright_board::vio::Supply;
use tokio::sync::{mpsc, oneshot};
use wire_weaver::CommonError;
use wire_weaver::WireWeaverAsyncApiBackend;
use wire_weaver::api_id::Board;
use wire_weaver::prelude::*;
use wire_weaver_client::in_process::{self, TokioClock};
/// Why the mock says it last reset, as a test sets it in [MockState::last_reset_cause].
pub use ww_firmware_info::ResetCause;
use ww_si::{Ampere, Baud, Coulomb, Fixed, Joule, Point, Prefix, Second, Volt};

use portwright_board::calibration::Calibration;
use portwright_board::crash::test_image::Crash;
use portwright_board::off_after::OffAfter;
use portwright_board::pd::Offer;
use portwright_board::pd::session::{self, Report, Session};
use portwright_board::pins::{
    Change, Claims, Denied, Holder, MODE_ALTERNATE, MODE_ANALOG, MODE_INPUT, MODE_OUTPUT, PORTS,
    PinWrite, Port, Ports, bonded, check_by, port_index, reset_state,
};
use portwright_board::plug_cc::Look;
use portwright_board::plug_sink::{DEBOUNCE_UPDATES, Levels, PlugSink, Role};
use portwright_board::power::{
    ModeError, RATING_MV, REVERSE_MARGIN_DEFAULT_MV, Sample, mv_u16, plug_above_receptacle,
    reverse_margin_mv, volt,
};
use portwright_board::trip_delay::delay_us;
use portwright_board::ucpd::{self, role_fields};

pub use charger::Charger;
pub use inputs::MockInputs;
pub use numbers::FIRMWARE_NUMBERS;
pub use other_line::OtherLine;
pub use other_protocol::OtherProtocol;
pub use pin_events::PinWires;
pub use sbu::SbuPath;
pub use server::MockServer;
pub use swd::HostSilence;
pub use target::PlugTarget;

/// Why the mock's VIO is off ([MockState::vio_fault]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VioFault {
    /// The I/O expander, which has the discharge switch, stopped answering: `Refused`.
    Expander,
    /// VIO did not reach its level or left it: `NoPower`.
    Level,
}

/// Longest message of the mock's link, as the firmware's.
const MAX_MESSAGE_LEN: usize = 1024;
/// Biggest `PropertyUpdate` event, as the firmware's.
const OBSERVE_BUF_LEN: usize = 256;

/// Where `meter.reading` samples are packed into a batch.
type ObserveScratch = ww_stream::batch::Scratch<
    {
        ww_stream::batch::scratch_bytes::<portwright_api::MeterReading>(
            server::api_impl::OBSERVE_BATCH,
        )
    },
>;

/// What the built boot page says about itself.
fn this_page() -> PageInfo {
    PageInfo::of_page(portwright_boot::BOOT_PAGE).expect("the built boot page says what it is")
}

/// USB path of a dongle on a bench with one dongle, as `pw device list` shows it: the microcontroller sits on port 1
/// of the dongle's own hub, so the path always ends in `.1`.
pub const BENCH_USB_PATH: &str = "3-2.1";

/// Hardware that does not do what the firmware asks, for tests of the checks a board goes through (CORE-28). The
/// default is a good board.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BoardFaults {
    /// The ADC channel `vdda` in mV, where it is not 3300.
    pub vdda_mv: Option<i32>,
    /// The ADC channel `button` in mV, whatever the button does; `inputs` see it with
    /// [`MockState::hold_inputs`].
    pub button_mv: Option<i32>,
    /// A write of `device.settings.meter_window` is answered and not kept.
    pub setting_lost: bool,
    /// A write of `inputs.button_action` is answered and not kept.
    pub button_action_lost: bool,
    /// The plug's data switch, the relay stay as they are.
    pub switches_stuck: bool,
    /// The plug's and the header's VBUS switches are cut by the comparator at switch-on.
    pub vbus_trips: bool,
    /// Plug VBUS stays on after a crash ([`MockState::crash`]), as with a crash handler that never ran.
    pub crash_holds_plug: bool,
    /// The firmware is one before the trip delay (FW-114): it skips the field of a mode.
    pub trip_delay_skipped: bool,
    /// The firmware is one before `plug.vbus_off_after` (API-89).
    pub no_off_after: bool,
    /// `plug.cc` answers this whatever is on the plug.
    pub plug_cc: Option<CcState>,
    /// `gpio[0]` reads both SBU lines low, as shorted to ground.
    pub sbu_shorted: bool,
}

/// What a test jig has on the contacts of a bare dongle, for a simulated one (CORE-30). The default is nothing; a
/// [scene::Scene] brings its own levels. The levels on SBU are [PlugTarget::lines_mv].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Outside {
    /// H0 in mV, as its ADC channel reads it.
    pub h0_mv: i32,
    /// What UCPD1 sees on the receptacle's CC1 and CC2: `TYPEC_VSTATE`.
    pub ucpd1: [u8; 2],
    /// An I2C target on SBU.
    pub i2c: Option<OutsideTarget>,
}

/// The I2C target of an [Outside]: every read gives the same byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct OutsideTarget {
    pub address: u8,
    pub byte: u8,
    /// It sits on a plug the other way round: only a dongle set to `Orientation::Swapped` finds it.
    pub is_swapped: bool,
}

/// Settings of `device.settings`, kept in RAM by the mock.
#[derive(Clone, Debug)]
pub struct MockSettings {
    pub plug_vbus_at_boot: VbusMode,
    pub button_action: ButtonAction,
    pub meter_window: Second,
    pub meter_deadband: MeterDeadband,
    pub uart_plug: ww_uart::UartConfig,
    pub plug_vbus_cut_current: Ampere,
    pub vio_at_boot: Volt,
    pub plug_vbus_reverse_margin: Volt,
    /// `swd.port`.
    pub swd_port: SwdPort,
}

impl Default for MockSettings {
    fn default() -> Self {
        MockSettings {
            plug_vbus_at_boot: VbusMode::ForceOff,
            button_action: ButtonAction::Off,
            meter_window: Second::new(Prefix::Milli, 10i32),
            meter_deadband: default_deadband(),
            uart_plug: ww_uart::UartConfig {
                baud_rate: Baud::new(Prefix::Unit, 115_200u32),
                data_bits: ww_uart::DataBits::Eight,
                parity: ww_uart::Parity::None,
                stop_bits: ww_uart::StopBits::Stop1,
                mode: ww_uart::Mode::Asynchronous,
                prevent_back_feed: true,
                io_level: None,
                idle_chars: ww_si::Fixed::new(ww_uart::IDLE_CHARS_DEFAULT),
            },
            plug_vbus_cut_current: Ampere::new(
                Prefix::Milli,
                portwright_board::power::CUT_CURRENT_DEFAULT_MA,
            ),
            vio_at_boot: Volt::new(Prefix::Milli, 0i32),
            swd_port: SwdPort::Plug,
            plug_vbus_reverse_margin: volt(REVERSE_MARGIN_DEFAULT_MV),
        }
    }
}

fn default_deadband() -> MeterDeadband {
    MeterDeadband {
        voltage: Volt::new(Prefix::Milli, 20i32),
        current: Ampere::new(Prefix::Milli, 10i32),
    }
}

/// The dongle the mock models. Tests change it with [MockDevice::with].
#[derive(Clone, Debug)]
pub struct MockState {
    pub variant: BoardVariant,
    /// The chip UID; [serial](MockState::serial) is its hex.
    pub uid: [u8; 12],
    pub serial: String,
    /// `device.board`'s revision: only what the mock reports, its pins are always a B153B's.
    pub revision: String,
    /// `device.firmware`: the mock's own name at boot, a release `portwright` in a [scene::Scene].
    pub firmware_name: String,
    /// `device.firmware`'s version: major, minor, patch.
    pub firmware_version: [u32; 3],
    /// `device.firmware` is a release build; a debug build otherwise.
    pub firmware_release: bool,
    pub label: String,
    pub label_notes: String,
    /// `device.last_reset`: cause, message and boots-since-crash a test can set, `clear()` resets them (API-9).
    pub last_reset_cause: ResetCause,
    pub last_reset_message: String,
    pub last_reset_boots_since_crash: u32,
    /// Boots since `clear()`.
    pub boot_count: u32,
    /// `device.boot_page`, `None` as from a firmware of the flash layout before it (FW-104).
    pub boot_page: Option<PageInfo>,
    /// Targets of the `device.boot.reboot` calls, in call order (API-58); the mock does not reset.
    pub reboots: Vec<ww_dfu::BootTarget>,
    pub settings: MockSettings,
    pub leds_mode: ww_indication::Mode,
    pub leds_brightness: ww_indication::Brightness,
    /// `leds.identify` calls.
    pub identified: u32,
    pub reading: MeterReading,
    pub temperature: portwright_api::DieTemperature,
    pub totals: MeterTotals,
    pub meter_window: Second,
    pub meter_deadband: MeterDeadband,
    /// Kept over a settings reset and an update. `reading` stays as it is set: it is not corrected.
    pub calibration: MeterCalibration,
    pub plug_vbus: VbusState,
    pub plug_vbus_mode: VbusMode,
    /// The mode a press of the button ended, for the next press (API-13).
    pub put_away: Option<VbusMode>,
    /// `plug.vbus_off_after`, on the clock `up_us` (API-89).
    pub off_after: OffAfter,
    /// The time that passed on the mock's clock, with a scene and without one, us.
    pub up_us: u64,
    /// `plug.vbus_off_after` ran out: the server tells it with the next step of the clock.
    pub plug_time_ran_out: bool,
    /// `plug.vbus_cycle` calls that switched VBUS.
    pub vbus_cycles: u32,
    /// `plug.vbus_pulse` calls that switched VBUS (FW-32).
    pub vbus_pulses: u32,
    /// `plug.usb_cycle` calls that cut data (CLI-26).
    pub usb_cycles: u32,
    /// The worst VBUS_IN and |current| of the guard's update so far. Stays 0 without a scene.
    pub update_worst: Sample,
    /// VBUS the device on the plug supplies, mV, 0 for none: [`MockState::set_plug_supply`].
    pub plug_supply_mv: i32,
    /// Whether the board is a sink on the plug, decided as the firmware does.
    pub plug_sink: PlugSink,
    pub plug_data: DataPath,
    pub orientation: Orientation,
    /// What the device on the plug has on A5: `Rd` for a sink, `Ra`, `Rp` for a source, `Open` for nothing. A
    /// [`Self::charger`] is an Rp whatever this says.
    pub plug_pull: CcPull,
    /// `plug.pd.source`. Only the phone scene has a sink (`pd_sink`); elsewhere a running source stays `Unattached`.
    pub pd_source: portwright_api::PdSource,
    /// The charger on the plug, for `plug.pd.caps`. Its VBUS is on only while the board shows Rd.
    pub charger: Option<Charger>,
    /// Whether the PD sink has the plug, decided as the firmware does.
    pub pd_sink: Session,
    /// The last reading of the charger: an answer borrows from it.
    pub pd_report: Option<Report>,
    pub header_vbus: VbusState,
    pub header_vbus_mode: VbusMode,
    pub relay: bool,
    /// The I/O expander does not answer: what it switches refuses to switch on, [`MockState::stop_expander`].
    pub expander_down: bool,
    pub sbu_function: SbuFunction,
    /// How VIO is made: the DAC, or fixed at 3.3 V as from a firmware that does not drive it yet (FW-81).
    pub vio_supply: Supply,
    /// VIO in mV, 0 while it is off: `vio.level`, `sbu.level` and the IO level of `uart[]`, `i2c[]` and `gpio[]`.
    pub vio_mv: u16,
    /// Why VIO went off by itself, until the next write of `vio.level` ([`MockState::fail_vio`]).
    pub vio_fault: Option<VioFault>,
    /// The next write of a level fails with this, as a short on VIO does.
    pub vio_fault_on_set: Option<VioFault>,
    /// How many reads of `vio.level` answer `Busy` after a write of a level: the time VIO takes to settle.
    pub vio_settle_reads: u32,
    /// Those left of the last write.
    pub vio_busy_reads: u32,
    /// How the SBU lines are connected, with the pull-ups ([`MockState::set_sbu_pull_ups`]) and the modes of `gpio[0]`.
    pub sbu_path: SbuPath,
    /// The target's level on the SBU lines and what was measured of it (FW-109).
    pub target: PlugTarget,
    /// `uart[0]`: what `configure` or `monitor` started.
    pub plug_uart: PlugUart,
    /// `uart[0]` as a serial port of the computer: [`MockState::serial_open`].
    pub terminal: serial::MockSerial,
    /// The host takes what `uart[]` received. While `false` the bytes wait in the slots both ports share, and those that
    /// find none are lost, as on a dongle whose host is busy.
    pub uart_host_reads: bool,
    /// `uart[0].send_break` durations in ms, in call order.
    pub plug_breaks: Vec<u32>,
    /// The button and the slide switch: [`MockState::click_button`], [`MockState::move_switch`].
    pub inputs: MockInputs,
    pub hub: HubState,
    pub swd_session: SwdSession,
    /// Where the session is, or the last one was.
    pub swd_session_port: SwdPort,
    /// The debugger's silence in the session; `None` without one of [`MockState::swd_connect`].
    pub swd_silence: Option<HostSilence>,
    /// A silent debugger's session ended, and the host was not told yet.
    pub swd_went_silent: bool,
    /// GPIOA..F, 16 pins each; `input` (IDR) is what the pin reads.
    pub pins: [[PinState; 16]; 6],
    /// Functions holding pins, as the firmware's table ([Claims::boot] at start); an SWD session on the plug holds its
    /// pins on top while `swd_session` is `Connected`.
    pub claims: Claims,
    /// The hub's SMBus registers; none at boot, as the hub runs in its default mode and answers nothing on SMBus
    /// (FW-52): `debug.hub_read` / `hub_write` answer `Nack`. A test fills them for a hub that does answer.
    pub hub_regs: Vec<u8>,
    /// A test image that crashes on `debug.hub_write` (the firmware's feature `crash-test`, CORE-41).
    pub crash_test: bool,
    /// What `debug.ucpd_role` or the sink on the plug set; [`MockState::plug_cc_role`] is what the plug shows.
    pub ucpd_role: [CcRole; 2],
    /// `debug.led_set`, by [Led] (power, status).
    pub leds: [LedMode; 2],
    /// A test sets this to make the next `device.settings` write (or `reset`) answer
    /// `CommonError::Fault { code }` instead of applying, as the real settings store does on a flash failure (1),
    /// a newer firmware's record (2) or a record too big (3).
    pub settings_fault: Option<u32>,
    pub faults: BoardFaults,
    pub outside: Outside,
    /// `can[]`: the plug and the header, each with a second node on its bus.
    pub can: [can::CanPort; 2],
    /// The edges on `gpio[]` and what is wired to the pins, see [MockState::drive_pin].
    pub pin_wires: pin_events::PinWires,
    /// The CAN clock: only a dongle on a computer's USB has one good enough to send.
    pub can_clock: portwright_board::can::trim::Clock,
    /// Which firmware runs: only the lab one has `can[]`.
    pub firmware_variant: FirmwareVariant,
    /// The bench scene on the receptacle, `None` for a bare dongle whose meter reads what the test puts in.
    pub scene: Option<scene::SceneState>,
}

/// What runs on `uart[0]`, the plug UART on SBU.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlugUart {
    /// Nothing: SBU is free for another function.
    Closed,
    /// A port set up by `configure`.
    Port {
        mode: ww_uart::Mode,
        prevent_back_feed: bool,
    },
    /// The monitor on both lines.
    Monitor,
}

impl MockState {
    /// The back-feed guard keeps `uart[0]` from driving: `prevent_back_feed` while plug VBUS is not on (the mock's
    /// devices have no supply of their own).
    pub fn plug_uart_parked(&self) -> bool {
        match self.plug_uart {
            PlugUart::Port {
                prevent_back_feed, ..
            } => prevent_back_feed && self.plug_vbus != VbusState::On,
            PlugUart::Monitor => self.plug_vbus != VbusState::On,
            PlugUart::Closed => false,
        }
    }

    /// The I/O expander stops answering, as the firmware handles it: the relay opens, the header's VBUS_SW goes off
    /// with `Fault`, data connects, VIO goes off.
    pub fn stop_expander(&mut self) {
        self.expander_down = true;
        self.relay = false;
        self.plug_data = DataPath::Connected;
        if self.header_vbus == VbusState::On {
            self.header_vbus = VbusState::Fault;
        }
        if self.vio_mv != 0 && self.vio_supply == Supply::Dac {
            self.fail_vio(VioFault::Expander);
        }
    }

    /// VIO goes to a level, or off (`None`), for `vio.level` and at a start.
    pub(crate) fn set_vio(&mut self, level_mv: Option<u16>) {
        self.vio_mv = level_mv.unwrap_or(0);
        self.vio_fault = None;
        self.vio_busy_reads = 0;
        if level_mv.is_none() {
            return;
        }
        self.vio_busy_reads = self.vio_settle_reads;
        if self.expander_down {
            self.fail_vio(VioFault::Expander);
        } else if let Some(fault) = self.vio_fault_on_set {
            self.fail_vio(fault);
        }
    }

    /// VIO goes off by itself, as the firmware switches it off.
    pub fn fail_vio(&mut self, fault: VioFault) {
        self.vio_mv = 0;
        self.vio_busy_reads = 0;
        self.vio_fault = Some(fault);
    }
}

impl Default for MockState {
    /// A B153B Main at boot: everything off, data connected, SBU Hi-Z, VIO off, 5 V on the receptacle, nothing
    /// drawn.
    fn default() -> Self {
        let uid = [
            0x00, 0x49, 0x00, 0x2A, 0x31, 0x33, 0x51, 0x0B, 0x37, 0x36, 0x34, 0x36,
        ];
        let mut claims = Claims::boot();
        // UCPD1 takes over the receptacle's dead-battery Rd at boot
        let _free = claims.claim(Holder::Ucpd1);
        let mut state = MockState {
            variant: BoardVariant::Main,
            uid,
            serial: uid.iter().map(|b| format!("{b:02X}")).collect(),
            revision: "B".to_owned(),
            firmware_name: "portwright-mock".to_owned(),
            firmware_version: [0, 2, 0],
            firmware_release: false,
            boot_page: Some(this_page()),
            label: String::new(),
            label_notes: String::new(),
            last_reset_cause: ResetCause::PowerOn,
            last_reset_message: String::new(),
            last_reset_boots_since_crash: 0,
            boot_count: 1,
            reboots: Vec::new(),
            settings: MockSettings::default(),
            leds_mode: ww_indication::Mode::Normal,
            leds_brightness: ww_indication::Brightness::Normal,
            identified: 0,
            reading: MeterReading {
                vbus_in: Volt::new(Prefix::Milli, 5_000i32),
                current: Ampere::new(Prefix::Milli, 0i32),
            },
            temperature: Point::new(Fixed::new(30_000)),
            totals: MockState::zero_totals(),
            meter_window: Second::new(Prefix::Milli, 10i32),
            meter_deadband: default_deadband(),
            calibration: Calibration::to_api(None),
            plug_vbus: VbusState::Off,
            plug_vbus_mode: VbusMode::ForceOff,
            put_away: None,
            off_after: OffAfter::new(),
            up_us: 0,
            plug_time_ran_out: false,
            vbus_cycles: 0,
            vbus_pulses: 0,
            usb_cycles: 0,
            update_worst: scene::NO_SAMPLE,
            plug_supply_mv: 0,
            plug_sink: PlugSink::new(Role::Released),
            plug_data: DataPath::Connected,
            orientation: Orientation::Auto,
            plug_pull: CcPull::Open,
            pd_source: portwright_api::PdSource::Off,
            charger: None,
            pd_sink: Session::after_reset(false, Role::Released),
            pd_report: None,
            header_vbus: VbusState::Off,
            header_vbus_mode: VbusMode::ForceOff,
            relay: false,
            expander_down: false,
            sbu_function: SbuFunction::Off,
            vio_supply: Supply::Dac,
            vio_mv: 0,
            vio_fault: None,
            vio_fault_on_set: None,
            vio_settle_reads: 0,
            vio_busy_reads: 0,
            sbu_path: SbuPath::default(),
            target: PlugTarget::default(),
            plug_uart: PlugUart::Closed,
            terminal: serial::MockSerial::new(),
            uart_host_reads: true,
            plug_breaks: Vec::new(),
            inputs: MockInputs::new(),
            hub: HubState {
                phase: HubPhase::Attached,
                recoveries: 0,
                last_cause: None,
            },
            swd_session: SwdSession::Idle,
            swd_session_port: SwdPort::Plug,
            swd_silence: None,
            swd_went_silent: false,
            pins: pins_of(&reset_state()),
            claims,
            hub_regs: Vec::new(),
            crash_test: false,
            ucpd_role: [CcRole::Rd, CcRole::Off],
            leds: [LedMode::Off, LedMode::Off],
            settings_fault: None,
            faults: BoardFaults::default(),
            outside: Outside::default(),
            can: Default::default(),
            pin_wires: Default::default(),
            can_clock: portwright_board::can::trim::Clock::Locked,
            firmware_variant: FirmwareVariant::Standard,
            scene: None,
        };
        state.header_bus_follows(None);
        state.follow_sbu();
        state
    }
}

impl MockState {
    pub fn zero_totals() -> MeterTotals {
        MeterTotals {
            charge: Coulomb::new(Prefix::Milli, 0i32),
            energy: Joule::new(Prefix::Milli, 0i32),
            peak_current: Ampere::new(Prefix::Milli, 0i32),
            since: Second::new(Prefix::Milli, 0i32),
        }
    }

    /// The board in the USB description text, `b153b`, as the firmware names it; `None` for a [`revision`](Self::revision)
    /// that makes no board name.
    fn usb_board(&self) -> Option<Board> {
        Board::new("B153", &self.revision).ok()
    }

    /// What a VBUS switch does in `mode` with the receptacle at `reading.vbus_in`, as `portwright_board::power`'s
    /// `Switch::set_mode`: a guarded mode over its `max_voltage` is `Refused` and changes nothing. The peak of the
    /// guard's update counts too, as in the firmware: VBUS that just fell would trip the switch at its end.
    fn apply(&self, mode: &VbusMode) -> core::result::Result<VbusState, ModeError> {
        match mode {
            VbusMode::ForceOff => Ok(VbusState::Off),
            _ if self.reading.vbus_in.to_f64() > max_voltage(mode) => Err(ModeError::OverVoltage {
                measured_mv: mv_u16(self.receptacle_mv()),
            }),
            _ if f64::from(self.update_worst.vbus_mv) / 1e3 > max_voltage(mode) => {
                Err(ModeError::OverVoltage {
                    measured_mv: mv_u16(self.update_worst.vbus_mv),
                })
            }
            _ if self.faults.vbus_trips => Ok(VbusState::Tripped(GuardTrip::HardwareOverCurrent)),
            _ => Ok(VbusState::On),
        }
    }

    /// The microcontroller resets and starts the firmware again, as the reset line or a power cut does it from outside
    /// (CORE-30). The link of a host that has the dongle open stays.
    pub fn reset(&mut self, cause: ResetCause) {
        if self.swd_connected() {
            self.swd_disconnect();
        }
        self.start_again(cause);
        self.drop_outputs();
        self.release_sbu();
        // the computer sees the device go, and the terminal with it
        self.terminal = serial::MockSerial::new();
        for port in portwright_board::can::Port::ALL {
            self.stop_can(port);
        }
        self.start_vio();
        self.target.reset();
    }

    /// A crash asked for with `debug.hub_write`: the outputs go off, and the next start has the record.
    fn crash(&mut self, crash: Crash) {
        let held = self.plug_vbus;
        let (cause, message) = match crash {
            Crash::StackOverflow => (ResetCause::Fault, "HardFault: stack overflow"),
            Crash::FaultInLogLine => (ResetCause::Fault, "HardFault"),
            Crash::PanicInLogLine => (ResetCause::Panic, "panicked at src/crash_test.rs"),
        };
        self.start_again(cause);
        self.last_reset_message = message.to_owned();
        self.last_reset_boots_since_crash = 0;
        self.drop_outputs();
        self.release_sbu();
        self.start_vio();
        if self.faults.crash_holds_plug {
            self.plug_vbus = held;
        }
    }

    /// What the firmware does at its start: it counts the boot and applies the plug's mode at boot.
    fn start_again(&mut self, cause: ResetCause) {
        self.boot_count += 1;
        self.last_reset_cause = cause;
        self.pd_sink_reset();
        let at_boot = self.settings.plug_vbus_at_boot.clone();
        // refused at boot as at any other time: the switch stays off then
        self.plug_vbus = self.apply_plug(&at_boot).unwrap_or(VbusState::Off);
        self.plug_vbus_mode = at_boot;
        self.put_away = None;
        self.off_after.clear();
    }

    /// The I/O expander resets with the MCU and the enables have pull-downs: the relay opens, the header's VBUS_SW and
    /// VIO go off whatever the firmware held. The inputs are decoded anew.
    fn drop_outputs(&mut self) {
        self.relay = false;
        self.header_vbus = VbusState::Off;
        self.header_vbus_mode = VbusMode::ForceOff;
        // the reset finds the computer's VBUS on the receptacle: no Rd on the plug, whoever supplied before
        if self.plug_is_sink() && self.set_plug_role(Role::Released) {
            self.plug_sink = PlugSink::new(Role::Released);
        }
        self.inputs.restart(&self.settings.button_action);
        if self.vio_supply == Supply::Dac {
            self.set_vio(None);
        }
    }

    /// The firmware's start sets VIO to its level at boot. A level this board does not take leaves it off, as does the
    /// default 0 V.
    fn start_vio(&mut self) {
        if self.vio_supply == Supply::Dac {
            let at_boot = Supply::Dac.request(&self.settings.vio_at_boot);
            self.set_vio(at_boot.ok().flatten());
        }
    }

    /// [`Self::apply`] for the plug's switch, which also refuses to feed the computer (FW-112) and to meet a charger
    /// (API-24).
    fn apply_plug(&self, mode: &VbusMode) -> core::result::Result<VbusState, ModeError> {
        if *mode != VbusMode::ForceOff {
            self.check_reverse()?;
            if self.pd_sink_holds() {
                return Err(ModeError::PdSink);
            }
        }
        self.apply(mode)
    }

    /// Whether the device supplies more than a receptacle at `receptacle_mv` may see.
    fn plug_above(&self, receptacle_mv: i32) -> bool {
        // the firmware keeps its default for a stored margin out of range too
        let margin_mv = reverse_margin_mv(&self.settings.plug_vbus_reverse_margin)
            .unwrap_or(REVERSE_MARGIN_DEFAULT_MV);
        plug_above_receptacle(
            self.plug_supply_mv.max(0).unsigned_abs(),
            receptacle_mv.max(0).unsigned_abs(),
            margin_mv.unsigned_abs(),
        )
    }

    /// VBUS on the receptacle as the last reading has it.
    fn receptacle_mv(&self) -> i32 {
        (self.reading.vbus_in.to_f64() * 1e3).round() as i32
    }

    fn check_reverse(&self) -> core::result::Result<(), ModeError> {
        let receptacle_mv = self.receptacle_mv();
        if self.plug_above(receptacle_mv) {
            return Err(ModeError::ReversePower {
                plug_mv: mv_u16(self.plug_supply_mv),
                vbus_mv: mv_u16(receptacle_mv),
            });
        }
        Ok(())
    }

    /// The on edge of a cycle: plug VBUS back in its mode, as `Switch::cycle_end` of `portwright_board::power`. A
    /// refusal latches as a trip. `supply_seen`: an ADC update saw the plug with the switch off.
    fn cycle_end(&mut self, supply_seen: bool) -> core::result::Result<(), ModeError> {
        // the plug's time ran out in the off time: the state says so
        if self.plug_vbus_mode == VbusMode::ForceOff {
            return Ok(());
        }
        let state = if supply_seen {
            self.apply_plug(&self.plug_vbus_mode)
        } else {
            self.apply(&self.plug_vbus_mode)
        };
        let above_rating = self.reading.vbus_in.to_f64() * 1e3 > f64::from(RATING_MV);
        self.plug_vbus = match &state {
            Ok(state) => *state,
            Err(ModeError::ReversePower { .. }) => VbusState::Tripped(GuardTrip::ReversePower),
            Err(_) if above_rating => VbusState::Tripped(GuardTrip::VbusAboveRating),
            Err(_) => VbusState::Tripped(GuardTrip::OverVoltage),
        };
        state.map(|_| ())
    }

    /// Starts the board from the plug alone, supplied with `mv` by the device there, then connects the computer the
    /// mock is always reached through: the board stays a sink on the plug until the device stops supplying.
    pub fn boot_from_plug(&mut self, mv: i32) {
        self.plug_vbus = VbusState::Off;
        self.plug_vbus_mode = VbusMode::ForceOff;
        self.put_away = None;
        self.off_after.clear();
        self.plug_supply_mv = mv;
        self.plug_pull = CcPull::Rp;
        self.set_plug_role(Role::Sink);
        self.plug_sink = PlugSink::new(Role::Sink);
        self.follow_supply();
    }

    /// The device on the plug supplies `mv` from now on, 0 for no supply. A switch that is on stays on.
    pub fn set_plug_supply(&mut self, mv: i32) {
        self.plug_supply_mv = mv;
        self.scene_refresh();
        self.follow_supply();
    }

    /// The board runs from the plug: nothing switches plug VBUS on.
    pub(crate) fn plug_is_sink(&self) -> bool {
        self.plug_sink.role() == Role::Sink
    }

    /// The firmware's ADC updates after a change of a supply, until its debounce is over.
    pub(crate) fn follow_supply(&mut self) {
        for _ in 0..DEBOUNCE_UPDATES {
            let plug_mv = self.vbus_plug_mv();
            let wanted = self.plug_sink.update(Levels {
                receptacle_mv: self.receptacle_mv(),
                plug_mv,
                plug_switch_on: self.plug_vbus == VbusState::On,
            });
            if self.pd_sink.update(plug_mv, wanted) == session::Change::Over {
                self.claims.release(Holder::Ucpd2);
            }
            if let Some(role) = wanted
                && !self.pd_sink_holds()
                && self.set_plug_role(role)
            {
                self.plug_sink.set_role(role);
            }
        }
    }

    /// The plug's CC as `role` has it; `false` when another function holds the pins.
    pub(crate) fn set_plug_role(&mut self, role: Role) -> bool {
        let cc = match role {
            Role::Sink => CcRole::Rd,
            Role::Released => CcRole::Off,
        };
        self.ucpd_role(UcpdPort::Ucpd2, cc).is_ok()
    }

    fn pin(&self, pin: McuPin) -> PinState {
        self.pins[port_index(pin.port)][pin.pin as usize & 15]
    }

    /// The pins as the rules see them (IDR left out).
    fn ports(&self) -> Ports {
        PORTS.map(|port| {
            let pins = &self.pins[port_index(port)];
            let field = |bits: u32, f: &dyn Fn(&PinState) -> u32| {
                pins.iter()
                    .enumerate()
                    .fold(0, |acc, (i, p)| acc | f(p) << (bits * i as u32))
            };
            Port {
                moder: field(2, &|p| p.moder as u32),
                otyper: field(1, &|p| p.open_drain as u32),
                ospeedr: field(2, &|p| p.speed as u32),
                pupdr: field(2, &|p| p.pull as u32),
                odr: field(1, &|p| p.output as u32),
                afrl: (0..8).fold(0, |acc, i| acc | (pins[i].af as u32) << (4 * i)),
                afrh: (8..16).fold(0, |acc, i| acc | (pins[i].af as u32) << (4 * (i - 8))),
            }
        })
    }

    /// The claim table the firmware has now: an SWD session and the PD source hold their pins while they run.
    fn claims_now(&self) -> Claims {
        let mut claims = self.claims;
        if self.swd_connected() && self.swd_session_port != SwdPort::Header {
            let _held = claims.claim(Holder::Swd);
        }
        if self.pd_holds_vbus() {
            let _held = claims.claim(Holder::PdSource);
        }
        claims
    }

    /// `pin_get`: a pin on the LQFP48.
    fn pin_get(&self, pin: McuPin) -> core::result::Result<PinState, Denied> {
        if pin.pin > 15 || !bonded(pin) {
            return Err(Denied::Invalid {
                arg: 0,
                reason: Cause::NotAPin,
            });
        }
        Ok(self.pin(pin))
    }

    /// `pin_set` / `pin_af` under the firmware's rules ([portwright_board::pins::check]).
    fn pin_change(
        &mut self,
        pin: McuPin,
        change: Change,
    ) -> core::result::Result<PinState, Denied> {
        self.pin_change_by(pin, change, None)
    }

    /// A GPIO bank's change of its pin `index`: the plug's in [sbu], the header's as the firmware's `pins::set_held`.
    /// The bank holds the pin's holder's pins while one of them is out of analog mode. H1 / H2 come from `uart[1]` for a change out of analog
    /// mode and go back to it once both are analog.
    pub(crate) fn bank_gpio_change(
        &mut self,
        bank: Bank,
        index: u32,
        mode: ww_gpio::Mode,
        pull: ww_gpio::Pull,
        level: Option<bool>,
    ) -> core::result::Result<(), CommonError<'static, Cause>> {
        let Some(p) = bank.pin(index) else {
            return Err(common_error(Denied::Invalid {
                arg: 0,
                reason: Cause::NoSuchPin,
            }));
        };
        let Some(mode) = portwright_board::gpio::pin_mode(mode, pull) else {
            return Err(CommonError::Unsupported);
        };
        if p.holder == Holder::PlugSbu {
            return self.set_plug_line(index as usize, mode, level);
        }
        let in_use = |h: Holder| common_error(Denied::InUse(h));
        let function = portwright_board::header::function(&self.claims);
        if p.holder == Holder::HeaderGpioH1H2 && mode != PinMode::Analog {
            // the firmware stops `uart[1]` first, which leaves both pins analog
            portwright_board::header::take(&mut self.claims, p.holder).map_err(in_use)?;
            self.header_bus_follows(Some(function));
        }
        let held_before = self.claims.holder(p.mcu) == Some(p.holder);
        self.claims_now().claim(p.holder).map_err(in_use)?;
        self.claims.claim(p.holder).map_err(in_use)?;
        let result = self.pin_change_by(p.mcu, Change::Mode { mode, level }, Some(p.holder));
        if portwright_board::gpio::idle(p.holder, &self.ports())
            || (!held_before && result.is_err())
        {
            portwright_board::header::let_go(&mut self.claims, p.holder);
            self.header_bus_follows(Some(HeaderFunction::Gpio));
        }
        result.map(|_| ()).map_err(common_error)
    }

    /// H1 / H2's registers as their function sets them up once it changed from `before` (`None`: at boot): USART5
    /// (AF3) for `uart[1]`, I2C3 (AF6, open drain) for `i2c[1]`, push-pull outputs, low, for SWD, both analog when the GPIO bank has just taken them,
    /// as the firmware's `uart[1]` leaves them when it stops.
    pub(crate) fn header_bus_follows(&mut self, before: Option<HeaderFunction>) {
        let now = portwright_board::header::function(&self.claims);
        if before == Some(now) {
            return;
        }
        for p in [portwright_board::header::H1, portwright_board::header::H2] {
            let pin = &mut self.pins[port_index(p.port)][p.pin as usize];
            pin.pull = 0;
            (pin.moder, pin.af, pin.open_drain) = match now {
                HeaderFunction::Uart => (MODE_ALTERNATE, 3, false),
                HeaderFunction::I2c => (MODE_ALTERNATE, 6, true),
                HeaderFunction::Swd => (MODE_OUTPUT, 0, false),
                _ => (MODE_ANALOG, 0, false),
            };
            if now == HeaderFunction::Swd {
                pin.output = false;
            }
            // the UART's TX idles high
            pin.input = now == HeaderFunction::Uart && p == portwright_board::header::H1;
        }
    }

    fn pin_change_by(
        &mut self,
        pin: McuPin,
        change: Change,
        by: Option<Holder>,
    ) -> core::result::Result<PinState, Denied> {
        let write = check_by(pin, change, &self.claims_now(), &self.ports(), by)?;
        Ok(self.write_pin(pin, &write))
    }

    fn write_pin(&mut self, pin: McuPin, write: &PinWrite) -> PinState {
        let mut ports = self.ports();
        let port = port_index(pin.port);
        write.apply(pin.pin, &mut ports[port]);
        let input = self.pins[port].map(|p| p.input);
        self.pins[port] = pins_of(&ports)[port];
        for (p, was) in self.pins[port].iter_mut().zip(input) {
            p.input = was;
        }
        let state = &mut self.pins[port][pin.pin as usize];
        // what the pin reads: an output its level, a pulled input its pull; a floating one keeps what it read
        state.input = match (state.moder, state.pull) {
            (MODE_OUTPUT, _) => state.output,
            (MODE_INPUT, 1) => true,
            (MODE_INPUT, 2) | (MODE_ANALOG, _) => false,
            _ => state.input,
        };
        *state
    }

    fn dump(&self) -> Vec<PortRegs> {
        let ports = self.ports();
        PORTS
            .iter()
            .map(|&port| {
                let r = &ports[port_index(port)];
                let idr = self.pins[port_index(port)]
                    .iter()
                    .enumerate()
                    .fold(0, |acc, (i, p)| acc | (p.input as u32) << i);
                PortRegs {
                    port,
                    moder: r.moder,
                    otyper: r.otyper,
                    ospeedr: r.ospeedr,
                    pupdr: r.pupdr,
                    idr,
                    odr: r.odr,
                    afrl: r.afrl,
                    afrh: r.afrh,
                }
            })
            .collect()
    }

    /// The pins as captured at boot: every one at reset, IDR 0.
    fn reset_dump() -> Vec<PortRegs> {
        let reset = reset_state();
        PORTS
            .iter()
            .map(|&port| {
                let r = &reset[port_index(port)];
                PortRegs {
                    port,
                    moder: r.moder,
                    otyper: r.otyper,
                    ospeedr: r.ospeedr,
                    pupdr: r.pupdr,
                    idr: 0,
                    odr: r.odr,
                    afrl: r.afrl,
                    afrh: r.afrh,
                }
            })
            .collect()
    }

    /// `reg_read`: GPIOA..F from the pin model, every other word its own address.
    fn reg(&self, addr: u32) -> u32 {
        if !(0x5000_0000..0x5000_1800).contains(&addr) {
            return addr;
        }
        let dump = self.dump();
        let r = &dump[((addr - 0x5000_0000) / 0x400) as usize];
        match addr & 0x3FF {
            0x00 => r.moder,
            0x04 => r.otyper,
            0x08 => r.ospeedr,
            0x0C => r.pupdr,
            0x10 => r.idr,
            0x14 => r.odr,
            0x20 => r.afrl,
            0x24 => r.afrh,
            _ => 0,
        }
    }

    /// The UCPD_CR bits of the role `debug.ucpd_role` set.
    fn role_cr(&self, port: UcpdPort) -> u32 {
        role_fields(port, self.ucpd_role[port as usize]).map_or(0, |f| f.cr())
    }

    /// The plug's: what has its CC, else the Rp that follows its VBUS (FW-74).
    fn plug_cr(&self) -> u32 {
        if self.swd_drives_cc() {
            return ucpd::DEBUG_ACCESSORY_CR;
        }
        if let Ok(Some(offer)) = Offer::from_setting(&self.pd_source) {
            return ucpd::source_cr(offer.rp());
        }
        ucpd::plug_cr(&self.claims_now(), self.gives_plug_vbus())
            .unwrap_or_else(|| self.role_cr(UcpdPort::Ucpd2))
    }

    /// The board gives the plug VBUS, from the receptacle.
    pub(crate) fn gives_plug_vbus(&self) -> bool {
        self.plug_sink.gives_vbus(self.plug_vbus == VbusState::On)
    }

    /// The CC role the plug shows now, its own Rp included.
    pub fn plug_cc_role(&self) -> CcRole {
        ucpd::role_of(self.plug_cr()).unwrap_or(CcRole::Off)
    }

    /// TYPEC_VSTATE of the plug's A5: the level the device's pull gives with the board's own (RM0444, table 248).
    fn plug_vstate(&self) -> u8 {
        let charger = self.charger.as_ref().map(|c| charger::rp_vstate(c.rp));
        let rp = charger.filter(|vstate| *vstate != 0);
        let pull = if rp.is_some() {
            CcPull::Rp
        } else {
            self.plug_pull
        };
        match (self.plug_cc_role(), pull) {
            (CcRole::Off, _) => 0,
            (CcRole::Rd, CcPull::Rp) => rp.unwrap_or(1),
            (CcRole::Rd, _) | (_, CcPull::Ra) => 0,
            (_, CcPull::Rd) => 1,
            _ => 2,
        }
    }

    /// `plug.cc` as the firmware answers it once the line has settled (API-90).
    pub(crate) fn plug_cc(&self) -> CcState {
        let seen = Look::new(self.plug_cr(), u32::from(self.plug_vstate()) << 18).state();
        self.faults.plug_cc.unwrap_or(seen)
    }

    fn ucpd(&self, port: UcpdPort) -> UcpdState {
        // the UCPD_CR bits the firmware writes
        let cr = match port {
            UcpdPort::Ucpd2 => self.plug_cr(),
            UcpdPort::Ucpd1 => self.role_cr(port),
        };
        let [cc1, cc2] = match port {
            UcpdPort::Ucpd1 => self.outside.ucpd1,
            UcpdPort::Ucpd2 => [0, self.plug_vstate()],
        };
        UcpdState {
            cr,
            sr: 0,
            cc1,
            cc2,
        }
    }

    /// `ucpd_role`: refused as on the firmware (UCPD1 stays `Rd`), the CC pins claimed while a role is on.
    fn ucpd_role(
        &mut self,
        port: UcpdPort,
        role: CcRole,
    ) -> core::result::Result<UcpdState, Denied> {
        let fields = role_fields(port, role)?;
        let holder = ucpd::holder(port);
        if port == UcpdPort::Ucpd2
            && let Some(by) = ucpd::ucpd2_driver(&self.claims_now())
        {
            return Err(Denied::InUse(by));
        }
        if fields.enabled() {
            // against what holds pins now, an SWD session included
            self.claims_now().claim(holder).map_err(Denied::InUse)?;
            self.claims.claim(holder).map_err(Denied::InUse)?;
        } else {
            self.claims.release(holder);
        }
        self.ucpd_role[port as usize] = role;
        Ok(self.ucpd(port))
    }
}

/// The API error of a refused change, as the firmware answers it.
fn denied(d: Denied) -> wire_weaver::Error<'static, DebugError, Cause> {
    wire_weaver::Error::Common(common_error(d))
}

/// The common error of a refused pin change, also `gpio[]`'s.
pub(crate) fn common_error(d: Denied) -> CommonError<'static, Cause> {
    match d {
        Denied::Invalid { arg, reason } => CommonError::InvalidArgument {
            arg: ww_si::Index::new(arg),
            reason: Detail::Typed(reason),
        },
        Denied::Refused(reason) => CommonError::Refused {
            reason: Detail::Typed(reason),
        },
        Denied::InUse(holder) => CommonError::InUse {
            by: Detail::Typed(holder.cause()),
        },
    }
}

/// The holder the firmware's claim table has on the SBU pins for `function`, `None` while they are free.
pub(crate) fn sbu_holder(function: SbuFunction) -> Option<Holder> {
    match function {
        SbuFunction::Off => None,
        SbuFunction::Swd => Some(Holder::Swd),
        SbuFunction::Uart { .. } => Some(Holder::SbuUart),
        SbuFunction::Usb => Some(Holder::SbuUsb),
        SbuFunction::I2c => Some(Holder::SbuI2c),
        SbuFunction::Can => Some(Holder::PlugCan),
        SbuFunction::Gpio | SbuFunction::Unknown(_) => Some(Holder::PlugSbu),
    }
}

/// Pins of the rules' register view, IDR 0.
fn pins_of(ports: &Ports) -> [[PinState; 16]; 6] {
    core::array::from_fn(|port| {
        let r = &ports[port];
        core::array::from_fn(|pin| {
            let pin = pin as u8;
            PinState {
                moder: r.mode(pin),
                open_drain: r.open_drain(pin),
                speed: r.speed(pin),
                pull: r.pull(pin),
                af: r.af(pin),
                input: false,
                output: r.output(pin),
            }
        })
    })
}

/// `max_voltage` of a mode in volts, 0 for `ForceOff`.
fn max_voltage(mode: &VbusMode) -> f64 {
    match mode {
        VbusMode::ForceOn { max_voltage } | VbusMode::Auto { max_voltage, .. } => {
            max_voltage.to_f64()
        }
        _ => 0.0,
    }
}

/// The highest `max_current` of an `Auto` mode in mA, the firmware's constant (FW-90).
pub use portwright_board::power::MAX_CURRENT_MA;

/// The firmware refuses a limit no USB source gives (above 21 V, below 0); the mock also refuses a `max_current`
/// above [MAX_CURRENT_MA] (FW-90) and a `trip_delay` above 1 s (FW-114).
fn check_mode(mode: &VbusMode) -> core::result::Result<(), ModeError> {
    match mode {
        VbusMode::ForceOff => Ok(()),
        VbusMode::Auto { max_current, .. }
            if max_current.to_f64() * 1000.0 > f64::from(MAX_CURRENT_MA) =>
        {
            Err(ModeError::CurrentAbove)
        }
        VbusMode::Auto { trip_delay, .. } if delay_us(trip_delay.value).is_none() => {
            Err(ModeError::TripDelayAbove)
        }
        VbusMode::ForceOn { .. } | VbusMode::Auto { .. }
            if (0.0..=21.0).contains(&max_voltage(mode)) =>
        {
            Ok(())
        }
        VbusMode::ForceOn { .. } | VbusMode::Auto { .. } if max_voltage(mode) > 21.0 => {
            Err(ModeError::VoltageAbove)
        }
        _ => Err(ModeError::Invalid),
    }
}

/// `mode` as an older firmware reads it ([BoardFaults::trip_delay_skipped]).
fn without_trip_delay(mut mode: VbusMode) -> VbusMode {
    if let VbusMode::Auto { trip_delay, .. } = &mut mode {
        *trip_delay = ww_si::Millis::new(0);
    }
    mode
}

fn check_window(window: Second) -> core::result::Result<(), MeterError> {
    if (0.001..=1.0).contains(&window.to_f64()) {
        Ok(())
    } else {
        Err(MeterError::WindowRange {
            min: ww_si::Micros::new(1_000),
            max: ww_si::Micros::new(1_000_000),
        })
    }
}

type Job = Box<dyn FnOnce(&mut MockServer) + Send>;

/// A running mock in [RUNNING]. Weak: a dropped [MockDevice] still stops its thread, and its entry no longer
/// upgrades.
struct Running {
    jobs: mpsc::WeakUnboundedSender<Job>,
    pacer: pace::Pacer,
}

/// The running mocks by path, as USB lists the dongles on a bus: for the host side's view of USB devices
/// ([wait_listed]), for a firmware update that puts the simulated ROM bootloader in a mock's place (CLI-60) and for
/// the host's receivers that move the scene clock ([pacer]).
static RUNNING: std::sync::Mutex<std::collections::BTreeMap<String, Running>> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());

/// The mock running under `path`, `None` when none does.
pub fn running(path: &str) -> Option<MockHandle> {
    let running = RUNNING.lock().expect("the registry is not poisoned");
    running.get(path)?.jobs.upgrade().map(MockHandle)
}

/// How a host's receivers move the scene clock of the mock under `path` (CORE-20), `None` when none runs there.
pub fn pacer(path: &str) -> Option<pace::Pacer> {
    let running = RUNNING.lock().expect("the registry is not poisoned");
    let entry = running.get(path)?;
    entry.jobs.upgrade()?;
    Some(entry.pacer.clone())
}

/// A running mock reached by its path, for what a host side simulates around it.
#[derive(Clone, Debug)]
pub struct MockHandle(mpsc::UnboundedSender<Job>);

impl MockHandle {
    /// Runs `f` on the mock's state, as [MockDevice::with].
    pub async fn with<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut MockState) -> R + Send + 'static,
    ) -> R {
        run_job(&self.0, f).await
    }

    /// Runs `f` on the mock's state and waits for it, from a thread outside any async runtime; `None` once the mock
    /// stopped.
    pub fn with_blocking<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut MockState) -> R + Send + 'static,
    ) -> Option<R> {
        let (done, result) = std::sync::mpsc::channel();
        let job: Job = Box::new(move |server| {
            let r = f(&mut server.state);
            server.state.scene_refresh();
            server.mark_all_changed();
            _ = done.send(r);
        });
        self.0.send(job).ok()?;
        result.recv().ok()
    }

    /// The `portwright_api` version the mock's USB descriptors would carry: another line's until an update moves the
    /// mock to this line, as a dongle's descriptors follow its firmware.
    pub async fn api_version(&self) -> String {
        run_server_job(&self.0, |server| {
            let api = match &server.relink {
                Some((line, _)) => line.api(),
                None => portwright_api::PORTWRIGHT_API_FULL_GID,
            };
            portwright_api_host::line::triplet(api.version)
        })
        .await
    }

    /// The board the mock's USB descriptors would name, `b153b`. A firmware of the line before names none.
    pub async fn usb_board(&self) -> Option<String> {
        run_server_job(&self.0, |server| match &server.relink {
            Some((OtherLine::Previous, _)) => None,
            _ => server.state.usb_board().map(|b| b.as_str().to_owned()),
        })
        .await
    }

    /// The firmware `version` and `variant` the ROM wrote starts. A mock on another wire line moves to this line's
    /// server: its link is registered before this returns, so the host that looks for the dongle next finds the new firmware.
    pub async fn boot(&self, version: [u32; 3], variant: FirmwareVariant) {
        run_server_job(&self.0, move |server| {
            server.state.firmware_version = version;
            server.state.firmware_variant = variant;
            server.state.firmware_release = true;
            if let Some((_, path)) = server.relink.take() {
                server.next_link = Some(in_process::device(&path, MAX_MESSAGE_LEN));
            }
        })
        .await;
    }
}

async fn run_job<R: Send + 'static>(
    jobs: &mpsc::UnboundedSender<Job>,
    f: impl FnOnce(&mut MockState) -> R + Send + 'static,
) -> R {
    run_server_job(jobs, move |server| f(&mut server.state)).await
}

async fn run_server_job<R: Send + 'static>(
    jobs: &mpsc::UnboundedSender<Job>,
    f: impl FnOnce(&mut MockServer) -> R + Send + 'static,
) -> R {
    let (done, result) = oneshot::channel();
    let job: Job = Box::new(move |server| {
        let r = f(server);
        server.state.scene_refresh();
        server.mark_all_changed();
        _ = done.send(r);
    });
    jobs.send(job)
        .expect("the mock's thread runs while MockDevice lives");
    result
        .await
        .expect("the mock's thread runs while MockDevice lives")
}

/// Waits in the scene of the mock at `path` until the host would list the USB device `device`, at most
/// `timeout`, on the scene clock (CLI-26): `Some(None)` when it isn't listed by then, `None` when no mock runs at
/// `path`.
pub async fn wait_listed(
    path: &str,
    device: wire_weaver_client::UsbId,
    timeout: std::time::Duration,
) -> Option<Option<std::time::Duration>> {
    let jobs = RUNNING
        .lock()
        .expect("the registry is not poisoned")
        .get(path)
        .and_then(|r| r.jobs.upgrade())?;
    let timeout_us = u64::try_from(timeout.as_micros()).unwrap_or(u64::MAX);
    let (done, result) = oneshot::channel();
    let job: Job = Box::new(move |server| {
        let listed = server.state.scene_wait_listed(device, timeout_us);
        server.scene_shown();
        server.mark_all_changed();
        _ = done.send(listed.map(std::time::Duration::from_micros));
    });
    jobs.send(job).ok()?;
    result.await.ok()
}

/// A running mock dongle, stopped when dropped. Each needs its own `path` (one per test).
pub struct MockDevice {
    path: String,
    jobs: mpsc::UnboundedSender<Job>,
    /// Keeps the host's asks open while the mock lives; [RUNNING] holds them weak.
    asks: mpsc::UnboundedSender<pace::Ask>,
    drop_requests: Arc<AtomicBool>,
    /// The scene clock when the mock last sent a reading or a log line, in µs.
    sent_us: Arc<AtomicU64>,
}

impl MockDevice {
    /// Starts a mock in the state of a dongle at boot ([MockState::default]).
    pub fn start(path: &str) -> MockDevice {
        MockDevice::start_with(path, MockState::default())
    }

    /// Starts a mock in `state`, on a thread of its own.
    pub fn start_with(path: &str, state: MockState) -> MockDevice {
        MockDevice::start_as(path, state, server::api_impl::image_facts())
    }

    /// Starts a mock with `scene` on its receptacle ([scene::Scene::state]).
    pub fn start_scene(path: &str, scene: scene::Scene) -> MockDevice {
        MockDevice::start_with(path, scene.state())
    }

    /// Starts a mock that says what a firmware built without the feature `meter-samples` says when a host connects.
    pub fn start_without_samples(path: &str) -> MockDevice {
        let facts = wire_weaver::ww_version::ImageFacts {
            no_observe_samples: true,
        };
        MockDevice::start_as(path, MockState::default(), facts)
    }

    /// Starts a mock whose firmware is on another wire line of `portwright_api` (CLI-66), with only what a firmware
    /// update calls, of `state`. This host's client is refused at link setup; a firmware update brings the mock to
    /// this line, as it does a dongle.
    pub fn start_other_line(path: &str, state: MockState, line: OtherLine) -> MockDevice {
        MockDevice::spawn(path, state, Serve::OtherLine(line))
    }

    /// Starts a mock whose firmware speaks another version of WireWeaver's own protocol, of `state`: every client of
    /// this build, a dynamic one too, is refused at link setup.
    pub fn start_other_protocol(
        path: &str,
        state: MockState,
        protocol: OtherProtocol,
    ) -> MockDevice {
        MockDevice::spawn(path, state, Serve::OtherProtocol(protocol))
    }

    fn start_as(
        path: &str,
        state: MockState,
        image_facts: wire_weaver::ww_version::ImageFacts,
    ) -> MockDevice {
        MockDevice::spawn(path, state, Serve::ThisLine(image_facts))
    }

    /// Starts the mock's thread.
    fn spawn(path: &str, state: MockState, serve_first: Serve) -> MockDevice {
        let (jobs, mut job_rx) = mpsc::unbounded_channel::<Job>();
        let (asks, mut ask_rx) = mpsc::unbounded_channel::<pace::Ask>();
        let sent = pace::SentCount::default();
        RUNNING
            .lock()
            .expect("the registry is not poisoned")
            .insert(
                path.to_owned(),
                Running {
                    jobs: jobs.downgrade(),
                    pacer: pace::Pacer {
                        asks: asks.downgrade(),
                        sent: sent.clone(),
                    },
                },
            );
        let drop_requests = Arc::new(AtomicBool::new(false));
        // registered before the thread runs, so a connect right after start finds it
        let link = in_process::device(path, MAX_MESSAGE_LEN);
        let mut server = MockServer::new(state);
        if let Serve::OtherLine(line) = serve_first {
            server.relink = Some((line, path.to_owned()));
        }
        let sent_us = server.sent_us.clone();
        let backend_drop = drop_requests.clone();
        std::thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(async move {
                let (link, server, image_facts) = match serve_first {
                    Serve::ThisLine(facts) => (link, server, facts),
                    Serve::OtherLine(line) => {
                        match serve_other_line(line, link, server, &mut job_rx, &mut ask_rx).await {
                            Some((link, server)) => (link, server, server::api_impl::image_facts()),
                            None => return, // MockDevice dropped
                        }
                    }
                    Serve::OtherProtocol(protocol) => {
                        let (jobs, asks) = (&mut job_rx, &mut ask_rx);
                        return other_protocol::serve(protocol, link, server, jobs, asks).await;
                    }
                };
                let backend = Backend {
                    sent_us: server.sent_us.clone(),
                    server,
                    drop_requests: backend_drop,
                    sent,
                };
                serve(link, image_facts, backend, job_rx, ask_rx).await;
            });
        });
        MockDevice {
            path: path.to_string(),
            jobs,
            asks,
            drop_requests,
            sent_us,
        }
    }

    /// The path the mock is registered under: what a client connects to in process.
    pub fn path(&self) -> &str {
        &self.path
    }

    /// The running mock, for what outlives this borrow. It does not keep the mock's name on the bus.
    pub fn handle(&self) -> MockHandle {
        MockHandle(self.jobs.clone())
    }

    /// Moves the mock's clock on by `by`, and the scene with it, as if the bench sat that long.
    pub async fn advance(&self, by: std::time::Duration) {
        let us = u64::try_from(by.as_micros()).unwrap_or(u64::MAX);
        self.with(move |s| {
            s.scene_advance(us);
            // nobody listens while the bench sits: what the board prints meanwhile is lost, as on a wire
            if let Some(scene) = &mut s.scene {
                scene.log_sent += scene.log_due().len();
                scene.log_sent += scene.node_log_due().len();
            }
        })
        .await;
    }

    /// Moves the clock on by `by` and sends a connected host what it observes or has open, as it comes due. For a host
    /// that does not pace the clock as `portwright_core::Dongle` does, such as a generic client that asks by path: it gets a change only
    /// from a call of this, with a `by` of zero what is due now. Answers whether anything went out.
    pub async fn play(&self, by: std::time::Duration) -> bool {
        let us = u64::try_from(by.as_micros()).unwrap_or(u64::MAX);
        let (done, asked) = tokio::sync::oneshot::channel();
        let until = pace::Until::Span { us };
        if self.asks.send(pace::Ask { until, done }).is_err() {
            return false;
        }
        asked.await == Ok(pace::Asked::Sent)
    }

    /// Sets the computer's VBUS at no load to `volts` (nothing without a scene), as a charger on the host port does
    /// when it changes its voltage. The scene then moves on by one update of the plug's guard, about the time such a
    /// change takes, so the guard has seen the new VBUS_IN.
    pub async fn set_host_vbus(&self, volts: f64) {
        self.with(move |s| {
            if let Some(scene) = &mut s.scene {
                scene.source_v = volts;
                s.scene_advance(scene::GUARD_UPDATE_US);
                s.follow_supply();
            }
        })
        .await;
    }

    /// The scene clock in µs, `None` without a scene. It stops where the host took its last event (CORE-20).
    pub async fn scene_clock(&self) -> Option<u64> {
        self.with(|s| s.scene.as_ref().map(|sc| sc.now_us)).await
    }

    /// The scene clock when the mock last sent a reading, a log line, or the answer to a call that moved the clock,
    /// in µs; 0 before the first. The mock stores
    /// it before the message leaves, so a host that prints what it got reads a time no earlier than that message's,
    /// and later only once the next message is out: a test stamps output with it as the host prints.
    pub fn scene_sent_us(&self) -> u64 {
        self.sent_us.load(Ordering::Acquire)
    }

    /// Runs `f` on the mock's state in its thread and returns what it returns. Observed properties are marked
    /// changed afterwards, so observers see what `f` did.
    pub async fn with<R: Send + 'static>(
        &self,
        f: impl FnOnce(&mut MockState) -> R + Send + 'static,
    ) -> R {
        run_job(&self.jobs, f).await
    }

    /// A copy of the state.
    pub async fn state(&self) -> MockState {
        self.with(|s| s.clone()).await
    }

    /// From now on ignore every request without an answer, as a stuck device.
    pub fn drop_requests(&self, drop: bool) {
        self.drop_requests.store(drop, Ordering::Relaxed);
    }
}

/// What a mock serves when it starts.
enum Serve {
    /// This line's `PortwrightApi`, of a firmware image that says these facts.
    ThisLine(wire_weaver::ww_version::ImageFacts),
    /// Another line's, until an update.
    OtherLine(OtherLine),
    /// Nothing: its protocol is not this build's.
    OtherProtocol(OtherProtocol),
}

/// The two halves of an in-process device link.
type Link = (in_process::DeviceTx, in_process::DeviceRx);

/// Serves this line's `PortwrightApi` on `link` until the [MockDevice] is dropped.
async fn serve(
    (tx, rx): Link,
    image_facts: wire_weaver::ww_version::ImageFacts,
    mut backend: Backend,
    mut job_rx: mpsc::UnboundedReceiver<Job>,
    mut ask_rx: mpsc::UnboundedReceiver<pace::Ask>,
) {
    let mut scratch = [0u8; MAX_MESSAGE_LEN];
    let mut event_scratch = [0u8; MAX_MESSAGE_LEN];
    let mut observe_buf = [0u8; OBSERVE_BUF_LEN];
    let mut observe_scratch = Box::new(ObserveScratch::new());
    let config = ww_device::LinkConfig::new(
        PORTWRIGHT_API_FULL_GID,
        portwright_api::PORTWRIGHT_API_WIRE_VERSION,
        server::api_impl::api_hash(),
        image_facts,
        ww_client_server::COMPACT_VERSION,
    );
    let clock = TokioClock::new();
    let mut server =
        ww_device::Server::new(config, tx, rx, clock, &mut scratch, &mut event_scratch);
    loop {
        tokio::select! {
            biased;
            job = job_rx.recv() => match job {
                Some(job) => {
                    job(&mut backend.server);
                    let mut sink = server.sink();
                    backend.server.send_input_events(&mut sink, &backend.sent).await;
                    backend.server.send_pin_changes(&mut sink, &backend.sent).await;
                    let mut out = pace::Counting {
                        inner: &mut sink,
                        count: &backend.sent,
                        sent: false,
                        sent_us: &backend.sent_us,
                        scene_us: backend.server.state.scene.as_ref().map(|scene| scene.now_us),
                    };
                    backend.server.send_serial_copies(&mut out).await;
                    backend.server.send_can(&mut out).await;
                }
                None => break, // MockDevice dropped
            },
            ready = server.wait() => {
                let event = server.handle(ready, &mut backend).await.map(|e| e.event);
                if let Some(ww_device::LinkEvent::Down(_)) = event {
                    backend.server.observe.reset();
                    backend.server.uart_rx.detach();
                    backend.server.pd_log.detach();
                    backend.server.inputs_events_stream.detach();
                    backend.server.plug_rx.detach();
                    backend.server.plug_monitor.detach();
                    backend.server.can.detach();
                    backend.server.detach_pin_events();
                }
                let mut sink = server.sink();
                backend.server.send_pin_changes(&mut sink, &backend.sent).await;
            }
            Some(ask) = ask_rx.recv() => {
                let is_raced = |seen| backend.sent.get() != seen;
                let asked = if matches!(ask.until, pace::Until::Event { seen } if is_raced(seen)) {
                    pace::Asked::Raced
                } else if server.is_up() {
                    let mut sink = server.sink();
                    let mut out = pace::Counting {
                        inner: &mut sink,
                        count: &backend.sent,
                        sent: false,
                        sent_us: &backend.sent_us,
                        scene_us: None,
                    };
                    let (buf, scratch) = (&mut observe_buf, &mut observe_scratch);
                    match ask.until {
                        pace::Until::Event { .. } => backend.server.ask(&mut out, buf, scratch).await,
                        pace::Until::Span { us } => backend.server.play(us, &mut out, buf, scratch).await,
                    }
                } else {
                    pace::Asked::Nothing
                };
                _ = ask.done.send(asked);
            }
        }
    }
}

/// Serves the update calls of another wire line on `link` (CLI-66) until the ROM boots an image of this line,
/// then hands over the link registered for it and the state; `None` when the [MockDevice] is dropped first.
async fn serve_other_line(
    line: OtherLine,
    link: Link,
    server: MockServer,
    job_rx: &mut mpsc::UnboundedReceiver<Job>,
    ask_rx: &mut mpsc::UnboundedReceiver<pace::Ask>,
) -> Option<(Link, MockServer)> {
    use other_line::{after, before};
    let config = |hash, facts| {
        ww_device::LinkConfig::new(
            line.api(),
            line.wire(),
            hash,
            facts,
            ww_client_server::COMPACT_VERSION,
        )
    };
    let api = line.api();
    match line {
        OtherLine::Previous => {
            let config = config(
                before::api_impl::api_hash(),
                before::api_impl::image_facts(),
            );
            let server = before::UpdateServer { inner: server };
            let backend = before::OtherBackend { api, server };
            serve_line(config, link, backend, job_rx, ask_rx).await
        }
        OtherLine::Next => {
            let config = config(after::api_impl::api_hash(), after::api_impl::image_facts());
            let server = after::UpdateServer { inner: server };
            let backend = after::OtherBackend { api, server };
            serve_line(config, link, backend, job_rx, ask_rx).await
        }
    }
}

async fn serve_line(
    config: ww_device::LinkConfig<'_>,
    (tx, rx): Link,
    mut backend: impl other_line::LineBackend,
    job_rx: &mut mpsc::UnboundedReceiver<Job>,
    ask_rx: &mut mpsc::UnboundedReceiver<pace::Ask>,
) -> Option<(Link, MockServer)> {
    let mut scratch = [0u8; MAX_MESSAGE_LEN];
    let mut event_scratch = [0u8; MAX_MESSAGE_LEN];
    let mut link = ww_device::Server::new(
        config,
        tx,
        rx,
        TokioClock::new(),
        &mut scratch,
        &mut event_scratch,
    );
    loop {
        tokio::select! {
            ready = link.wait() => {
                link.handle(ready, &mut backend).await;
            }
            // the other line's client has no paced receivers: nothing comes this way
            Some(ask) = ask_rx.recv() => {
                _ = ask.done.send(pace::Asked::Nothing);
            }
            job = job_rx.recv() => {
                let job = job?;
                job(backend.mock());
                if let Some(next) = backend.mock().next_link.take() {
                    drop(link);
                    return Some((next, backend.into_mock()));
                }
            }
        }
    }
}

struct Backend {
    server: MockServer,
    drop_requests: Arc<AtomicBool>,
    /// Events sent, for the host's asks.
    sent: pace::SentCount,
    /// [MockServer::sent_us]
    sent_us: Arc<AtomicU64>,
}

impl WireWeaverAsyncApiBackend for Backend {
    type Medium = ();
    type Lock = wire_weaver::CriticalSectionRawMutex;

    async fn process_bytes<'a>(
        &mut self,
        origin: &wire_weaver::CallContext,
        out: &mut wire_weaver::EventQueue<'_, Self::Lock>,
        medium: (),
        data: &[u8],
        scratch: &'a mut [u8],
    ) -> core::result::Result<&'a [u8], ShrinkWrapError> {
        if self.drop_requests.load(Ordering::Relaxed) {
            return Ok(&[]);
        }
        let mut out = pace::Counting {
            inner: out,
            count: &self.sent,
            sent: false,
            sent_us: &self.sent_us,
            scene_us: self.server.state.scene.as_ref().map(|scene| scene.now_us),
        };
        let answer = self
            .server
            .process_request_from(
                origin,
                &numbers::as_firmware_reads(data),
                scratch,
                &mut out,
                medium,
            )
            .await;
        self.server.mark_plug_cc();
        answer
    }

    fn version(&self) -> wire_weaver::ww_version::FullVersion<'_> {
        PORTWRIGHT_API_FULL_GID
    }
}

#[cfg(test)]
mod usb_text_tests {
    use super::MockState;
    use super::server::api_impl::API_ID;
    use wire_weaver::api_id::{USB_STRING_MAX_CHARS, parse, with_board};
    use ww_user_info::MAX_NAME_LEN;

    /// The firmware's own call (`fw/portwright/src/ww/mod.rs`, `start`), its buffer size included.
    fn usb_text<'b>(state: &MockState, label: &str, buf: &'b mut [u8; 256]) -> &'b str {
        with_board(API_ID, state.usb_board(), label, buf)
    }

    #[test]
    fn the_usb_text_has_the_board_and_the_longest_label() {
        let label = "L".repeat(MAX_NAME_LEN.get() as usize);
        let mut buf = [0; 256];
        let text = usb_text(&MockState::default(), &label, &mut buf);
        assert_eq!(text, format!("{API_ID} b=b153b l={label}"));
        assert!(text.encode_utf16().count() <= USB_STRING_MAX_CHARS);
        let id = parse(text).unwrap();
        assert_eq!((id.board, id.label), (Some("b153b"), Some(label.as_str())));
    }

    #[test]
    fn without_a_revision_the_usb_text_names_no_board() {
        let state = MockState {
            revision: String::new(),
            ..MockState::default()
        };
        assert_eq!(usb_text(&state, "", &mut [0; 256]), API_ID);
    }
}
