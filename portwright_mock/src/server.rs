//! The mock's handlers: `PortwrightApi` served from [MockState], generated from `ww api scaffold portwright_api --alloc
//! --use-async --server MockServer`. What it models is in [super]; items it doesn't model answer `Unimplemented`, as
//! a firmware that doesn't have them yet.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use portwright_api::*;
use wire_weaver::CommonError;
use wire_weaver::prelude::*;
use ww_board_info::{BoardSummary, RevisionSource};
use ww_firmware_info::{BuildProfile, FirmwareSummary, Version};

use super::scene::GUARD_UPDATE_US;
use super::{
    FirmwareVariant, MockSettings, MockState, PlugUart, Supply, VioFault, check_mode, check_window,
    common_error, denied, sbu_holder, without_trip_delay,
};
use portwright_board::calibration::{self, Calibration};
use portwright_board::crash::test_image;
use portwright_board::gpio::Bank;
use portwright_board::i2c::{self as i2c_rules, Bus as I2cBus, Reject as I2cReject};
use portwright_board::pins::{Change, Denied, HUB_REG_STATUS_COMMAND, Holder, check_reg_read};
use portwright_board::power::{CYCLE_OFF_RANGE_US, CycleError, PULSE_OFF_RANGE_US, Refusal};
use portwright_board::rx_pool::Port;
use portwright_board::shortcut::Action;

/// Bytes each `uart[].tx` accepts ahead, as the firmware's (`fw/portwright/src/uart.rs`)
pub(crate) const UART_TX_BUF: u32 = 2048;
/// Longest break `uart[0]` sends, as the firmware's (`portwright_board::sbu::BREAK_MS_MAX`)
const BREAK_MS_MAX: u32 = portwright_board::sbu::BREAK_MS_MAX;

/// The mock device's server: [MockState] plus what the generated code needs.
pub struct MockServer {
    /// The modelled dongle, changed by handlers and by [super::MockDevice::with].
    pub state: MockState,
    /// State of the reliable stream `device_log_frames` (never opened: `Unimplemented`)
    pub device_log_frames_stream: ww_stream::tx::Reliable<ww_stream::store::RamRing<4096>>,
    /// `inputs.events`
    pub inputs_events_stream: ww_stream::tx::Counted,
    /// Counted streams this mock never opens (`Unimplemented`)
    pub unopened: ww_stream::tx::Counted,
    /// `uart[].tx` credit: each takes [UART_TX_BUF] bytes, and `uart[1]` (the header, as in the firmware)
    /// loops them back to its `rx` stream at once
    pub uart_tx_credit: [ww_stream::sink::SinkCredit; 2],
    /// `uart[1].rx`
    pub uart_rx: ww_stream::tx::Counted,
    /// The root `pd_log`
    pub pd_log: ww_stream::tx::Counted,
    /// `uart[0].rx`
    pub plug_rx: ww_stream::tx::Counted,
    /// `uart[0].monitor`
    pub plug_monitor: ww_stream::tx::Counted,
    /// What `uart[]` received and the host has not got yet
    pub(crate) rx_queue: super::uart_rx::RxQueue,
    /// `gpio[].pin[].event`, by [portwright_board::pin_events::index]
    pub(crate) pin_streams: [ww_stream::tx::Counted; portwright_board::pin_events::LINES],
    /// The streams of `can[]`
    pub(crate) can: super::can::CanStreams,
    /// `plug.cc` as the observers know it
    cc_told: portwright_api::CcState,
    /// Sessions of counted and reliable streams opened so far
    pub stream_sessions: u32,
    /// The mock's clock: 1 ms per [MockServer::tick], so what a host sees depends on nothing but its requests
    pub clock_us: u64,
    /// Both buses: `(freq_hz, stretch_ms)` while a master, as the firmware's task keeps it
    i2c: [Option<(u32, u32)>; 2],
    /// Backing store of `uart[].capabilities` and `i2c[].capabilities`: VIO
    vio_levels: [ww_si::Volt; 1],
    /// Backing store of `gpio[].capabilities`: the bank's level, VIO
    gpio_levels: [ww_gpio::IoLevel; 1],
    i2c_speeds: [ww_si::Hertz; 2],
    /// Backing store of `i2c[0]` replies
    i2c_read_buf: Vec<u8>,
    i2c_found: Vec<ww_i2c::I2cAddress>,
    /// Observed properties: what the host observes and when it is due, see `poll_properties`; `meter.reading`
    /// samples (API-39) taken every step of the scene clock while observed, see [MockServer::sample_meter]
    pub observe: api_impl::ObserveState<api_impl::ObserveBatches>,
    /// Which steps' readings a host observing `meter.reading` with an `every` gets (API-71), on the grid the
    /// device's own gate keeps, so each row can be the mean of its interval as the firmware sends it
    meter_gate: ww_stream::observe::SampleGate,
    meter_cursor: ww_stream::observe::GateCursor,
    /// Sums of VBUS_IN in V and the current in A since the last row taken, and their count
    meter_mean: (f64, f64, u32),
    /// Backing store of borrowed replies (`debug.pins`, `debug.reg_read`, `device.uid.IDS`)
    dump: Vec<PortRegs>,
    words: Vec<u32>,
    uid: [ww_uid::UniqueId<'static>; 1],
    /// [super::MockDevice::scene_sent_us]
    pub(crate) sent_us: Arc<AtomicU64>,
    /// The in-process path of a mock on another wire line (CLI-66): the ROM's boot of an image of this line
    /// registers [MockServer::next_link] under it
    pub(crate) relink: Option<(super::OtherLine, String)>,
    /// The link this line's server takes over from the other line's, registered before the host looks for it
    pub(crate) next_link: Option<(
        wire_weaver_client::in_process::DeviceTx,
        wire_weaver_client::in_process::DeviceRx,
    )>,
}

impl MockServer {
    /// The host gets an answer at the scene clock's time: a call that moved the clock (`plug.usb_cycle`, a wait
    /// for the device under test) marks it as sent, as a reading or a log line does.
    pub(crate) fn scene_shown(&self) {
        if let Some(scene) = &self.state.scene {
            self.sent_us.store(scene.now_us, Ordering::Release);
        }
    }

    pub fn new(state: MockState) -> Self {
        let uid: &'static [u8] = Box::leak(state.uid.to_vec().into_boxed_slice());
        MockServer {
            clock_us: state.pin_wires.now_us,
            state,
            device_log_frames_stream: ww_stream::tx::Reliable::new(ww_stream::store::RamRing::new()),
            inputs_events_stream: ww_stream::tx::Counted::new(),
            unopened: ww_stream::tx::Counted::new(),
            uart_tx_credit: [
                ww_stream::sink::SinkCredit::sized_for(
                    UART_TX_BUF,
                    Some(ww_uart::UART_TX_MAX.get().into()),
                ),
                ww_stream::sink::SinkCredit::sized_for(
                    UART_TX_BUF,
                    Some(ww_uart::UART_TX_MAX.get().into()),
                ),
            ],
            uart_rx: ww_stream::tx::Counted::new(),
            pd_log: ww_stream::tx::Counted::new(),
            plug_rx: ww_stream::tx::Counted::new(),
            plug_monitor: ww_stream::tx::Counted::new(),
            rx_queue: super::uart_rx::RxQueue::new(),
            pin_streams: Default::default(),
            can: super::can::CanStreams::new(),
            cc_told: portwright_board::plug_cc::UNKNOWN,
            stream_sessions: 0,
            sent_us: Arc::default(),
            i2c: [None; 2],
            vio_levels: [ww_si::Volt::milli(0)],
            gpio_levels: [ww_gpio::IoLevel::new(0)],
            i2c_speeds: i2c_rules::SPEEDS_HZ.map(ww_si::Hertz::base),
            relink: None,
            next_link: None,
            i2c_read_buf: vec![],
            i2c_found: vec![],
            observe: api_impl::ObserveState::new(
                // device times in every update, as the firmware sends them (CLI-58)
                ww_stream::observe::ObserveLimits {
                    timestamps: true,
                    ..ww_stream::observe::ObserveLimits::DEFAULT
                },
                api_impl::ObserveBatches::new(ww_stream::batch::DEFAULT_POLICY),
            ),
            meter_gate: ww_stream::observe::SampleGate::new(),
            meter_cursor: ww_stream::observe::GateCursor::new(),
            meter_mean: (0.0, 0.0, 0),
            dump: vec![],
            words: vec![],
            uid: [ww_uid::UniqueId {
                kind: ww_uid::UidKind::ChipUnique,
                source: ww_uid::UidSource::InternalIc,
                value: MaxLen::new_unchecked(RefVec::new_bytes(uid)),
            }],
        }
    }

    /// One `meter.reading` sample at `now_us` (the mock's clock): the reading the test put into the state, as the
    /// firmware takes one per ADC sequence. With a host's `every`, the step on its grid gets the mean of every step
    /// since the row before, as the firmware's rows are (API-71, `portwright_board::meter`).
    pub fn sample_meter(&mut self, now_us: u64) {
        let t = Second::micro(now_us);
        let every_us = self
            .observe
            .root_meter
            .level_samples()
            .map(|(every, _)| every);
        self.meter_gate.set(every_us);
        let reading = if every_us.is_some_and(|every| every > 0) {
            let (v, a, n) = &mut self.meter_mean;
            *v += self.state.reading.vbus_in.to_f64();
            *a += self.state.reading.current.to_f64();
            *n += 1;
            if !self.meter_cursor.take(&self.meter_gate, &t) {
                return;
            }
            let n = f64::from(*n);
            let mean = MeterReading {
                vbus_in: Volt::micro(super::scene::micro(*v / n)),
                current: Ampere::micro(super::scene::micro(*a / n)),
            };
            self.meter_mean = (0.0, 0.0, 0);
            mean
        } else {
            self.meter_mean = (0.0, 0.0, 0);
            self.state.reading.clone()
        };
        self.observe
            .samplers()
            .root_meter
            .sample(t, api_impl::PowerMeterSamples { reading });
    }

    /// Moves the clock and the scene on by `step_us` and marks what changed. Answers the clock.
    pub fn tick_by(&mut self, step_us: u64) -> u64 {
        self.clock_us += step_us;
        self.mark_target();
        let plug_vbus = self.state.plug_vbus;
        let plug_vbus_mode = self.state.plug_vbus_mode.clone();
        let pd_phase = self.state.pd_phase();
        self.state.scene_advance(step_us);
        if self.state.scene.is_some() {
            self.mark_changed_meter_reading();
            self.mark_changed_meter_totals();
        }
        if self.state.plug_vbus != plug_vbus {
            self.mark_changed_plug_vbus();
        }
        if self.state.plug_vbus_mode != plug_vbus_mode {
            self.mark_changed_plug_vbus_mode();
        }
        if self.state.pd_phase() != pd_phase {
            self.mark_changed_plug_pd_state();
        }
        // also a time that ran out during a call that moves the clock on
        if std::mem::take(&mut self.state.plug_time_ran_out) {
            self.mark_changed_plug_vbus_off_after();
            self.mark_changed_plug_vbus_mode();
            self.mark_changed_plug_vbus();
            self.mark_changed_plug_pd_source();
            self.mark_changed_plug_pd_state();
        }
        // also one that ended in the off time of a cycle
        if std::mem::take(&mut self.state.swd_went_silent) {
            self.mark_changed_sbu_function();
            self.mark_changed_header_io_function();
            self.mark_changed_swd_session();
        }
        self.mark_plug_cc();
        self.state.pins_until(self.clock_us);
        self.clock_us
    }

    /// Sends the scene's boot log lines that are due on `uart[0]`: on `rx` while a port runs in line mode, on
    /// `monitor` (line A) while the monitor runs. Lines due while neither runs, or no host holds the stream, are
    /// lost, as on a real UART.
    pub async fn send_due_log(&mut self, out: &mut impl EventOut) {
        let Some(scene) = &mut self.state.scene else {
            return;
        };
        let due = scene.log_due();
        scene.log_sent += due.len();
        let node_due = scene.node_log_due();
        scene.log_sent += node_due.len();
        for (_, line) in due {
            self.plug_receive(line.as_bytes(), out).await;
        }
        for line in node_due {
            self.plug_receive(line.as_bytes(), out).await;
        }
    }

    /// `bytes` the device on the plug sent on its TX line: to `uart[0].rx` or `uart[0].monitor` (line A), whichever
    /// runs; lost otherwise.
    async fn plug_receive(&mut self, bytes: &[u8], out: &mut impl EventOut) {
        if bytes.is_empty() || !self.state.plug_uart_connected() {
            return;
        }
        self.state.serial_receive(bytes);
        self.send_plug_copy(ww_uart::MonitorLine::A, bytes, out)
            .await;
    }

    /// `bytes` of `line`: on `uart[0].rx` what a port in line mode received, on `uart[0].monitor` what the monitor
    /// hears, alone or beside the serial port.
    pub(super) async fn send_plug_copy(
        &mut self,
        line: ww_uart::MonitorLine,
        bytes: &[u8],
        out: &mut impl EventOut,
    ) {
        let is_port = matches!(
            self.state.plug_uart,
            PlugUart::Port {
                mode: ww_uart::Mode::Asynchronous,
                ..
            }
        );
        let monitor = self.state.plug_uart == PlugUart::Monitor || self.state.terminal.tapped;
        let rx = is_port && line == ww_uart::MonitorLine::A;
        self.plug_received(line, rx, monitor, bytes, out).await;
    }

    /// Refuses while the serial port has `uart[0]`.
    fn check_uart_owner(&self) -> Result<(), CommonError<'static, Cause>> {
        if self.state.serial_owns() {
            return Err(CommonError::InUse {
                by: Detail::Typed(Cause::UartAcm),
            });
        }
        Ok(())
    }

    /// [MockState::bank_gpio_change], with the change of `sbu.function` it makes on SBU1 / SBU2 marked.
    fn bank_gpio_change(
        &mut self,
        bank: Bank,
        index: u32,
        mode: ww_gpio::Mode,
        pull: ww_gpio::Pull,
        level: Option<bool>,
    ) -> Result<(), CommonError<'static, Cause>> {
        let sbu = self.state.sbu_function;
        let result = self.state.bank_gpio_change(bank, index, mode, pull, level);
        if self.state.sbu_function != sbu {
            self.mark_changed_sbu_function();
        }
        result
    }

    /// Takes SBU for `function`, or names the one that has it.
    fn take_sbu(&mut self, function: SbuFunction) -> Result<(), CommonError<'static, Cause>> {
        let was = self.state.sbu_function;
        self.state.take_sbu(function)?;
        if function != was {
            self.mark_changed_sbu_function();
        }
        Ok(())
    }

    /// Every function on SBU ends, the lines go Hi-Z.
    fn release_sbu(&mut self) {
        self.i2c[I2cBus::Plug as usize] = None;
        self.state.release_sbu();
        self.mark_changed_sbu_function();
        self.mark_changed_swd_session();
    }

    /// Starts `uart` on `uart[0]` with SBU for it.
    fn take_plug_uart(&mut self, uart: PlugUart) -> Result<(), CommonError<'static, Cause>> {
        self.state.check_sbu_supplies()?;
        self.take_sbu(SbuFunction::Uart {
            owner: UartOwner::WireWeaver,
        })?;
        self.state.plug_uart = uart;
        if matches!(uart, PlugUart::Port { .. }) {
            self.state.target.start_uart();
        }
        let there = self.state.check_sbu_path();
        self.mark_target();
        there
    }

    /// Marks `plug.cc` when it is not what the observers were last told.
    pub(crate) fn mark_plug_cc(&mut self) {
        let cc = self.state.plug_cc();
        if self.cc_told != cc {
            self.cc_told = cc;
            self.mark_changed_plug_cc();
        }
    }

    /// Marks `vio.target` when a measurement changed it.
    fn mark_target(&mut self) {
        if self.state.target.take_changed() {
            self.mark_changed_vio_target();
        }
    }

    /// Why a running `uart[0]` does not drive the lines: the back-feed guard, the target's level, or an `Auto`
    /// orientation that is not resolved.
    fn check_plug_drives(&self) -> Result<(), CommonError<'static, Cause>> {
        if self.state.plug_uart_parked() {
            Err(no_power())
        } else if self.state.target.is_low() {
            Err(CommonError::WrongState {
                reason: Detail::Typed(Cause::TargetLevel),
            })
        } else if self.state.plug_uart_drives() {
            Ok(())
        } else {
            Err(no_power())
        }
    }

    /// `vio.level` once it settled.
    fn vio_level(&self) -> Result<ww_si::Volt, CommonError<'static, Cause>> {
        match self.state.vio_fault {
            None => Ok(portwright_board::power::volt(self.state.vio_mv.into())),
            Some(VioFault::Expander) => Err(expander_refused()),
            Some(VioFault::Level) => Err(no_vio()),
        }
    }

    /// Ends what runs on `uart[0]` and frees SBU.
    fn stop_plug_uart(&mut self) {
        self.state.plug_uart = PlugUart::Closed;
        if matches!(self.state.sbu_function, SbuFunction::Uart { .. }) {
            self.state.sbu_function = SbuFunction::Off;
            self.mark_changed_sbu_function();
        }
    }

    /// Marks every observed property but `can[].status` ([Self::mark_can]) changed, after [super::MockDevice::with]
    /// changed the state from outside.
    pub fn mark_all_changed(&mut self) {
        self.state.follow_sbu();
        self.mark_changed_meter_reading();
        self.mark_changed_meter_temperature();
        self.mark_changed_meter_totals();
        self.mark_changed_plug_vbus();
        self.mark_changed_plug_vbus_mode();
        self.mark_changed_plug_vbus_off_after();
        self.mark_changed_plug_data();
        self.mark_changed_plug_orientation();
        self.cc_told = self.state.plug_cc();
        self.mark_changed_plug_cc();
        self.mark_changed_header_vbus_sw();
        self.mark_changed_header_vbus_sw_mode();
        self.mark_changed_header_relay();
        self.mark_changed_sbu_function();
        self.mark_changed_sbu_level();
        self.mark_changed_vio_level();
        self.mark_changed_vio_target();
        self.mark_changed_inputs_button();
        self.mark_changed_inputs_switch();
        self.mark_changed_hub_state();
        self.mark_changed_swd_session();
    }
}

// Handlers in API order; their docs are on the traits (portwright_api and the stdlib crates).
impl MockServer {
    // ---- portwright_api::PortwrightApi at root ----

    fn valid_indices_root_uart(&mut self) -> ValidIndices<'_> {
        ValidIndices::range_u32(0..2)
    }

    fn valid_indices_root_i_2_c(&mut self) -> ValidIndices<'_> {
        ValidIndices::range_u32(0..2)
    }

    fn valid_indices_root_gpio(&mut self) -> ValidIndices<'_> {
        ValidIndices::range_u32(0..2)
    }

    // ---- portwright_api::Device at device ----

    async fn get_device_variant(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::BoardVariant, CommonError<'_, Cause>> {
        Value(self.state.variant)
    }

    async fn get_device_boot_page(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::BootPage, CommonError<'_, Cause>> {
        match self.state.boot_page {
            Some(portwright_board::boot::image::PageInfo { layout, version }) => {
                Value(portwright_api::BootPage { layout, version })
            }
            None => GetResult::Unimplemented,
        }
    }

    async fn get_device_firmware_variant(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::FirmwareVariant, CommonError<'_, Cause>> {
        Value(match self.state.firmware_variant {
            FirmwareVariant::Standard => portwright_api::FirmwareVariant::Standard,
            FirmwareVariant::Lab => portwright_api::FirmwareVariant::Lab,
        })
    }

    // ---- ww_firmware_info::FirmwareInfo at device.firmware ----

    // ---- ww_firmware_info::LastReset at device.last_reset ----

    async fn device_last_reset_last_reset(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_firmware_info::ResetRecord<'_>> {
        Ready(ww_firmware_info::ResetRecord {
            cause: self.state.last_reset_cause,
            build_id: MaxLen::new_unchecked(RefVec::new_bytes(&[])),
            uptime: None,
            fault: None,
            stack: MaxLen::new_unchecked(RefVec::Slice { slice: &[] }),
            message: MaxLen::new_unchecked(self.state.last_reset_message.as_str()),
            boots_since_crash: ww_si::Fixed::new(self.state.last_reset_boots_since_crash),
        })
    }

    async fn device_last_reset_boot_count(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_si::Count<ww_firmware_info::Boot, u32>> {
        Ready(ww_si::Count::new(self.state.boot_count))
    }

    async fn device_last_reset_clear(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<()> {
        self.state.last_reset_cause = ww_firmware_info::ResetCause::PowerOn;
        self.state.last_reset_message.clear();
        self.state.last_reset_boots_since_crash = 0;
        self.state.boot_count = 0;
        Ready(())
    }

    // ---- ww_dfu::BootControl at device.boot, portwright_api::Dfu at device.dfu (API-58) ----

    async fn device_boot_boot_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_dfu::BootState> {
        Ready(ww_dfu::BootState::Confirmed)
    }

    async fn device_boot_confirm(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ww_dfu::Error, Cause>>> {
        Ready(Ok(()))
    }

    async fn device_boot_revert(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ww_dfu::Error, Cause>>> {
        Ready(Err(ww_dfu::Error::Unsupported.into()))
    }

    async fn device_boot_reboot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        into: ww_dfu::BootTarget,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ww_dfu::Error, Cause>>> {
        self.state.reboots.push(into);
        if into == ww_dfu::BootTarget::App {
            self.state
                .start_again(ww_firmware_info::ResetCause::Software);
            self.state.scene_refresh();
            self.mark_changed_plug_vbus_mode();
            self.mark_changed_plug_vbus();
            self.mark_changed_meter_reading();
        }
        self.state.drop_outputs();
        self.mark_changed_inputs_button();
        self.mark_changed_inputs_switch();
        self.mark_changed_header_relay();
        self.mark_changed_header_vbus_sw_mode();
        self.mark_changed_header_vbus_sw();
        self.release_sbu();
        if into == ww_dfu::BootTarget::App {
            self.state.start_vio();
        }
        if self.state.vio_supply == Supply::Dac {
            self.mark_changed_vio_level();
            self.mark_changed_sbu_level();
        }
        self.state.target.reset();
        self.mark_target();
        Ready(Ok(()))
    }

    async fn device_dfu_node_node(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_dfu::NodeInfo<'_>> {
        Ready(ww_dfu::NodeInfo {
            role: ww_dfu::Role::App,
            profile: ww_dfu::Profile::InPlace,
            product: MaxLen::new_unchecked("Portwright B153"),
            geometry: ww_dfu::GeometryId(0),
            seal: ww_dfu::Seal::Unsigned,
            app: None,
            security_floor: ww_dfu::SecurityCounter(0),
            manifest_digest: None,
            boot_state: ww_dfu::BootState::Confirmed,
            last_result: ww_dfu::LastResult {
                outcome: ww_dfu::Outcome::Nothing,
                version: None,
            },
            offers: ww_dfu::Offers {
                boot_control: true,
                inventory: false,
                stage: false,
                stage_bulk: false,
            },
        })
    }

    // ---- ww_board_info::BoardInfo at device.board ----

    // ---- ww_uid::Uid at device.uid ----

    // ---- ww_user_info::UserInfo at device.label ----

    async fn set_device_label_name(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: wire_weaver::shrink_wrap::MaxLen<&'_ str, 32>,
    ) -> SetResult<wire_weaver::Error<'_, ww_user_info::UserInfoError, Cause>> {
        self.state.label = value.to_string();
        Set
    }

    async fn get_device_label_name(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<
        wire_weaver::shrink_wrap::MaxLen<&'_ str, 32>,
        wire_weaver::Error<'_, ww_user_info::UserInfoError, Cause>,
    > {
        Value(MaxLen::new_unchecked(self.state.label.as_str()))
    }

    // optional, can be left out with omit = ["device.label.notes"]
    async fn set_device_label_notes(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: wire_weaver::shrink_wrap::MaxLen<&'_ str, 256>,
    ) -> SetResult<wire_weaver::Error<'_, ww_user_info::UserInfoError, Cause>> {
        self.state.label_notes = value.to_string();
        Set
    }

    async fn get_device_label_notes(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<
        wire_weaver::shrink_wrap::MaxLen<&'_ str, 256>,
        wire_weaver::Error<'_, ww_user_info::UserInfoError, Cause>,
    > {
        Value(MaxLen::new_unchecked(self.state.label_notes.as_str()))
    }

    // ---- ww_counters::Counters at device.counters ----

    async fn device_counters_read(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _buffer: ww_counters::CounterBuffer,
        _offset: ww_si::Index<ww_si::units::Word, u16>,
    ) -> RpcResult<
        Result<
            wire_weaver::shrink_wrap::MaxLen<
                wire_weaver::shrink_wrap::RefVec<'_, wire_weaver::shrink_wrap::UVlq32>,
                64,
            >,
            CommonError<'_, Cause>,
        >,
    > {
        Unimplemented.into()
    }

    async fn device_counters_reset(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _buffer: ww_counters::CounterBuffer,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Unimplemented.into()
    }

    // ---- ww_log::LogDefmt at device.log ----

    async fn device_log_frames(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Unimplemented.into()
    }

    async fn close_device_log_frames(&mut self, _cx: &mut Context<'_, impl EventOut>) {}

    async fn stream_device_log_frames(
        &mut self,
    ) -> &mut ww_stream::tx::Reliable<ww_stream::store::RamRing<4096>> {
        &mut self.device_log_frames_stream
    }

    // ---- portwright_api::Settings at device.settings ----

    async fn set_device_settings_plug_vbus_at_boot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        mut value: portwright_api::VbusMode,
    ) -> SetResult<wire_weaver::Error<'_, PowerError, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return SetError(CommonError::Fault { code }.into());
        }
        if self.state.faults.trip_delay_skipped {
            value = without_trip_delay(value);
        }
        if let Err(e) = check_mode(&value) {
            return SetError(refusal(e.into()));
        }
        self.state.settings.plug_vbus_at_boot = value;
        Set
    }

    async fn get_device_settings_plug_vbus_at_boot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusMode, wire_weaver::Error<'_, PowerError, Cause>> {
        Value(self.state.settings.plug_vbus_at_boot.clone())
    }

    async fn set_device_settings_button_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::ButtonAction,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return SetError(CommonError::Fault { code });
        }
        let Ok(action) = Action::from_api(value) else {
            return SetError(unknown_action());
        };
        self.state.settings.button_action = value;
        self.state.inputs.set_action(action);
        Set
    }

    async fn get_device_settings_button_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::ButtonAction, wire_weaver::CommonError<'_, Cause>> {
        Value(self.state.settings.button_action)
    }

    async fn set_device_settings_meter_window(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Second,
    ) -> SetResult<wire_weaver::Error<'_, MeterError, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return SetError(CommonError::Fault { code }.into());
        }
        if let Err(e) = check_window(value) {
            return SetError(e.into());
        }
        if !self.state.faults.setting_lost {
            self.state.settings.meter_window = value;
            self.state.meter_window = value;
        }
        Set
    }

    async fn get_device_settings_meter_window(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Second, wire_weaver::Error<'_, MeterError, Cause>> {
        Value(self.state.settings.meter_window)
    }

    async fn set_device_settings_meter_deadband(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::MeterDeadband,
    ) -> SetResult<wire_weaver::Error<'_, MeterError, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return SetError(CommonError::Fault { code }.into());
        }
        self.state.settings.meter_deadband = value.clone();
        self.state.meter_deadband = value;
        Set
    }

    async fn get_device_settings_meter_deadband(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::MeterDeadband, wire_weaver::Error<'_, MeterError, Cause>> {
        Value(self.state.settings.meter_deadband.clone())
    }

    async fn set_device_settings_uart_plug(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_uart::UartConfig,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return SetError(CommonError::Fault { code });
        }
        self.state.settings.uart_plug = value;
        Set
    }

    async fn get_device_settings_uart_plug(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_uart::UartConfig, wire_weaver::CommonError<'_, Cause>> {
        Value(self.state.settings.uart_plug.clone())
    }

    async fn set_device_settings_plug_vbus_cut_current(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Ampere,
    ) -> SetResult<wire_weaver::Error<'_, PowerError, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return SetError(CommonError::Fault { code }.into());
        }
        if portwright_board::power::cut_current_ma(&value).is_none() {
            return SetError(portwright_board::power::cut_current_error().into());
        }
        self.state.settings.plug_vbus_cut_current = value;
        Set
    }

    async fn get_device_settings_plug_vbus_cut_current(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Ampere, wire_weaver::Error<'_, PowerError, Cause>> {
        Value(self.state.settings.plug_vbus_cut_current)
    }

    async fn set_device_settings_vio_at_boot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Volt,
    ) -> SetResult<wire_weaver::Error<'_, VioError, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return SetError(CommonError::Fault { code }.into());
        }
        if let Err(e) = self.state.vio_supply.request(&value) {
            return SetError(e.into());
        }
        self.state.settings.vio_at_boot = value;
        Set
    }

    async fn get_device_settings_vio_at_boot(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, wire_weaver::Error<'_, VioError, Cause>> {
        Value(self.state.settings.vio_at_boot)
    }

    async fn set_device_settings_plug_vbus_reverse_margin(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Volt,
    ) -> SetResult<wire_weaver::Error<'_, PowerError, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return SetError(CommonError::Fault { code }.into());
        }
        if portwright_board::power::reverse_margin_mv(&value).is_none() {
            return SetError(portwright_board::power::reverse_margin_error().into());
        }
        self.state.settings.plug_vbus_reverse_margin = value;
        Set
    }

    async fn get_device_settings_plug_vbus_reverse_margin(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, wire_weaver::Error<'_, PowerError, Cause>> {
        Value(self.state.settings.plug_vbus_reverse_margin)
    }

    async fn device_settings_reset(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<(), wire_weaver::CommonError<'_, Cause>>> {
        if let Some(code) = self.state.settings_fault {
            return Ready(Err(CommonError::Fault { code }));
        }
        self.state.settings = MockSettings::default();
        self.state.inputs.set_action(None);
        self.state.label.clear();
        Ready(Ok(()))
    }

    // ---- ww_timebase::Clock at clock ---- only `now` is modelled (the mock's clock, as event times are): no test
    // steers the mock, so every other handler answers Unimplemented (API-57, FW-44)

    async fn clock_now(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_si::Second> {
        // 32 bits, as the firmware's `to_second` answers: the turns before are not told (FW-124)
        RpcResult::Ready(Second::micro(self.clock_us as u32))
    }

    async fn clock_info(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_timebase::ClockInfo<'_>> {
        Unimplemented.into()
    }

    async fn clock_time_map(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<()> {
        Unimplemented.into()
    }

    async fn close_clock_time_map(&mut self, _cx: &mut Context<'_, impl EventOut>) {}

    async fn sideband_clock_time_map(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _sideband: ww_client_server::StreamSideband,
    ) -> Option<ww_client_server::StreamSideband> {
        None
    }

    async fn clock_configure_sync(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _config: ww_timebase::SyncConfig,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Unimplemented.into()
    }

    async fn clock_sync_config(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_timebase::SyncConfig> {
        Unimplemented.into()
    }

    async fn clock_sync_status(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_timebase::SyncStatus<'_>> {
        Unimplemented.into()
    }

    async fn clock_set_time_of_day(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _t: ww_timebase::DateTime,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Unimplemented.into()
    }

    async fn clock_steer(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _point: ww_timebase::SteerPoint<'_>,
    ) -> RpcResult<Result<Option<ww_timebase::SyncSource>, CommonError<'_, Cause>>> {
        Unimplemented.into()
    }

    async fn clock_shared_now(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Option<ww_timebase::UnixMicros<u64>>> {
        Unimplemented.into()
    }

    async fn clock_set_sources(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _sources: Option<
            wire_weaver::shrink_wrap::MaxLen<
                wire_weaver::shrink_wrap::RefVec<'_, ww_timebase::SyncSource>,
                8,
            >,
        >,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        Unimplemented.into()
    }

    async fn clock_sources(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<
        Option<
            wire_weaver::shrink_wrap::MaxLen<
                wire_weaver::shrink_wrap::RefVec<'_, ww_timebase::SyncSource>,
                8,
            >,
        >,
    > {
        Unimplemented.into()
    }

    // ---- ww_indication::Indication at leds ----

    async fn set_leds_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_indication::Mode,
    ) -> SetResult<CommonError<'_, Cause>> {
        self.state.leds_mode = value;
        Set
    }

    async fn get_leds_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_indication::Mode, CommonError<'_, Cause>> {
        Value(self.state.leds_mode)
    }

    // optional, can be left out with omit = ["leds.brightness"]
    async fn set_leds_brightness(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_indication::Brightness,
    ) -> SetResult<CommonError<'_, Cause>> {
        self.state.leds_brightness = value;
        Set
    }

    async fn get_leds_brightness(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_indication::Brightness, CommonError<'_, Cause>> {
        Value(self.state.leds_brightness)
    }

    // optional, can be left out with omit = ["leds.identify"]
    async fn leds_identify(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        duration: ww_si::Second,
    ) -> RpcResult<Result<(), wire_weaver::CommonError<'_, Cause>>> {
        if duration.to_f64() > 60.0 {
            // a range this device doesn't do; identify lists only Unsupported and Busy
            return Ready(Err(CommonError::Unsupported));
        }
        self.state.identified += 1;
        Ready(Ok(()))
    }

    // ---- portwright_api::PowerMeter at meter ----

    async fn get_meter_reading(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::MeterReading, CommonError<'_, Cause>> {
        Value(self.state.reading.clone())
    }

    async fn get_meter_temperature(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::DieTemperature, CommonError<'_, Cause>> {
        Value(self.state.temperature)
    }

    async fn get_meter_totals(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::MeterTotals, CommonError<'_, Cause>> {
        Value(self.state.totals.clone())
    }

    // --8<-- [start:reset_totals]
    async fn meter_reset_totals(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<()> {
        self.state.totals = MockState::zero_totals();
        self.state.scene_reset_totals();
        self.mark_changed_meter_totals();
        Ready(())
    }
    // --8<-- [end:reset_totals]

    async fn set_meter_window(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Second,
    ) -> SetResult<wire_weaver::Error<'_, MeterError, Cause>> {
        if let Err(e) = check_window(value) {
            return SetError(e.into());
        }
        self.state.meter_window = value;
        Set
    }

    async fn get_meter_window(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Second, wire_weaver::Error<'_, MeterError, Cause>> {
        Value(self.state.meter_window)
    }

    async fn set_meter_deadband(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::MeterDeadband,
    ) -> SetResult<wire_weaver::Error<'_, MeterError, Cause>> {
        self.state.meter_deadband = value;
        Set
    }

    async fn get_meter_deadband(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::MeterDeadband, wire_weaver::Error<'_, MeterError, Cause>> {
        Value(self.state.meter_deadband.clone())
    }

    async fn get_meter_calibration(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::MeterCalibration, CommonError<'_, Cause>> {
        Value(self.state.calibration.clone())
    }

    async fn meter_store_calibration(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        calibration: portwright_api::MeterCalibration,
        replace: bool,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, MeterError, Cause>>> {
        let has_record = self.state.calibration.calibrated;
        let new = match calibration::to_store(has_record, &calibration, replace) {
            Ok(new) => new,
            Err(e) => return Ready(Err(e.into())),
        };
        if let Some(code) = self.state.settings_fault {
            return Ready(Err(CommonError::Fault { code }.into()));
        }
        self.state.calibration = Calibration::to_api(Some(new));
        Ready(Ok(()))
    }

    async fn get_meter_vbus_plug(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, CommonError<'_, Cause>> {
        Value(ww_si::Volt::milli(self.state.vbus_plug_mv()))
    }

    // ---- portwright_api::Plug at plug ----

    async fn get_plug_vbus(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusState, CommonError<'_, Cause>> {
        Value(self.state.plug_vbus)
    }

    async fn set_plug_vbus_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::VbusMode,
    ) -> SetResult<wire_weaver::Error<'_, PowerError, Cause>> {
        let was_counting = self.state.off_after.end_us().is_some();
        if let Err(e) = self.state.write_plug_mode(value) {
            return SetError(refusal(e.into()));
        }
        if was_counting && self.state.off_after.end_us().is_none() {
            self.mark_changed_plug_vbus_off_after();
        }
        self.mark_changed_plug_vbus_mode();
        self.mark_changed_plug_vbus();
        self.mark_changed_meter_reading();
        Set
    }

    async fn get_plug_vbus_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusMode, wire_weaver::Error<'_, PowerError, Cause>> {
        Value(self.state.plug_vbus_mode.clone())
    }

    async fn set_plug_vbus_off_after(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: Option<ww_si::Millis<u32>>,
    ) -> SetResult<wire_weaver::Error<'_, PowerError, Cause>> {
        if self.state.faults.no_off_after {
            return SetResult::Unimplemented;
        }
        let now_us = self.state.up_us;
        if let Err(e) = self.state.off_after.set(value, now_us) {
            return SetError(e.into());
        }
        self.mark_changed_plug_vbus_off_after();
        Set
    }

    async fn get_plug_vbus_off_after(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<Option<ww_si::Millis<u32>>, wire_weaver::Error<'_, PowerError, Cause>> {
        if self.state.faults.no_off_after {
            return GetResult::Unimplemented;
        }
        Value(self.state.off_after.left(self.state.up_us))
    }

    async fn plug_vbus_cycle(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        off: ww_si::Second,
        release_sbu: bool,
        after: Option<ww_si::Second>,
    ) -> RpcResult<
        Result<
            portwright_api::VbusState,
            wire_weaver::Error<'_, portwright_api::PowerError, Cause>,
        >,
    > {
        let timed = match portwright_board::power::Timed::cycle(&off, after.as_ref()) {
            Ok(t) => t,
            Err(e) => return Ready(Err(cycle_refused(e, CYCLE_OFF_RANGE_US))),
        };
        // a cycle is long enough for the guard to see the plug with the switch off, as the firmware makes sure
        match self.timed_cycle(timed, release_sbu, true) {
            Ok(Some(_)) => self.state.vbus_cycles += 1,
            Ok(None) => {}
            Err(e) => return Ready(Err(e)),
        }
        Ready(Ok(self.state.plug_vbus))
    }

    async fn plug_vbus_pulse(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        off: ww_si::Second,
        after: Option<ww_si::Second>,
    ) -> RpcResult<
        Result<
            portwright_api::VbusPulse,
            wire_weaver::Error<'_, portwright_api::PowerError, Cause>,
        >,
    > {
        let timed = match portwright_board::power::Timed::pulse(&off, after.as_ref()) {
            Ok(t) => t,
            Err(e) => return Ready(Err(cycle_refused(e, PULSE_OFF_RANGE_US))),
        };
        // a pulse is not stretched: a short one ends before an update with the switch off
        let supply_seen =
            self.state.plug_vbus != VbusState::On || u64::from(timed.off_us) >= 2 * GUARD_UPDATE_US;
        // the mock's timer is exact: the enable pin is low for the time asked, the off edge on time
        let off_us = match self.timed_cycle(timed, false, supply_seen) {
            Ok(Some(off_us)) => {
                self.state.vbus_pulses += 1;
                off_us
            }
            Ok(None) => 0,
            Err(e) => return Ready(Err(e)),
        };
        Ready(Ok(portwright_api::VbusPulse {
            state: self.state.plug_vbus,
            off: portwright_board::power::second_us(off_us),
            late: portwright_board::power::second_us(0),
        }))
    }

    async fn plug_usb_cycle(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        off: ww_si::Second,
        with_vbus: bool,
    ) -> RpcResult<
        Result<
            portwright_api::VbusState,
            wire_weaver::Error<'_, portwright_api::PowerError, Cause>,
        >,
    > {
        let Ok(off_ms) = portwright_board::power::cycle_off_ms(&off) else {
            return Ready(Err(cycle_refused(
                portwright_board::power::CycleError::Invalid,
                CYCLE_OFF_RANGE_US,
            )));
        };
        if self.state.expander_down {
            return Ready(Err(wire_weaver::Error::Common(expander_refused())));
        }
        if with_vbus {
            if self.state.plug_is_sink() {
                return Ready(Err(cycle_refused(
                    CycleError::DutSupplies,
                    CYCLE_OFF_RANGE_US,
                )));
            }
            if self.state.pd_sink_holds() {
                return Ready(Err(cycle_refused(CycleError::PdSink, CYCLE_OFF_RANGE_US)));
            }
            if matches!(self.state.plug_vbus_mode, VbusMode::ForceOff) {
                return Ready(Err(cycle_refused(
                    portwright_board::power::CycleError::WrongState,
                    CYCLE_OFF_RANGE_US,
                )));
            }
            self.release_sbu();
            self.state.vbus_cycles += 1;
            self.state.plug_vbus = VbusState::Off;
            self.mark_changed_plug_vbus();
            self.mark_changed_meter_reading();
        }
        // the off time passes on the scene clock: a scene's device under test sees data, and VBUS, go
        self.state.usb_cycles += 1;
        self.state.plug_data = portwright_api::DataPath::Cut;
        self.state.scene_advance(u64::from(off_ms) * 1_000);
        let ended = if with_vbus {
            let ended = self.state.cycle_end(true);
            self.state.scene_power_cycled();
            self.mark_changed_plug_vbus();
            ended
        } else {
            Ok(())
        };
        // data comes back whatever the guard says about VBUS
        self.state.plug_data = portwright_api::DataPath::Connected;
        self.state.scene_data_cycled();
        self.scene_shown();
        self.mark_changed_plug_data();
        Ready(match ended {
            Ok(()) => Ok(self.state.plug_vbus),
            Err(e) => Err(refusal(e.into())),
        })
    }

    async fn set_plug_data(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::DataPath,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        if self.state.write_plug_data(value).is_err() {
            return SetError(expander_refused());
        }
        self.mark_changed_plug_data();
        Set
    }

    async fn get_plug_data(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::DataPath, wire_weaver::CommonError<'_, Cause>> {
        Value(self.state.plug_data)
    }

    async fn set_plug_orientation(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::Orientation,
    ) -> SetResult<CommonError<'_, Cause>> {
        self.state.orientation = value;
        self.mark_changed_plug_orientation();
        Set
    }

    async fn get_plug_orientation(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::Orientation, CommonError<'_, Cause>> {
        Value(self.state.orientation)
    }

    async fn get_plug_cc(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::CcState, CommonError<'_, Cause>> {
        Value(self.state.plug_cc())
    }

    // ---- portwright_api::PlugPd at plug.pd (API-30): the source, the phone scene's sink (pd_sink), the charger (charger) ----

    async fn set_plug_pd_source(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::PdSource,
    ) -> SetResult<wire_weaver::Error<'_, PdSourceError, Cause>> {
        if let Err(e) = self.state.pd_set(value) {
            return SetError(e);
        }
        self.mark_changed_plug_pd_source();
        self.mark_changed_plug_pd_state();
        self.mark_changed_plug_vbus_mode();
        self.mark_changed_plug_vbus();
        self.mark_changed_meter_reading();
        Set
    }

    async fn get_plug_pd_source(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::PdSource, wire_weaver::Error<'_, PdSourceError, Cause>> {
        Value(self.state.pd_source.clone())
    }

    async fn plug_pd_caps(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        wait: ww_si::Second,
    ) -> RpcResult<Result<PdCaps<'_>, wire_weaver::Error<'_, PdCapsError, Cause>>> {
        let report = match self.state.pd_caps(&wait) {
            Ok(report) => self.state.pd_report.insert(report),
            Err(e) => return Ready(Err(e.into())),
        };
        let end = match report.end() {
            Ok(end) => end,
            Err(e) => return Ready(Err(e.into())),
        };
        Ready(Ok(PdCaps {
            rp: report.rp,
            vbus: report.vbus(),
            revision: report.revision,
            objects: MaxLen::new_unchecked(RefVec::Slice {
                slice: report.objects(),
            }),
            end,
        }))
    }

    async fn get_plug_pd_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::PdState, CommonError<'_, Cause>> {
        Value(self.state.pd_phase().to_api())
    }

    // ---- pd_log at the root (FW-58): the phone scene's negotiation on the plug ----

    async fn pd_log(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<()> {
        self.pd_open();
        RpcResult::Ready(())
    }

    async fn close_pd_log(&mut self, _cx: &mut Context<'_, impl EventOut>) {}

    async fn stream_pd_log(&mut self) -> &mut ww_stream::tx::Counted {
        &mut self.pd_log
    }

    // ---- portwright_api::Vio at vio (FW-81): the DAC's range ----

    async fn set_vio_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: ww_si::Volt,
    ) -> SetResult<wire_weaver::Error<'_, VioError, Cause>> {
        match self.state.vio_supply.request(&value) {
            Ok(Some(_)) if self.state.expander_down => {
                SetError(wire_weaver::Error::Common(expander_refused()))
            }
            Ok(level_mv) => {
                self.state.set_vio(level_mv);
                if self.state.plug_uart != PlugUart::Closed {
                    self.state.follow_sbu();
                }
                self.mark_target();
                self.mark_changed_vio_level();
                self.mark_changed_sbu_level();
                Set
            }
            Err(e) => SetError(e.into()),
        }
    }

    async fn get_vio_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, wire_weaver::Error<'_, VioError, Cause>> {
        if let Some(left) = self.state.vio_busy_reads.checked_sub(1) {
            self.state.vio_busy_reads = left;
            return GetError(wire_weaver::Error::Common(CommonError::Busy));
        }
        match self.vio_level() {
            Ok(level) => Value(level),
            Err(e) => GetError(wire_weaver::Error::Common(e)),
        }
    }

    async fn get_vio_range(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<VioRange, CommonError<'_, Cause>> {
        Value(self.state.vio_supply.range())
    }

    async fn vio_detect(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<Result<TargetLevel, wire_weaver::Error<'_, VioError, Cause>>> {
        if self.state.vio_supply == Supply::Fixed {
            // a firmware from before FW-81
            return Unimplemented.into();
        }
        let found = self.state.detect_target();
        self.mark_target();
        self.mark_changed_vio_level();
        self.mark_changed_sbu_level();
        Ready(match found {
            Ok(target) => Ok(target.report()),
            Err(e) => Err(wire_weaver::Error::Common(e)),
        })
    }

    async fn get_vio_target(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<TargetLevel, CommonError<'_, Cause>> {
        if self.state.vio_supply == Supply::Fixed {
            return GetResult::Unimplemented;
        }
        if self.state.plug_uart != PlugUart::Closed {
            self.state.follow_sbu();
        }
        Value(self.state.target.measured().report())
    }

    // ---- portwright_api::Header at header ----

    async fn get_header_vbus_sw(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusState, CommonError<'_, Cause>> {
        Value(self.state.header_vbus)
    }

    async fn set_header_vbus_sw_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::VbusMode,
    ) -> SetResult<wire_weaver::Error<'_, PowerError, Cause>> {
        if let Err(e) = check_mode(&value) {
            return SetError(refusal(e.into()));
        }
        if self.state.expander_down && value != VbusMode::ForceOff {
            return SetError(wire_weaver::Error::Common(expander_refused()));
        }
        // VBUS_SW bypasses the shunt: the firmware refuses `Auto` there (`ModeError::CurrentNotMeasured`)
        if matches!(value, portwright_api::VbusMode::Auto { .. }) {
            return SetError(PowerError::CurrentNotMeasured.into());
        }
        match self.state.apply(&value) {
            Ok(state) => self.state.header_vbus = state,
            Err(e) => return SetError(refusal(e.into())),
        }
        self.state.header_vbus_mode = value;
        self.mark_changed_header_vbus_sw_mode();
        self.mark_changed_header_vbus_sw();
        Set
    }

    async fn get_header_vbus_sw_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::VbusMode, wire_weaver::Error<'_, PowerError, Cause>> {
        Value(self.state.header_vbus_mode.clone())
    }

    async fn get_header_io_function(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::HeaderFunction, wire_weaver::CommonError<'_, Cause>> {
        Value(portwright_board::header::function(&self.state.claims))
    }

    async fn header_release_io(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<()> {
        self.i2c_release(I2cBus::Header);
        if portwright_board::header::function(&self.state.claims) == HeaderFunction::Swd {
            self.state.swd_disconnect();
            self.mark_changed_swd_session();
            self.mark_changed_header_io_function();
        }
        if portwright_board::header::function(&self.state.claims) == HeaderFunction::Gpio {
            // H1 / H2 analog: the bank lets go, `uart[1]` has them again
            for index in [1, 2] {
                let _ = self.bank_gpio_change(
                    Bank::Header,
                    index,
                    ww_gpio::Mode::Analog,
                    ww_gpio::Pull::None,
                    None,
                );
            }
            self.mark_changed_header_io_function();
        }
        Ready(())
    }

    async fn set_header_relay(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: bool,
    ) -> SetResult<CommonError<'_, Cause>> {
        if self.state.expander_down && value {
            return SetError(expander_refused());
        }
        if !self.state.faults.switches_stuck {
            self.state.relay = value;
        }
        self.mark_changed_header_relay();
        Set
    }

    async fn get_header_relay(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<bool, CommonError<'_, Cause>> {
        Value(self.state.relay)
    }

    // ---- portwright_api::Sbu at sbu ----

    async fn get_sbu_function(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::SbuFunction, CommonError<'_, Cause>> {
        Value(self.state.sbu_function)
    }

    async fn sbu_release(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<()> {
        self.release_sbu();
        Ready(())
    }

    async fn get_sbu_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<ww_si::Volt, CommonError<'_, Cause>> {
        if self.state.vio_busy_reads != 0 {
            return GetError(CommonError::Busy);
        }
        match self.vio_level() {
            Ok(level) => Value(level),
            Err(e) => GetError(e),
        }
    }

    async fn set_sbu_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: bool,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        match self.state.set_sbu_pull_ups(value) {
            Ok(()) => Set,
            Err(e) => SetError(e),
        }
    }

    async fn get_sbu_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<bool, wire_weaver::CommonError<'_, Cause>> {
        Value(self.state.sbu_pull_ups())
    }

    async fn sbu_route_usb(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        enabled: bool,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        if !enabled {
            if self.state.sbu_function == SbuFunction::Usb {
                self.state.sbu_function = SbuFunction::Off;
                self.state.follow_sbu();
                self.mark_changed_sbu_function();
            }
            return Ready(Ok(()));
        }
        let taken = self
            .state
            .check_expander()
            .and_then(|()| self.take_sbu(SbuFunction::Usb));
        self.state.follow_sbu();
        Ready(taken)
    }

    // ---- portwright_api::Inputs at inputs ----

    async fn get_inputs_button(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::ButtonState, CommonError<'_, Cause>> {
        match self.state.button() {
            Some(state) => Value(state),
            None => GetError(CommonError::Timeout),
        }
    }

    async fn get_inputs_switch(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::SwitchPosition, CommonError<'_, Cause>> {
        match self.state.switch() {
            Some(position) => Value(position),
            None => GetError(CommonError::Timeout),
        }
    }

    async fn inputs_events(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<()> {
        RpcResult::Ready(())
    }

    async fn close_inputs_events(&mut self, _cx: &mut Context<'_, impl EventOut>) {}

    async fn stream_inputs_events(&mut self) -> &mut ww_stream::tx::Counted {
        &mut self.inputs_events_stream
    }

    async fn set_inputs_button_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::ButtonAction,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        let Ok(action) = Action::from_api(value) else {
            return SetError(unknown_action());
        };
        if !self.state.faults.button_action_lost {
            self.state.inputs.set_action(action);
        }
        Set
    }

    async fn get_inputs_button_action(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::ButtonAction, wire_weaver::CommonError<'_, Cause>> {
        Value(self.state.inputs.action())
    }

    // ---- portwright_api::Hub at hub ----

    async fn get_hub_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::HubState, CommonError<'_, Cause>> {
        Value(self.state.hub)
    }

    async fn hub_recover(&mut self, _cx: &mut Context<'_, impl EventOut>) -> RpcResult<()> {
        self.state.hub.recoveries += 1;
        self.state.hub.last_cause = Some(HubLoss::Requested);
        self.mark_changed_hub_state();
        Ready(())
    }

    // ---- portwright_api::Swd at swd ----

    async fn set_swd_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::SwdMode,
    ) -> SetResult<wire_weaver::CommonError<'_, Cause>> {
        if value != portwright_api::SwdMode::BitBang {
            return SetError(common_error(Denied::Invalid {
                arg: 0,
                reason: Cause::UnknownMode,
            }));
        }
        Set
    }

    async fn get_swd_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::SwdMode, wire_weaver::CommonError<'_, Cause>> {
        Value(portwright_api::SwdMode::BitBang)
    }

    async fn set_swd_port(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        value: portwright_api::SwdPort,
    ) -> SetResult<CommonError<'_, Cause>> {
        if let Some(code) = self.state.settings_fault {
            return SetError(CommonError::Fault { code });
        }
        match self.state.set_swd_port(value) {
            Ok(()) => Set,
            Err(e) => SetError(e),
        }
    }

    async fn get_swd_port(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::SwdPort, CommonError<'_, Cause>> {
        Value(self.state.settings.swd_port)
    }

    async fn get_swd_session(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> GetResult<portwright_api::SwdSession, CommonError<'_, Cause>> {
        Value(self.state.swd_session.clone())
    }

    // ---- ww_uart::Uart at uart[] ----

    async fn uart_rx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<()> {
        RpcResult::Ready(())
    }

    async fn close_uart_rx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 1],
    ) {
    }

    async fn stream_uart_rx(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> &mut ww_stream::tx::Counted {
        if index_chain[0].get().0 == 1 {
            &mut self.uart_rx
        } else {
            &mut self.plug_rx
        }
    }

    fn credit_uart_tx(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> &mut ww_stream::sink::SinkCredit {
        &mut self.uart_tx_credit[(index_chain[0].get().0 as usize).min(1)]
    }

    async fn sideband_uart_tx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 1],
        _sideband: ww_client_server::StreamSideband,
    ) -> Option<ww_client_server::StreamSideband> {
        // TODO: None sends no reply
        None
    }

    async fn write_uart_tx(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        data: &wire_weaver::shrink_wrap::tail_bytes::TailBytes<'_>,
    ) {
        if index_chain[0].get().0 == 0 {
            // sent at once: to the scene's board, or back to rx through a jumper; nowhere while parked or closed
            self.uart_tx_credit[0].free(data.0.len() as u32);
            let line = matches!(
                self.state.plug_uart,
                PlugUart::Port {
                    mode: ww_uart::Mode::Asynchronous,
                    ..
                }
            );
            if !line
                || self.state.serial_owns()
                || !self.state.plug_uart_connected()
                || self.check_plug_drives().is_err()
            {
                return;
            }
            let back = match &mut self.state.scene {
                Some(scene) => scene.console_input(data.0),
                None => data.0.to_vec(),
            };
            self.plug_receive(&back, cx).await;
            return;
        }
        self.uart_tx_credit[1].free(data.0.len() as u32);
        if portwright_board::header::function(&self.state.claims) != HeaderFunction::Uart {
            // `i2c[1]`, the GPIO bank or an SWD session has H1 / H2: the bytes go nowhere, the host gets its credit back
            return;
        }
        self.header_received(data.0, cx).await;
    }

    async fn uart_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_uart::Capabilities<'_>> {
        let plug = index_chain[0].get().0 == 0;
        self.vio_levels = [ww_si::Volt::milli(self.state.vio_mv)];
        let (rx_buffer, tx_buffer) =
            self.uart_buffers(if plug { Port::Plug } else { Port::Header });
        Ready(ww_uart::Capabilities {
            min_baud_rate: ww_si::Baud::base(4u32),
            max_baud_rate: ww_si::Baud::base(8_000_000u32),
            io_levels: MaxLen::new_unchecked(RefVec::Slice {
                slice: &self.vio_levels,
            }),
            io_level_min: None,
            io_level_max: None,
            hw_flow_control: false,
            sw_flow_control: false,
            high_z_mode: plug,
            test_mode: plug,
            back_feed_detector: plug,
            rx_buffer: ww_si::Bytes::new(rx_buffer),
            tx_buffer: ww_si::Bytes::new(tx_buffer),
        })
    }

    async fn uart_configure(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        config: ww_uart::UartConfig,
    ) -> RpcResult<Result<ww_uart::UartConfig, CommonError<'_, Cause>>> {
        let plug = index_chain[0].get().0 == 0;
        let mode_ok = match config.mode {
            ww_uart::Mode::Asynchronous => true,
            ww_uart::Mode::HighZ | ww_uart::Mode::Test => plug,
            _ => false,
        };
        let Some(rate) = line_rate(
            &config.baud_rate,
            config.data_bits,
            config.io_level.as_ref(),
            self.state.vio_mv,
        ) else {
            return Ready(Err(CommonError::Unsupported));
        };
        if !mode_ok || (config.prevent_back_feed && !plug) {
            return Ready(Err(CommonError::Unsupported));
        }
        if plug {
            if let Err(e) = self.check_uart_owner() {
                return Ready(Err(e));
            }
            if self.state.plug_uart == PlugUart::Monitor {
                return Ready(Err(CommonError::InUse {
                    by: Detail::Typed(Cause::UartMonitor),
                }));
            }
            if let Err(e) = self.take_plug_uart(PlugUart::Port {
                mode: config.mode,
                prevent_back_feed: config.prevent_back_feed,
            }) {
                return Ready(Err(e));
            }
        }
        Ready(Ok(ww_uart::UartConfig {
            baud_rate: ww_si::Baud::base(rate),
            io_level: Some(ww_si::Volt::milli(self.state.vio_mv)),
            idle_chars: ww_si::Fixed::new(1),
            ..config
        }))
    }

    async fn uart_set_pin_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        pin: ww_uart::Pin,
        _is_high: bool,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        if index_chain[0].get().0 == 0
            && let Err(e) = self.check_uart_owner()
        {
            return Ready(Err(e));
        }
        let test = matches!(
            self.state.plug_uart,
            PlugUart::Port {
                mode: ww_uart::Mode::Test,
                ..
            }
        );
        if index_chain[0].get().0 != 0 || !test {
            return Ready(Err(CommonError::WrongState {
                reason: Detail::Typed(Cause::TestModeOnly),
            }));
        }
        if !matches!(pin, ww_uart::Pin::Tx | ww_uart::Pin::Rx) {
            return Ready(Err(CommonError::WrongState {
                reason: Detail::Typed(Cause::TxRxOnly),
            }));
        }
        if let Err(e) = self.state.check_sbu_path() {
            return Ready(Err(e));
        }
        if let Err(e) = self.check_plug_drives() {
            return Ready(Err(e));
        }
        Ready(Ok(()))
    }

    async fn uart_send_break(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        duration: ww_si::Second,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        if index_chain[0].get().0 != 0 {
            return Unimplemented.into();
        }
        let ms = duration
            .to_in::<u32>(
                ww_si::Prefix::Milli,
                ww_si::Rounding::Ceil,
                ww_si::Overflow::Checked,
            )
            .filter(|ms| *ms <= BREAK_MS_MAX);
        let Some(ms) = ms else {
            return Ready(Err(CommonError::Refused {
                reason: Detail::Typed(Cause::BreakUpTo5s),
            }));
        };
        if let Err(e) = self.check_uart_owner() {
            return Ready(Err(e));
        }
        let line = matches!(
            self.state.plug_uart,
            PlugUart::Port {
                mode: ww_uart::Mode::Asynchronous,
                ..
            }
        );
        if !line {
            return Ready(Err(CommonError::WrongState {
                reason: Detail::Typed(Cause::PortNotLineMode),
            }));
        }
        if let Err(e) = self.state.check_sbu_path() {
            return Ready(Err(e));
        }
        if let Err(e) = self.check_plug_drives() {
            return Ready(Err(e));
        }
        self.state.plug_breaks.push(ms);
        Ready(Ok(()))
    }

    async fn uart_tx_pending(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_si::Bytes<u32>> {
        if index_chain[0].get().0 != 0 {
            return Unimplemented.into();
        }
        // the mock sends what it gets at once
        Ready(ww_si::Bytes::new(0))
    }

    // optional, can be left out with omit = ["uart.monitor"]
    async fn uart_monitor(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        config: ww_uart::MonitorConfig,
    ) -> RpcResult<Result<ww_uart::MonitorConfig, CommonError<'_, Cause>>> {
        if index_chain[0].get().0 != 0 {
            return Ready(Err(CommonError::Unsupported));
        }
        let Some(rate) = line_rate(
            &config.baud_rate,
            config.data_bits,
            config.io_level.as_ref(),
            self.state.vio_mv,
        ) else {
            return Ready(Err(CommonError::Unsupported));
        };
        if self.state.serial_owns() {
            // the serial port's line stays: the monitor follows it
            self.state.terminal.tapped = true;
            return Ready(Ok(self.serial_monitor_config()));
        }
        if matches!(self.state.plug_uart, PlugUart::Port { .. }) {
            return Ready(Err(CommonError::InUse {
                by: Detail::Typed(Cause::UartPort),
            }));
        }
        if let Err(e) = self.take_plug_uart(PlugUart::Monitor) {
            return Ready(Err(e));
        }
        Ready(Ok(ww_uart::MonitorConfig {
            baud_rate: ww_si::Baud::base(rate),
            io_level: Some(ww_si::Volt::milli(self.state.vio_mv)),
            idle_chars: ww_si::Fixed::new(1),
            ..config
        }))
    }

    async fn close_uart_monitor(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) {
        if index_chain[0].get().0 == 0 {
            self.state.terminal.tapped = false;
            if self.state.plug_uart == PlugUart::Monitor {
                self.stop_plug_uart();
            }
        }
    }

    async fn stream_uart_monitor(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> &mut ww_stream::tx::Counted {
        if index_chain[0].get().0 == 0 {
            &mut self.plug_monitor
        } else {
            &mut self.unopened
        }
    }

    // ---- ww_i2c::I2c at i2c[] ----
    // As the firmware serves it (`fw/portwright/src/ww/i2c.rs`): the same checks (`portwright_board::i2c`), the same
    // owners of the pins (the SBU function for `i2c[0]`, the header's claim table entry for `i2c[1]`).

    async fn i2c_i2c_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_i2c::I2cCapabilities<'_>> {
        let Some(bus) = i2c_bus(index_chain) else {
            return Unimplemented.into();
        };
        self.vio_levels = [ww_si::Volt::milli(self.state.vio_mv)];
        Ready(ww_i2c::I2cCapabilities {
            driver_name: MaxLen::new_unchecked("STM32G0 I2C"),
            master_supported: true,
            monitor_supported: false,
            io_levels: MaxLen::new_unchecked(RefVec::Slice {
                slice: &self.vio_levels,
            }),
            io_level_min: None,
            io_level_max: None,
            pullups: bus == I2cBus::Plug,
            min_freq: ww_si::Hertz::base(i2c_rules::FREQ_MIN_HZ),
            max_freq: ww_si::Hertz::base(i2c_rules::FREQ_MAX_HZ),
            speeds: MaxLen::new_unchecked(RefVec::Slice {
                slice: &self.i2c_speeds,
            }),
            stretch_timeout: Some(ww_i2c::I2cTimeRange {
                min: Second::milli(i2c_rules::STRETCH_MS_RANGE.0),
                max: Second::milli(i2c_rules::STRETCH_MS_RANGE.1),
            }),
            max_write_len: ww_si::Bytes::<u16, _>::bounded(i2c_rules::WRITE_LEN_MAX as u16),
            max_read_len: ww_si::Bytes::<u16, _>::bounded(i2c_rules::READ_LEN_MAX as u16),
            max_write_read_len: ww_si::Bytes::<u8, _>::bounded(i2c_rules::WRITE_READ_LEN_MAX as u8),
            max_ops: ww_si::Count::<_, u8, _>::bounded(i2c_rules::OPS_MAX as u8),
            ten_bit_addresses: false,
            zero_length_write: false,
            bus_recovery: true,
        })
    }

    async fn i2c_i2c_configure(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        config: ww_i2c::I2cConfig,
    ) -> RpcResult<Result<ww_i2c::I2cConfig, wire_weaver::Error<'_, ww_i2c::I2cError, Cause>>> {
        let Some(bus) = i2c_bus(index_chain) else {
            return Unimplemented.into();
        };
        let (speed, monitor, stretch) = match config.mode {
            ww_i2c::I2cMode::Disabled => {
                self.i2c_release(bus);
                return Ready(Ok(config));
            }
            ww_i2c::I2cMode::MonitorOnly | ww_i2c::I2cMode::Unknown(_) => {
                return Ready(Err(i2c_reject(I2cReject::Unsupported)));
            }
            ww_i2c::I2cMode::Master {
                speed,
                monitor,
                stretch_timeout,
            } => (speed, monitor, stretch_timeout),
        };
        if bus == I2cBus::Plug
            && let Err(e) = self.state.check_sbu_supplies()
        {
            return Ready(Err(wire_weaver::Error::Common(e)));
        }
        let hz = speed.to_in::<u32>(
            ww_si::Prefix::Unit,
            ww_si::Rounding::Truncate,
            ww_si::Overflow::Checked,
        );
        let ms = |s: Second| {
            s.to_in::<u32>(
                ww_si::Prefix::Milli,
                ww_si::Rounding::Ceil,
                ww_si::Overflow::Checked,
            )
            .unwrap_or(u32::MAX)
        };
        let level_mv = config.io_level.map(|v| {
            v.to_in::<u32>(
                ww_si::Prefix::Milli,
                ww_si::Rounding::Truncate,
                ww_si::Overflow::Checked,
            )
            .unwrap_or(u32::MAX)
        });
        let current = self.i2c[bus as usize].map_or(i2c_rules::STRETCH_DEFAULT_MS, |c| c.1);
        let setup = match hz {
            None => Err(I2cReject::InvalidArgument),
            Some(hz) => i2c_rules::check_master(
                hz,
                monitor,
                stretch.map(ms),
                current,
                level_mv,
                self.state.vio_mv,
            ),
        };
        let i2c_rules::Setup::Master {
            freq_hz,
            stretch_ms,
        } = (match setup {
            Ok(setup) => setup,
            Err(r) => return Ready(Err(i2c_reject(r))),
        })
        else {
            return Ready(Err(i2c_reject(I2cReject::Unsupported)));
        };
        if let Err(e) = self.i2c_take(bus) {
            return Ready(Err(wire_weaver::Error::Common(e)));
        }
        self.i2c[bus as usize] = Some((freq_hz, stretch_ms));
        Ready(Ok(ww_i2c::I2cConfig {
            mode: ww_i2c::I2cMode::Master {
                speed: ww_si::Hertz::base(freq_hz),
                monitor: false,
                stretch_timeout: Some(Second::milli(stretch_ms)),
            },
            io_level: Some(ww_si::Volt::milli(self.state.vio_mv)),
        }))
    }

    async fn i2c_i2c_write(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        addr: ww_i2c::I2cAddress,
        data: wire_weaver::shrink_wrap::MaxLen<wire_weaver::shrink_wrap::RefVec<'_, u8>, 512>,
        delay_after: Option<ww_si::Second>,
    ) -> RpcResult<
        Result<ww_i2c::I2cTransactionTimeRange, wire_weaver::Error<'_, ww_i2c::I2cError, Cause>>,
    > {
        let Some(bus) = i2c_bus(index_chain) else {
            return Unimplemented.into();
        };
        let bytes = data.as_slice().to_vec();
        let r = (|| {
            self.i2c_on(bus)?;
            i2c_address(addr)?;
            i2c_delay(delay_after)?;
            i2c_rules::check_write(bytes.len()).map_err(i2c_reject)?;
            self.i2c_run(bus, addr, &[I2cStep::Write(&bytes)])
        })();
        Ready(r.map(|(range, _)| range))
    }

    async fn i2c_i2c_read(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        addr: ww_i2c::I2cAddress,
        kind: ww_i2c::I2cReadKind<'_>,
        len: ww_si::Bytes<u16>,
        delay_after: Option<ww_si::Second>,
    ) -> RpcResult<
        Result<ww_i2c::I2cReadEnvelope<'_>, wire_weaver::Error<'_, ww_i2c::I2cError, Cause>>,
    > {
        let Some(bus) = i2c_bus(index_chain) else {
            return Unimplemented.into();
        };
        let write: Option<Vec<u8>> = match &kind {
            ww_i2c::I2cReadKind::Plain => None,
            ww_i2c::I2cReadKind::RepeatedStart { write } => Some(write.as_slice().to_vec()),
            ww_i2c::I2cReadKind::Unknown(_) => {
                return Ready(Err(i2c_reject(I2cReject::Unsupported)));
            }
        };
        let len = len.get();
        let r = (|| {
            self.i2c_on(bus)?;
            i2c_address(addr)?;
            i2c_delay(delay_after)?;
            i2c_rules::check_read(write.as_ref().map(Vec::len), usize::from(len))
                .map_err(i2c_reject)?;
            let mut steps = vec![];
            if let Some(w) = &write {
                steps.push(I2cStep::Write(w));
            }
            steps.push(I2cStep::Read(len));
            self.i2c_run(bus, addr, &steps)
        })();
        Ready(r.map(|(duration, read)| {
            self.i2c_read_buf = read;
            ww_i2c::I2cReadEnvelope {
                duration,
                data: MaxLen::new_unchecked(RefVec::new_bytes(&self.i2c_read_buf)),
            }
        }))
    }

    async fn i2c_i2c_scan(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<
        Result<
            wire_weaver::shrink_wrap::MaxLen<
                wire_weaver::shrink_wrap::RefVec<'_, ww_i2c::I2cAddress>,
                128,
            >,
            wire_weaver::Error<'_, ww_i2c::I2cError, Cause>,
        >,
    > {
        let Some(bus) = i2c_bus(index_chain) else {
            return Unimplemented.into();
        };
        if let Err(e) = self.i2c_on(bus) {
            return Ready(Err(e));
        }
        self.i2c_found = (i2c_rules::SCAN_RANGE.0..=i2c_rules::SCAN_RANGE.1)
            .filter(|a| self.i2c_outside(bus, *a).is_some() || self.i2c_device(bus, *a))
            .filter_map(ww_i2c::I2cAddress::seven)
            .collect();
        Ready(Ok(MaxLen::new_unchecked(RefVec::Slice {
            slice: &self.i2c_found,
        })))
    }

    async fn i2c_i2c_transaction(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        addr: ww_i2c::I2cAddress,
        ops: wire_weaver::shrink_wrap::MaxLen<
            wire_weaver::shrink_wrap::RefVec<'_, ww_i2c::I2cOp<'_>>,
            16,
        >,
    ) -> RpcResult<
        Result<ww_i2c::I2cTransactionResult<'_>, wire_weaver::Error<'_, ww_i2c::I2cError, Cause>>,
    > {
        let Some(bus) = i2c_bus(index_chain) else {
            return Unimplemented.into();
        };
        let mut writes: Vec<Vec<u8>> = vec![];
        let mut reads: Vec<Option<u16>> = vec![];
        for op in ops.iter() {
            match op {
                Ok(ww_i2c::I2cOp::Write(data)) => {
                    writes.push(data.as_slice().to_vec());
                    reads.push(None);
                }
                Ok(ww_i2c::I2cOp::Read(len)) => {
                    writes.push(vec![]);
                    reads.push(Some(len.get()));
                }
                Ok(ww_i2c::I2cOp::Unknown(_)) => {
                    return Ready(Err(i2c_reject(I2cReject::Unsupported)));
                }
                Err(_) => return Ready(Err(i2c_reject(I2cReject::InvalidArgument))),
            }
        }
        let r = (|| {
            self.i2c_on(bus)?;
            i2c_address(addr)?;
            let shapes: Vec<_> = writes
                .iter()
                .zip(&reads)
                .map(|(w, r)| match r {
                    Some(len) => i2c_rules::OpShape::Read(usize::from(*len)),
                    None => i2c_rules::OpShape::Write(w.len()),
                })
                .collect();
            i2c_rules::check_ops(&shapes).map_err(i2c_reject)?;
            let steps: Vec<I2cStep<'_>> = writes
                .iter()
                .zip(&reads)
                .map(|(w, r)| match r {
                    Some(len) => I2cStep::Read(*len),
                    None => I2cStep::Write(w),
                })
                .collect();
            self.i2c_run(bus, addr, &steps)
        })();
        Ready(r.map(|(duration, read)| {
            self.i2c_read_buf = read;
            ww_i2c::I2cTransactionResult {
                duration,
                read: MaxLen::new_unchecked(RefVec::new_bytes(&self.i2c_read_buf)),
            }
        }))
    }

    async fn i2c_i2c_lines_state(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_i2c::I2cLinesState> {
        let Some(bus) = i2c_bus(index_chain) else {
            return Unimplemented.into();
        };
        // pins not the bus's read low; a bus with pull-ups idles high: the plug's through `sbu.pullups` (2.2 kOhm to
        // VIO) or the powered sensor board's own, the header's through its own
        let pulled_up = match bus {
            I2cBus::Plug => {
                self.state.check_sbu_path().is_ok()
                    && (self.state.sbu_pulled_up()
                        || self
                            .state
                            .scene
                            .as_ref()
                            .is_some_and(|scene| scene.sensor_present()))
            }
            I2cBus::Header => true,
        };
        Ready(i2c_lines(self.i2c[bus as usize].is_some() && pulled_up))
    }

    async fn i2c_i2c_wiggle_clock(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        _count: ww_si::Count<ww_si::units::Cycle, u8>,
    ) -> RpcResult<Result<ww_i2c::I2cLinesState, wire_weaver::Error<'_, ww_i2c::I2cError, Cause>>>
    {
        let Some(bus) = i2c_bus(index_chain) else {
            return Unimplemented.into();
        };
        Ready(self.i2c_on(bus).map(|()| i2c_lines(true)))
    }

    async fn i2c_i2c_set_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        enabled: bool,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ww_i2c::I2cError, Cause>>> {
        match i2c_bus(index_chain) {
            None => Unimplemented.into(),
            // the header bus has its own pull-ups
            Some(I2cBus::Header) => {
                Ready(Err(wire_weaver::Error::Common(CommonError::Unsupported)))
            }
            Some(I2cBus::Plug) => {
                let switched = self.state.set_sbu_pull_ups(enabled);
                Ready(switched.map_err(wire_weaver::Error::Common))
            }
        }
    }

    async fn i2c_i2c_pullups(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<bool> {
        match i2c_bus(index_chain) {
            None => Unimplemented.into(),
            Some(I2cBus::Header) => Ready(false),
            Some(I2cBus::Plug) => Ready(self.state.sbu_pull_ups()),
        }
    }

    // ---- ww_gpio::Bank at gpio[] ----
    // gpio[0], the plug, and gpio[1], the header, as the firmware serves them (`portwright_board::gpio`).

    fn valid_indices_root_gpio_pin(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> ValidIndices<'_> {
        let pins = Bank::at(index_chain[0].get().0).map_or(0, |b| b.pins().len());
        ValidIndices::range_u32(0..pins as u32)
    }

    async fn gpio_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<ww_gpio::BankCapabilities<'_>> {
        let Some(bank) = Bank::at(index_chain[0].get().0) else {
            return Unimplemented.into();
        };
        self.gpio_levels = [ww_gpio::IoLevel::new(bank.io_level_mv(self.state.vio_mv))];
        Ready(ww_gpio::BankCapabilities {
            io_levels: MaxLen::new_unchecked(RefVec::Slice {
                slice: &self.gpio_levels,
            }),
            io_level_min: None,
            io_level_max: None,
            push_pull: true,
            open_drain: true,
            input: true,
            individually_configurable_pins: true,
            custom_mode: RefVec::Slice { slice: &[] },
            custom_pull: RefVec::Slice { slice: &[] },
            custom_speed: RefVec::Slice { slice: &[] },
        })
    }

    async fn gpio_configure(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
        config: ww_gpio::BankConfig,
    ) -> RpcResult<Result<ww_gpio::BankConfig, wire_weaver::Error<'_, ww_gpio::GpioError, Cause>>>
    {
        let Some(bank) = Bank::at(index_chain[0].get().0) else {
            return Unimplemented.into();
        };
        // the level is VIO, set through `vio.level`
        let level = ww_gpio::IoLevel::new(bank.io_level_mv(self.state.vio_mv));
        Ready(match config.io_level {
            None => Ok(ww_gpio::BankConfig {
                io_level: Some(level),
            }),
            Some(asked) if asked.get() == level.get() => Ok(config),
            Some(_) => Err(wire_weaver::Error::Common(CommonError::Unsupported)),
        })
    }

    async fn gpio_name(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 1],
    ) -> RpcResult<&'_ str> {
        let Some(bank) = Bank::at(index_chain[0].get().0) else {
            return Unimplemented.into();
        };
        Ready(bank.name())
    }

    // ---- ww_gpio::Pin at gpio[].pin[] ----

    async fn gpio_pin_set_output_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        level: ww_gpio::Level,
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        self.plug_output(index_chain, |_| level.is_high())
    }

    async fn gpio_pin_toggle(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        self.plug_output(index_chain, |was| !was)
    }

    async fn gpio_pin_output_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<ww_gpio::Level> {
        let Some(pin) = bank_index(index_chain).and_then(|(b, i)| self.state.bank_pin(b, i)) else {
            return Unimplemented.into();
        };
        Ready(gpio_level(pin.output))
    }

    async fn gpio_pin_input_level(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<Result<ww_gpio::Level, CommonError<'_, Cause>>> {
        let Some((bank, index)) = bank_index(index_chain) else {
            return Unimplemented.into();
        };
        let Some(p) = bank.pin(index) else {
            return Unimplemented.into();
        };
        Ready(match bank {
            Bank::Plug => self.state.plug_line_level(index as usize).map(gpio_level),
            Bank::Header => Ok(gpio_level(self.state.pin(p.mcu).input)),
        })
    }

    async fn gpio_pin_event(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        enabled: ww_gpio::IoPinEnabledEvents<'_>,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ww_gpio::GpioError, Cause>>> {
        let Some(at) = bank_index(index_chain).filter(|(bank, i)| bank.pin(*i).is_some()) else {
            return Unimplemented.into();
        };
        Ready(
            self.open_pin_events(at, &enabled)
                .map_err(wire_weaver::Error::Common),
        )
    }

    // the pin's line is freed in `send_pin_changes`
    async fn close_gpio_pin_event(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 2],
    ) {
    }

    async fn stream_gpio_pin_event(
        &mut self,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> &mut ww_stream::tx::Counted {
        let index = bank_index(index_chain)
            .and_then(|(bank, pin)| portwright_board::pin_events::index(bank, pin as usize));
        match index {
            Some(index) => &mut self.pin_streams[index],
            None => &mut self.unopened,
        }
    }

    async fn gpio_pin_set_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        mode: ww_gpio::Mode,
        initial: Option<ww_gpio::Level>,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, ww_gpio::GpioError, Cause>>> {
        let Some((bank, index)) = bank_index(index_chain) else {
            return Unimplemented.into();
        };
        let Some(pin) = self.state.bank_pin(bank, index) else {
            return Unimplemented.into();
        };
        // the pull stays where the new mode can keep it, as on the firmware
        let pull = if portwright_board::gpio::pin_mode(mode, pin.pull).is_some() {
            pin.pull
        } else {
            ww_gpio::Pull::None
        };
        let initial = initial.map(|l| l.is_high());
        Ready(
            self.bank_gpio_change(bank, index, mode, pull, initial)
                .map_err(wire_weaver::Error::Common),
        )
    }

    async fn gpio_pin_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<ww_gpio::Mode> {
        let Some(pin) = bank_index(index_chain).and_then(|(b, i)| self.state.bank_pin(b, i)) else {
            return Unimplemented.into();
        };
        Ready(pin.mode)
    }

    async fn set_gpio_pin_pull(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
        value: ww_gpio::Pull,
    ) -> SetResult<wire_weaver::Error<'_, ww_gpio::GpioError, Cause>> {
        let Some((bank, index)) = bank_index(index_chain) else {
            return Unimplemented.into();
        };
        let Some(pin) = self.state.bank_pin(bank, index) else {
            return Unimplemented.into();
        };
        match self.bank_gpio_change(bank, index, pin.mode, value, None) {
            Ok(()) => SetResult::Set,
            Err(e) => SetResult::SetError(wire_weaver::Error::Common(e)),
        }
    }

    async fn get_gpio_pin_pull(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> GetResult<ww_gpio::Pull, wire_weaver::Error<'_, ww_gpio::GpioError, Cause>> {
        let Some(pin) = bank_index(index_chain).and_then(|(b, i)| self.state.bank_pin(b, i)) else {
            return Unimplemented.into();
        };
        GetResult::Value(pin.pull)
    }

    async fn set_gpio_pin_speed(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ww_client_server::ResourceIndex; 2],
        _value: ww_gpio::Speed,
    ) -> SetResult<wire_weaver::Error<'_, ww_gpio::GpioError, Cause>> {
        Unimplemented.into()
    }

    async fn get_gpio_pin_speed(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> GetResult<ww_gpio::Speed, wire_weaver::Error<'_, ww_gpio::GpioError, Cause>> {
        let Some(pin) = bank_index(index_chain).and_then(|(b, i)| self.state.bank_pin(b, i)) else {
            return Unimplemented.into();
        };
        GetResult::Value(pin.speed)
    }

    async fn gpio_pin_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ww_client_server::ResourceIndex; 2],
    ) -> RpcResult<ww_gpio::PinCapabilities<'_>> {
        let Some(p) = bank_index(index_chain).and_then(|(b, i)| b.pin(i)) else {
            return Unimplemented.into();
        };
        use ww_gpio::{Mode, Pull, Speed};
        Ready(ww_gpio::PinCapabilities {
            modes: MaxLen::new_unchecked(RefVec::Slice {
                slice: &[
                    Mode::PushPullOutput,
                    Mode::OpenDrainOutput,
                    Mode::Input,
                    Mode::HighZ,
                    Mode::Analog,
                ],
            }),
            pulls: MaxLen::new_unchecked(RefVec::Slice {
                slice: &[Pull::None, Pull::Up, Pull::Down],
            }),
            speeds: MaxLen::new_unchecked(RefVec::Slice {
                slice: &[Speed::Slow, Speed::Medium, Speed::Fast, Speed::VeryFast],
            }),
            events: true,
            name: MaxLen::new_unchecked(p.name),
        })
    }

    // ---- ww_adc::Adc at adc ----

    async fn adc_read(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        channel: ww_si::Index<ww_si::units::Channel, u8>,
    ) -> RpcResult<Result<ww_adc::Reading, wire_weaver::Error<'_, ww_adc::AdcError, Cause>>> {
        let Some(&(name, _)) = ADC_CHANNELS.get(channel.get() as usize) else {
            return Ready(Err(ww_adc::AdcError::NoSuchChannel.into()));
        };
        // as the firmware: a pin is sampled only while no other function has it
        let h0 = Bank::Header.pins()[0].mcu;
        let held_by = match name {
            "h0" => self.state.claims.holder(h0),
            "sbu1" | "sbu2" => sbu_holder(self.state.sbu_function),
            _ => None,
        };
        if let Some(by) = held_by {
            return Ready(Err(wire_weaver::Error::Common(common_error(
                Denied::InUse(by),
            ))));
        }
        if matches!(name, "sbu1" | "sbu2") {
            // the open-drain way opens for the sample
            let there = self.state.check_sbu_supplies();
            if let Err(e) = there.and_then(|()| self.state.check_sbu_path()) {
                return Ready(Err(wire_weaver::Error::Common(e)));
            }
        }
        let s = &self.state;
        let [sbu1_v, sbu2_v] = s.sbu_levels_v();
        let (milli, max): (i32, i32) = match name {
            "vbus_in" => ((s.reading.vbus_in.to_f64() * 1e3).round() as i32, 25_800),
            "current" => ((s.reading.current.to_f64() * 1e3).round() as i32, 7_200),
            "vdda" => (s.faults.vdda_mv.unwrap_or(3_300), 3_600),
            "temperature" => (s.temperature.coord.value + 273_150, 398_150),
            // PA7: the button and the slide switch on one input
            "button" => {
                let level = i32::from(s.inputs.pin_mv());
                (s.faults.button_mv.unwrap_or(level), 3_600)
            }
            "sbu1" => ((sbu1_v * 1e3).round() as i32, 3_600),
            "sbu2" => ((sbu2_v * 1e3).round() as i32, 3_600),
            "vbus_plug" => (s.vbus_plug_mv(), 25_800),
            // H0: what the scene or the jig wires to it, near 0 V with nothing on it
            _ => {
                let outside = f64::from(s.outside.h0_mv) / 1e3;
                let v = s.scene.as_ref().map_or(outside, |scene| scene.h0_v());
                ((v * 1e3).round() as i32, 3_600)
            }
        };
        let raw = (i64::from(milli.max(0)) * 4095 / i64::from(max)).clamp(0, 4095) as u32;
        let now_us = s.scene.as_ref().map_or(0, |scene| scene.now_us);
        Ready(Ok(ww_adc::Reading {
            value: ww_adc::NumericValue::I32(milli),
            raw,
            t: Second::milli((now_us / 1_000) as i32),
        }))
    }

    async fn adc_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<ww_adc::AdcCapabilities<'_>> {
        Ready(ww_adc::AdcCapabilities {
            channels: MaxLen::new_unchecked(RefVec::Slice {
                slice: if self.state.calibration.calibrated {
                    &ADC_INFO_CALIBRATED
                } else {
                    &ADC_INFO
                },
            }),
        })
    }

    // ---- portwright_api::Bringup at debug ----

    async fn debug_pin_set(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        pin: portwright_api::McuPin,
        mode: portwright_api::PinMode,
        level: Option<ww_gpio::Level>,
    ) -> RpcResult<
        Result<portwright_api::PinState, wire_weaver::Error<'_, portwright_api::DebugError, Cause>>,
    > {
        let level = match level {
            None => None,
            Some(Level::Low) => Some(false),
            Some(Level::High) => Some(true),
            #[allow(unreachable_patterns)] // a level of a newer host
            Some(_) => {
                return Ready(Err(denied(Denied::Invalid {
                    arg: 2,
                    reason: Cause::UnknownLevel,
                })));
            }
        };
        Ready(
            self.state
                .pin_change(pin, Change::Mode { mode, level })
                .map_err(denied),
        )
    }

    async fn debug_pin_get(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        pin: portwright_api::McuPin,
    ) -> RpcResult<
        Result<portwright_api::PinState, wire_weaver::Error<'_, portwright_api::DebugError, Cause>>,
    > {
        Ready(self.state.pin_get(pin).map_err(denied))
    }

    async fn debug_pin_af(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        pin: portwright_api::McuPin,
        af: u8,
    ) -> RpcResult<
        Result<portwright_api::PinState, wire_weaver::Error<'_, portwright_api::DebugError, Cause>>,
    > {
        Ready(self.state.pin_change(pin, Change::Af(af)).map_err(denied))
    }

    async fn debug_pins(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<portwright_api::PinDump<'_>> {
        self.dump = self.state.dump();
        Ready(PinDump {
            ports: MaxLen::new_unchecked(RefVec::Slice { slice: &self.dump }),
        })
    }

    async fn debug_boot_pins(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
    ) -> RpcResult<portwright_api::PinDump<'_>> {
        self.dump = MockState::reset_dump();
        Ready(PinDump {
            ports: MaxLen::new_unchecked(RefVec::Slice { slice: &self.dump }),
        })
    }

    async fn debug_hub_read(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        reg: u8,
        len: ww_si::Bytes<u8>,
    ) -> RpcResult<
        Result<
            wire_weaver::shrink_wrap::MaxLen<wire_weaver::shrink_wrap::RefVec<'_, u8>, 32>,
            wire_weaver::Error<'_, portwright_api::DebugError, Cause>,
        >,
    > {
        if self.state.crash_test && reg == test_image::REGISTER {
            return Ready(Ok(MaxLen::new_unchecked(RefVec::new_bytes(
                &test_image::MARK,
            ))));
        }
        let (reg, len) = (reg as usize, len.get() as usize);
        if len == 0 || len > 32 {
            return Ready(Err(denied(Denied::Invalid {
                arg: 1,
                reason: Cause::LenRange,
            })));
        }
        if reg + len > self.state.hub_regs.len() {
            return Ready(Err(DebugError::Nack.into()));
        }
        Ready(Ok(MaxLen::new_unchecked(RefVec::new_bytes(
            &self.state.hub_regs[reg..reg + len],
        ))))
    }

    async fn debug_hub_write(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        reg: u8,
        data: wire_weaver::shrink_wrap::MaxLen<wire_weaver::shrink_wrap::RefVec<'_, u8>, 32>,
    ) -> RpcResult<Result<(), wire_weaver::Error<'_, portwright_api::DebugError, Cause>>> {
        if reg == HUB_REG_STATUS_COMMAND {
            return Ready(Err(denied(Denied::Refused(Cause::HubStatusCommand))));
        }
        if self.state.crash_test
            && reg == test_image::REGISTER
            && let Some(crash) = test_image::Crash::from_data(data.as_slice())
        {
            self.state.crash(crash);
            return Ready(Ok(()));
        }
        let reg = reg as usize;
        if reg + data.len() > self.state.hub_regs.len() {
            return Ready(Err(DebugError::Nack.into()));
        }
        self.state.hub_regs[reg..reg + data.len()].copy_from_slice(data.as_slice());
        Ready(Ok(()))
    }

    async fn debug_ucpd(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        port: portwright_api::UcpdPort,
    ) -> RpcResult<portwright_api::UcpdState> {
        Ready(self.state.ucpd(port))
    }

    async fn debug_ucpd_role(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        port: portwright_api::UcpdPort,
        role: portwright_api::CcRole,
    ) -> RpcResult<
        Result<
            portwright_api::UcpdState,
            wire_weaver::Error<'_, portwright_api::DebugError, Cause>,
        >,
    > {
        if port == UcpdPort::Ucpd2 && self.state.plug_is_sink() {
            return Ready(Err(denied(Denied::Refused(Cause::CcHeld))));
        }
        if port == UcpdPort::Ucpd2 && self.state.pd_sink_holds() {
            return Ready(Err(denied(Denied::Refused(Cause::PdSink))));
        }
        Ready(self.state.ucpd_role(port, role).map_err(|d| match d {
            Denied::InUse(Holder::SwdCc) => denied(Denied::Refused(Cause::CcHeldBySwd)),
            Denied::InUse(_) => denied(Denied::Refused(Cause::CcHeld)),
            d => denied(d),
        }))
    }

    async fn debug_led_set(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        led: portwright_api::Led,
        mode: portwright_api::LedMode,
    ) -> RpcResult<()> {
        self.state.leds[if led == Led::Power { 0 } else { 1 }] = mode;
        Ready(())
    }

    // the mock keeps no log (`device.log` answers Unimplemented): nothing to flood
    async fn debug_log_flood(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _count: u32,
    ) -> RpcResult<()> {
        Ready(())
    }

    // the mock has no line to replay on
    async fn debug_uart_replay(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _capture: portwright_api::ReplayCapture,
    ) -> RpcResult<
        Result<ww_si::Bytes<u32>, wire_weaver::Error<'_, portwright_api::DebugError, Cause>>,
    > {
        Ready(Err(wire_weaver::Error::Common(CommonError::Unsupported)))
    }

    async fn debug_reg_read(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        addr: u32,
        words: u8,
    ) -> RpcResult<
        Result<
            wire_weaver::shrink_wrap::MaxLen<wire_weaver::shrink_wrap::RefVec<'_, u32>, 32>,
            wire_weaver::Error<'_, portwright_api::DebugError, Cause>,
        >,
    > {
        if let Err(d) = check_reg_read(addr, words) {
            return Ready(Err(denied(d)));
        }
        self.words = (0..words as u32)
            .map(|i| self.state.reg(addr + 4 * i))
            .collect();
        Ready(Ok(MaxLen::new_unchecked(RefVec::Slice {
            slice: &self.words,
        })))
    }

    fn new_stream_session(&mut self) -> u32 {
        // TODO: put a boot counter into the high bits (or use a random number), so that a cursor from
        // before a reboot doesn't match a new session
        self.stream_sessions = self.stream_sessions.wrapping_add(1);
        self.stream_sessions
    }

    fn observe_state(&mut self) -> &mut api_impl::ObserveState<api_impl::ObserveBatches> {
        &mut self.observe
    }
}

/// One operation on the mock's I2C bus.
enum I2cStep<'a> {
    Write(&'a [u8]),
    Read(u16),
}

fn not_configured() -> wire_weaver::Error<'static, ww_i2c::I2cError, Cause> {
    wire_weaver::Error::Common(CommonError::WrongState {
        reason: Detail::Typed(Cause::I2cNotMaster),
    })
}

fn i2c_bus(index_chain: [ww_client_server::ResourceIndex; 1]) -> Option<I2cBus> {
    I2cBus::from_index(index_chain[0].get().0)
}

fn i2c_reject(r: I2cReject) -> wire_weaver::Error<'static, ww_i2c::I2cError, Cause> {
    match r {
        I2cReject::InvalidArgument => wire_weaver::Error::Common(CommonError::InvalidArgument {
            arg: ww_si::Index::new(0),
            reason: Detail::Typed(Cause::OutsideBus),
        }),
        I2cReject::Unsupported => wire_weaver::Error::Common(CommonError::Unsupported),
        I2cReject::BufferTooBig => wire_weaver::Error::Api(ww_i2c::I2cError::BufferTooBig),
    }
}

fn i2c_address(
    a: ww_i2c::I2cAddress,
) -> Result<(), wire_weaver::Error<'static, ww_i2c::I2cError, Cause>> {
    match a {
        ww_i2c::I2cAddress::Seven(_) => Ok(()),
        _ => Err(wire_weaver::Error::Common(CommonError::Unsupported)),
    }
}

fn i2c_delay(
    d: Option<Second>,
) -> Result<(), wire_weaver::Error<'static, ww_i2c::I2cError, Cause>> {
    let Some(d) = d else { return Ok(()) };
    d.to_in::<u32>(
        ww_si::Prefix::Milli,
        ww_si::Rounding::Ceil,
        ww_si::Overflow::Checked,
    )
    .filter(|ms| *ms <= i2c_rules::DELAY_AFTER_MS_MAX)
    .map(|_| ())
    .ok_or_else(|| i2c_reject(I2cReject::InvalidArgument))
}

fn i2c_lines(up: bool) -> ww_i2c::I2cLinesState {
    ww_i2c::I2cLinesState {
        is_scl_high: up,
        is_sda_high: up,
        scl: None,
        sda: None,
    }
}

impl MockServer {
    /// The bus is a master: `configure` came first.
    fn i2c_on(
        &mut self,
        bus: I2cBus,
    ) -> Result<(), wire_weaver::Error<'static, ww_i2c::I2cError, Cause>> {
        if self.i2c[bus as usize].is_none() {
            return Err(not_configured());
        }
        match bus {
            I2cBus::Plug => self
                .state
                .check_sbu_path()
                .map_err(wire_weaver::Error::Common),
            I2cBus::Header => Ok(()),
        }
    }

    /// Takes the pins for `bus` as the firmware does: `i2c[0]` needs SBU free (or its own), `i2c[1]` takes H1 / H2
    /// from `uart[1]`. `Err` names the holder.
    fn i2c_take(&mut self, bus: I2cBus) -> Result<(), CommonError<'static, Cause>> {
        match bus {
            I2cBus::Plug => {
                self.take_sbu(SbuFunction::I2c)?;
                self.state.check_sbu_path()
            }
            I2cBus::Header => {
                let before = portwright_board::header::function(&self.state.claims);
                portwright_board::header::take(&mut self.state.claims, Holder::HeaderI2c)
                    .map_err(|by| common_error(Denied::InUse(by)))?;
                self.state.header_bus_follows(Some(before));
                self.mark_changed_header_io_function();
                Ok(())
            }
        }
    }

    /// Ends `bus` and gives its pins back: SBU free, H1 / H2 to `uart[1]`.
    fn i2c_release(&mut self, bus: I2cBus) {
        self.i2c[bus as usize] = None;
        match bus {
            I2cBus::Plug => {
                if self.state.sbu_function == SbuFunction::I2c {
                    self.state.sbu_function = SbuFunction::Off;
                    self.mark_changed_sbu_function();
                }
            }
            I2cBus::Header => {
                if self.state.claims.holder(portwright_board::header::H1) == Some(Holder::HeaderI2c)
                    && portwright_board::header::give_back(&mut self.state.claims)
                {
                    self.state.header_bus_follows(Some(HeaderFunction::I2c));
                    self.mark_changed_header_io_function();
                }
            }
        }
    }

    /// A device acknowledges `addr` on `bus`: the scene's sensor on the plug bus while it is powered.
    fn i2c_device(&self, bus: I2cBus, addr: u8) -> bool {
        bus == I2cBus::Plug
            && addr == super::scene::SENSOR_ADDRESS
            && self
                .state
                .scene
                .as_ref()
                .is_some_and(|scene| scene.sensor_present())
    }

    /// The jig's I2C target at `addr`, which only a dongle set to its way round of the plug reaches.
    fn i2c_outside(&self, bus: I2cBus, addr: u8) -> Option<super::OutsideTarget> {
        let swapped = self.state.orientation == Orientation::Swapped;
        self.state
            .outside
            .i2c
            .filter(|t| bus == I2cBus::Plug && t.address == addr && t.is_swapped == swapped)
    }

    /// Runs `steps` against the device at `addr`: the jig's target, the scene's sensor, or nobody (`Nack` on
    /// the address, as the firmware reports it: operation 0, the byte not known). Answers the transfer's time on the
    /// mock's clock and the bytes read.
    fn i2c_run(
        &mut self,
        bus: I2cBus,
        addr: ww_i2c::I2cAddress,
        steps: &[I2cStep<'_>],
    ) -> Result<
        (ww_i2c::I2cTransactionTimeRange, Vec<u8>),
        wire_weaver::Error<'static, ww_i2c::I2cError, Cause>,
    > {
        let Some((hz, _)) = self.i2c[bus as usize] else {
            return Err(not_configured());
        };
        let ww_i2c::I2cAddress::Seven(a) = addr else {
            return Err(wire_weaver::Error::Common(CommonError::Unsupported));
        };
        let outside = self.i2c_outside(bus, a.value());
        if outside.is_none() && !self.i2c_device(bus, a.value()) {
            return Err(ww_i2c::I2cError::Nack {
                op: ww_si::Index::new(0),
                at: None,
            }
            .into());
        }
        let mut read = vec![];
        let mut bits = 0u64;
        for step in steps {
            match step {
                I2cStep::Write(data) => {
                    if let Some(scene) = self.state.scene.as_mut() {
                        scene.sensor_write(data);
                    }
                    bits += 9 * (1 + data.len() as u64);
                }
                I2cStep::Read(len) => {
                    let n = usize::from(*len);
                    match (outside, self.state.scene.as_mut()) {
                        (Some(target), _) => read.extend(std::iter::repeat_n(target.byte, n)),
                        (None, Some(scene)) => read.extend(scene.sensor_read(n)),
                        (None, None) => return Err(not_configured()),
                    }
                    bits += 9 * (1 + u64::from(*len));
                }
            }
        }
        let duration_us = bits * 1_000_000 / u64::from(hz);
        let range = ww_i2c::I2cTransactionTimeRange {
            start: Second::micro(self.clock_us),
            end: Second::micro(self.clock_us + duration_us),
        };
        Ok((range, read))
    }
}

/// Values of the `const` items. `FIRMWARE` names the mock, so a host can tell it from a real dongle, except in a
/// scene, which presents a release firmware.
impl api_impl::PortwrightApiConsts for MockServer {
    fn device_firmware_firmware(&self) -> FirmwareSummary<'_> {
        FirmwareSummary {
            name: MaxLen::new_unchecked(self.state.firmware_name.as_str()),
            version: Version::new(
                self.state.firmware_version[0],
                self.state.firmware_version[1],
                self.state.firmware_version[2],
            ),
            git: None,
            built: None,
            profile: if self.state.firmware_release {
                BuildProfile::Release
            } else {
                BuildProfile::Debug
            },
        }
    }

    const DEVICE_FIRMWARE_BUILD_ID: MaxLen<RefVec<'static, u8>, 32> =
        MaxLen::new_unchecked(RefVec::new_bytes(&[]));

    const DEVICE_FIRMWARE_BUILD_RECORD: MaxLen<RefVec<'static, u8>, 512> =
        MaxLen::new_unchecked(RefVec::new_bytes(&[]));

    fn device_board_board(&self) -> BoardSummary<'_> {
        BoardSummary {
            name: MaxLen::new_unchecked("Portwright B153"),
            revision: MaxLen::new_unchecked(&self.state.revision),
            revision_source: RevisionSource::Assumed,
            variant: MaxLen::new_unchecked(match self.state.variant {
                BoardVariant::Main => "Main",
                BoardVariant::Plus => "Plus",
                _ => "Unknown",
            }),
            bom_variant: MaxLen::new_unchecked(""),
            serial: MaxLen::new_unchecked(self.state.serial.as_str()),
            build_date: None,
        }
    }

    fn device_uid_ids(&self) -> MaxLen<RefVec<'_, ww_uid::UniqueId<'_>>, 4> {
        MaxLen::new_unchecked(RefVec::Slice { slice: &self.uid })
    }

    const DEVICE_LABEL_CAPABILITIES: ww_user_info::UserInfoCaps = ww_user_info::UserInfoCaps {
        name_max: ww_user_info::NameMax::bounded(32),
        notes_max: ww_user_info::NotesMax::bounded(256),
        persistent: false,
    };

    fn device_counters_info(&self) -> ww_counters::CountersInfo<'_> {
        ww_counters::CountersInfo {
            format: 2,
            ram: ww_counters::BufferInfo {
                used_words: ww_si::Fixed::new(0),
                capacity_words: ww_si::Fixed::new(0),
            },
            backup: None,
            build_id: MaxLen::new_unchecked(RefVec::new_bytes(&[])),
        }
    }

    const DEVICE_LOG_DEFMT: ww_log::DefmtInfo<'static> = ww_log::DefmtInfo {
        encoding: ww_log::DefmtEncoding::Rzcobs,
        build_id: MaxLen::new_unchecked(RefVec::new_bytes(&[])),
    };

    const LEDS_NAMES: RefVec<'static, &'static str> = RefVec::Slice {
        slice: &["power", "status"],
    };
}

pub mod api_impl {
    wire_weaver::ww_codegen!(
        portwright_api :: PortwrightApi for super::MockServer,
        server = true, no_alloc = true, use_async = true,
        method_model = "_=immediate",
        property_model = "_=get_set",
        const_model = "BOARD|IDS|INFO|FIRMWARE=fn",
        // as the firmware: no I2C slave mode (ww_i2c STD-35), its group answers Unimplemented; no board reworks list,
        // no stream of the counters
        omit = [
            "device.board.REWORKS",
            "device.board.set_reworks",
            "device.counters.watch",
            "i2c.slave",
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
            "can.test_pins",
        ],
        observe_elements = 2,
        introspect = "with_docs",
        // as the firmware (FW-78): the bundle is kept as LZ4 blocks, the client decompresses (WireWeaver INT-16)
        introspect_compression = "lz4",
        // for `numbers`: the introspection bytes leave out the types of other crates
        bundle = "no_docs",
    );
}

/// The plug bank's pin index at `chain`, `None` for the header bank.
fn bank_index(chain: [ww_client_server::ResourceIndex; 2]) -> Option<(Bank, u32)> {
    Some((Bank::at(chain[0].get().0)?, chain[1].get().0))
}

fn gpio_level(high: bool) -> ww_gpio::Level {
    if high {
        ww_gpio::Level::High
    } else {
        ww_gpio::Level::Low
    }
}

impl MockServer {
    /// `set_output_level` / `toggle` of a bank pin: its output register to `to(was)`, in its current mode.
    fn plug_output(
        &mut self,
        chain: [ww_client_server::ResourceIndex; 2],
        to: impl FnOnce(bool) -> bool,
    ) -> RpcResult<Result<(), CommonError<'static, Cause>>> {
        let Some((bank, index)) = bank_index(chain) else {
            return Unimplemented.into();
        };
        let Some(pin) = self.state.bank_pin(bank, index) else {
            return Unimplemented.into();
        };
        let high = to(pin.output);
        if bank == Bank::Plug {
            return Ready(self.state.set_plug_output(index as usize, high));
        }
        if matches!(pin.mode, ww_gpio::Mode::Custom(_)) {
            return Ready(Err(CommonError::Refused {
                reason: Detail::Typed(Cause::PinOnAlternate),
            }));
        }
        Ready(self.bank_gpio_change(bank, index, pin.mode, pin.pull, Some(high)))
    }
}

/// The rate `uart[]` runs at for `baud`, as the firmware's divider on 64 MHz sets it, `None` for what it can't do:
/// a rate outside 4 Bd ..= 8 Mbaud, data bits other than 7 or 8, an IO level other than VIO (`vio_mv`).
fn line_rate(
    baud: &ww_si::Baud,
    data_bits: ww_uart::DataBits,
    io_level: Option<&ww_si::Volt>,
    vio_mv: u16,
) -> Option<u32> {
    let baud = baud.to_in::<u32>(
        ww_si::Prefix::Unit,
        ww_si::Rounding::Truncate,
        ww_si::Overflow::Checked,
    )?;
    let div = (64_000_000 + baud / 2) / baud.max(1);
    let level_ok = io_level.is_none_or(|v| {
        v.to_in::<u32>(
            ww_si::Prefix::Milli,
            ww_si::Rounding::Truncate,
            ww_si::Overflow::Checked,
        ) == Some(u32::from(vio_mv))
    });
    let bits_ok = matches!(
        data_bits,
        ww_uart::DataBits::Eight | ww_uart::DataBits::Seven
    );
    ((8..0x1_0000).contains(&div) && level_ok && bits_ok).then(|| (64_000_000 + div / 2) / div)
}

/// `NoPower` of `uart[0]` while the back-feed guard parks it.
fn no_power() -> CommonError<'static, Cause> {
    CommonError::NoPower {
        rail: Detail::Typed(Cause::PlugVbus),
    }
}

/// The channels of the firmware's `adc` (`fw/portwright/src/ww/adc.rs`, API-12), in its order.
const ADC_CHANNELS: [(&str, AdcUnit); 9] = [
    ("vbus_in", AdcUnit::Volt),
    ("current", AdcUnit::Ampere),
    ("vdda", AdcUnit::Volt),
    ("temperature", AdcUnit::Kelvin),
    ("button", AdcUnit::Volt),
    ("h0", AdcUnit::Volt),
    ("sbu1", AdcUnit::Volt),
    ("sbu2", AdcUnit::Volt),
    ("vbus_plug", AdcUnit::Volt),
];

#[derive(Clone, Copy)]
enum AdcUnit {
    Volt,
    Ampere,
    Kelvin,
}

const fn adc_channel_info(index: usize, board_calibrated: bool) -> ww_adc::ChannelInfo<'static> {
    let (name, unit) = ADC_CHANNELS[index];
    use ww_si::{SIExpr, units};
    let (expr, min, max) = match unit {
        // the two VBUS channels, behind a divider
        AdcUnit::Volt if index == 0 || index == ADC_CHANNELS.len() - 1 => {
            (<units::Volt as ww_si::Unit>::EXPR, 0, 25_800)
        }
        AdcUnit::Volt => (<units::Volt as ww_si::Unit>::EXPR, 0, 3_600),
        AdcUnit::Ampere => (<units::Ampere as ww_si::Unit>::EXPR, -7_200, 7_200),
        AdcUnit::Kelvin => (<units::Kelvin as ww_si::Unit>::EXPR, 233_150, 398_150),
    };
    // as the firmware: the unit by its identity, which every host's table of built-in units lists
    let unit = match expr.def() {
        Some(def) => SIExpr::Ref(def.id),
        None => SIExpr::named(expr),
    };
    ww_adc::ChannelInfo {
        name: MaxLen::new_unchecked(name),
        unit,
        prefix: ww_si::Prefix::Milli,
        min: ww_adc::NumericValue::I32(min),
        max: ww_adc::NumericValue::I32(max),
        bits: ww_si::Fixed::new(12),
        // as the firmware: the channels of the meter
        calibrated: board_calibrated && matches!(index, 0 | 1 | 8),
        raw_to_value: None,
    }
}

const fn adc_info(board_calibrated: bool) -> [ww_adc::ChannelInfo<'static>; ADC_CHANNELS.len()] {
    [
        adc_channel_info(0, board_calibrated),
        adc_channel_info(1, board_calibrated),
        adc_channel_info(2, board_calibrated),
        adc_channel_info(3, board_calibrated),
        adc_channel_info(4, board_calibrated),
        adc_channel_info(5, board_calibrated),
        adc_channel_info(6, board_calibrated),
        adc_channel_info(7, board_calibrated),
        adc_channel_info(8, board_calibrated),
    ]
}

static ADC_INFO: [ww_adc::ChannelInfo<'static>; ADC_CHANNELS.len()] = adc_info(false);
static ADC_INFO_CALIBRATED: [ww_adc::ChannelInfo<'static>; ADC_CHANNELS.len()] = adc_info(true);

impl MockServer {
    /// A timed cycle ([`MockState::run_cycle`]) with what changes on the server's side.
    fn timed_cycle(
        &mut self,
        t: portwright_board::power::Timed,
        release_sbu: bool,
        supply_seen: bool,
    ) -> Result<Option<u32>, wire_weaver::Error<'static, portwright_api::PowerError, Cause>> {
        self.state.check_cycle().map_err(|e| refusal(e.into()))?;
        if release_sbu {
            self.release_sbu();
        }
        let ended = self.state.run_cycle(t, supply_seen);
        self.mark_changed_plug_vbus();
        self.mark_changed_meter_reading();
        ended.map_err(|e| refusal(e.into()))
    }
}

/// VIO is off: the SBU lines have no supply.
pub(super) fn no_vio() -> CommonError<'static, Cause> {
    CommonError::NoPower {
        rail: Detail::Typed(Cause::Vio),
    }
}

/// An action of the button this firmware does not know.
fn unknown_action() -> CommonError<'static, Cause> {
    CommonError::InvalidArgument {
        arg: ww_si::Index::new(0),
        reason: Detail::text("unknown button action"),
    }
}

/// The refusal of the functions on the I/O expander while it does not answer.
pub(super) fn expander_refused() -> CommonError<'static, Cause> {
    CommonError::Refused {
        reason: Detail::Typed(Cause::ExpanderBus),
    }
}

/// A cycle that didn't start, as the firmware answers it (`fw/portwright/src/ww/plug.rs`).
fn cycle_refused(
    e: portwright_board::power::CycleError,
    off_range_us: (u32, u32),
) -> wire_weaver::Error<'static, portwright_api::PowerError, Cause> {
    refusal(portwright_board::power::cycle_error(e, off_range_us))
}

/// What the board logic refused, as the firmware answers it (`fw/portwright/src/ww/plug.rs`).
fn refusal(e: Refusal) -> wire_weaver::Error<'static, PowerError, Cause> {
    match e {
        Refusal::Power(e) => e.into(),
        Refusal::Refused(cause) => wire_weaver::Error::Common(CommonError::Refused {
            reason: Detail::Typed(cause),
        }),
    }
}
