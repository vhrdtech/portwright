//! `can[]` of the mock (API-31) on the firmware's own rules (`portwright_board::can`): the plug (0) and the header (1),
//! each with a second node on its bus ([`CanNode`]) that acknowledges and answers.

use std::collections::VecDeque;

use portwright_api::{Cause, SbuFunction, VbusState};
pub use portwright_board::can::Port;
use portwright_board::can::filter::{HwAction, HwFilter, HwFilters, HwMatch};
use portwright_board::can::observed::Teller;
use portwright_board::can::{
    self as rules, ConfigError, HwConfig, HwState, Permit, Recovery, Silenced, TxPlan,
};
use portwright_board::pins::{Denied, Holder};
use wire_weaver::prelude::*;
use ww_can_bus::{
    CanConfig, CanError, CanId, Capabilities, ErrorState, FilterConfig, Frame, FrameKind, Mode,
    ProtocolError, ProtocolStatus, RxFrame, Status, TxEvent, TxFrame, TxMarker, TxOutcome,
};
use ww_client_server::{ResourceIndex, StreamSideband};
use ww_si::Second;
use ww_stream::sink::SinkCredit;
use ww_stream::tx::Counted;

use super::server::{MockServer, api_impl, no_vio};
use super::{FirmwareVariant, MockState, common_error};

/// Credit of `can[].tx` in bytes, as the firmware's.
pub(crate) const TX_CREDIT: u32 = 2048;
/// Received frames that wait for the host, as the firmware's queue holds of the longest ones.
const RX_FRAMES: u16 = 109;
/// Frames to send that wait, as the firmware's queue holds of the longest ones.
const TX_FRAMES: u16 = 81;
/// VIO the header's receiver needs, as in the firmware.
const HEADER_VIO_MIN_MV: u16 = 3_000;
/// Transmit error counter of a node nobody acknowledges: it stops at error passive (ISO 11898-1, 12.1.4.2).
const TEC_PASSIVE: u8 = 128;

type Error = wire_weaver::Error<'static, CanError, Cause>;
type Refusal = CommonError<'static, Cause>;

/// What an observer of `can[].status` hears a change of, as in the firmware: the error state, the configuration, the mode
/// in effect, and why the port is silenced.
type Told = (ErrorState, HwConfig, Mode, Option<Refusal>);

/// A frame on the mock's bus.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanFrame {
    pub id: CanId,
    pub kind: FrameKind,
    pub data: Vec<u8>,
}

/// The second node on a port's bus. It acknowledges every frame at its bit rates, and answers each data frame with the
/// same data on the next ID, a remote frame with zeroes of the asked length on the same ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CanNode {
    /// It is on the bus.
    pub connected: bool,
    /// It sends answers; it acknowledges either way.
    pub answers: bool,
    /// Its nominal bit rate; `None` follows the port's.
    pub bit_rate: Option<u32>,
    /// It takes FD frames. A classic node destroys them with error frames.
    pub fd: bool,
    /// What it received.
    pub heard: Vec<CanFrame>,
}

impl Default for CanNode {
    fn default() -> Self {
        CanNode {
            connected: true,
            answers: true,
            bit_rate: None,
            fd: true,
            heard: vec![],
        }
    }
}

/// What waits to go out on `can[].rx`.
#[derive(Clone, Debug)]
enum Queued {
    Frame {
        frame: CanFrame,
        /// The filter element that took it.
        element: Option<u8>,
        at_us: u64,
    },
    Lost(u32),
}

/// A frame on its way to the bus.
#[derive(Clone, Debug)]
struct Pending {
    frame: CanFrame,
    marker: Option<TxMarker>,
    credit: u32,
}

/// A port of `can[]`.
#[derive(Clone, Debug)]
pub struct CanPort {
    /// What `configure` set.
    hw: HwConfig,
    filters: HwFilters,
    errors: HwState,
    last_error: Option<ProtocolError>,
    /// When it went bus-off, on the mock's clock.
    bus_off_us: u64,
    /// The other node.
    pub node: CanNode,
    /// Received and not sent to the host yet.
    received: VecDeque<Queued>,
    /// Frames nobody acknowledged yet.
    pending: VecDeque<Pending>,
    /// What became of marked frames, not sent to the host yet, with the time.
    done: VecDeque<(TxEvent, u64)>,
    /// Credit to give back.
    freed: u32,
}

impl Default for CanPort {
    fn default() -> Self {
        CanPort {
            hw: HwConfig::OFF,
            filters: HwFilters::ACCEPT_ALL,
            errors: HwState::default(),
            last_error: None,
            bus_off_us: 0,
            node: CanNode::default(),
            received: VecDeque::new(),
            pending: VecDeque::new(),
            done: VecDeque::new(),
            freed: 0,
        }
    }
}

impl CanPort {
    /// The dongle lost this many frames after those it received, as with a full queue.
    pub fn lose(&mut self, frames: u32) {
        if let Some(Queued::Lost(n)) = self.received.back_mut() {
            *n = n.saturating_add(frames);
        } else {
            self.received.push_back(Queued::Lost(frames));
        }
    }

    /// Other nodes' errors drive the port bus-off, at `now_us` of [`MockServer::clock_us`].
    pub fn go_bus_off(&mut self, now_us: u64) {
        self.errors = HwState {
            bus_off: true,
            passive: true,
            warning: true,
            tec: 0,
            rec: 0,
        };
        self.last_error = Some(ProtocolError::Bit0);
        self.bus_off_us = now_us;
    }

    /// What `configure` set.
    pub fn config(&self) -> &HwConfig {
        &self.hw
    }

    pub(super) fn stop(&mut self) {
        self.hw = HwConfig::OFF;
        self.restart();
    }

    /// The controller starts anew: its counters are zero.
    fn restart(&mut self) {
        self.errors = HwState::default();
        self.last_error = None;
    }

    /// A frame is done: its credit goes back, and its outcome to a host that marked it.
    fn finish(&mut self, sent: &Pending, outcome: TxOutcome, now_us: u64) {
        self.freed = self.freed.saturating_add(sent.credit);
        if let Some(marker) = sent.marker {
            let event = TxEvent {
                marker: Some(marker),
                id: sent.frame.id,
                outcome,
                queued: None,
            };
            self.done.push_back((event, now_us));
        }
    }

    fn drop_pending(&mut self, outcome: TxOutcome, now_us: u64) -> u32 {
        let dropped = core::mem::take(&mut self.pending);
        for sent in &dropped {
            self.finish(sent, outcome, now_us);
        }
        dropped.len() as u32
    }

    /// The node hears the port and the port hears the node.
    fn node_agrees(&self) -> bool {
        self.node.connected
            && self
                .node
                .bit_rate
                .is_none_or(|rate| rate == rules::bit_rate(&self.hw.nominal))
    }

    /// Takes a frame from the bus through the filters.
    fn receive(&mut self, frame: CanFrame, now_us: u64) {
        let Some(element) = accepted_by(&self.filters, &frame) else {
            return;
        };
        if self.received.len() >= usize::from(RX_FRAMES) {
            self.lose(1);
        } else {
            self.received.push_back(Queued::Frame {
                frame,
                element,
                at_us: now_us,
            });
        }
    }

    /// Bus-off that ends by itself.
    fn recovers(&self) -> bool {
        self.errors.bus_off && matches!(self.hw.recovery, Recovery::AfterMs(_))
    }

    /// Bus-off ends by itself when the configuration says so.
    fn recover_in_time(&mut self, now_us: u64) {
        if let Recovery::AfterMs(ms) = self.hw.recovery
            && self.errors.bus_off
            && now_us.saturating_sub(self.bus_off_us) >= u64::from(ms) * 1_000
        {
            self.restart();
        }
    }

    /// Sends what waits, as far as the bus takes it in `mode`.
    fn send_pending(&mut self, mode: Mode, now_us: u64) {
        self.recover_in_time(now_us);
        if !rules::mode_sends(mode) {
            self.drop_pending(TxOutcome::Rejected, now_us);
            return;
        }
        if self.errors.bus_off {
            return;
        }
        while let Some(sent) = self.pending.pop_front() {
            let frame = sent.frame.clone();
            let mut outcome = TxOutcome::Sent;
            let is_fd = matches!(frame.kind, FrameKind::Fd { .. });
            let heard =
                rules::mode_uses_pins(mode) && self.node_agrees() && (self.node.fd || !is_fd);
            let is_loopback = matches!(mode, Mode::InternalLoopback | Mode::ExternalLoopback);
            if heard {
                self.node.heard.push(frame.clone());
            }
            if is_loopback {
                self.receive(frame, now_us);
            } else if heard {
                self.errors.tec = self.errors.tec.saturating_sub(1);
                self.errors.passive = self.errors.tec >= TEC_PASSIVE;
                if self.node.answers {
                    self.receive(answer(frame), now_us);
                }
            } else {
                self.errors.tec = TEC_PASSIVE;
                self.errors.passive = true;
                self.errors.warning = true;
                self.last_error = Some(if self.node_agrees() {
                    ProtocolError::Form
                } else {
                    ProtocolError::Ack
                });
                if !self.hw.one_shot {
                    self.pending.push_front(sent);
                    return;
                }
                outcome = TxOutcome::Failed;
            }
            self.finish(&sent, outcome, now_us);
        }
        if self.errors.tec < TEC_PASSIVE {
            self.errors.warning = false;
        }
    }
}

/// The filter element that takes `frame` (`Some(None)`: none, but such frames are accepted), `None` when it is rejected.
fn accepted_by(filters: &HwFilters, frame: &CanFrame) -> Option<Option<u8>> {
    if filters.reject_remote && matches!(frame.kind, FrameKind::Remote { .. }) {
        return None;
    }
    let (list, non_matching): (&[Option<HwFilter>], _) = if frame.id.is_extended() {
        (&filters.extended, filters.non_matching_extended)
    } else {
        (&filters.standard, filters.non_matching_standard)
    };
    let raw = frame.id.raw();
    for (element, filter) in (0..).zip(list.iter().flatten()) {
        let matches = match filter.matching {
            HwMatch::Range { from, to } => (from..=to).contains(&raw),
            HwMatch::Exact(id) => id == raw,
            HwMatch::Mask { id, mask } => id & mask == raw & mask,
        };
        if matches {
            return match filter.action {
                HwAction::Fifo { .. } => Some(Some(element)),
                HwAction::Reject => None,
            };
        }
    }
    non_matching.map(|_| None)
}

/// What [`CanNode`] answers to `frame`.
fn answer(frame: CanFrame) -> CanFrame {
    if let FrameKind::Remote { len } = frame.kind {
        return CanFrame {
            id: frame.id,
            kind: FrameKind::Data,
            data: vec![0; len.value().into()],
        };
    }
    let next = frame.id.raw() + 1;
    let id = if frame.id.is_extended() {
        CanId::extended(next)
    } else {
        u16::try_from(next).ok().and_then(CanId::standard)
    };
    CanFrame {
        // the highest ID answers on itself
        id: id.unwrap_or(frame.id),
        ..frame
    }
}

fn planned(plan: &TxPlan, frame: &Frame<'_>) -> CanFrame {
    CanFrame {
        id: frame.id,
        kind: frame.kind,
        data: plan.data().to_vec(),
    }
}

const fn holder(port: Port) -> Holder {
    match port {
        Port::Plug => Holder::PlugCan,
        Port::Header => Holder::HeaderCan,
    }
}

impl MockState {
    fn can_permit(&self, port: Port) -> Permit {
        Permit {
            clock: self.can_clock,
            target_powered: port == Port::Header || self.plug_vbus == VbusState::On,
        }
    }

    /// The mode `can[port]` runs in now: listen-only while it may not drive.
    pub fn can_mode(&self, port: Port) -> Mode {
        rules::effective(self.can[port as usize].hw.mode, self.can_permit(port))
    }

    /// `can[0]` drives SBU2.
    pub(super) fn plug_can_drives(&self) -> bool {
        rules::mode_drives(self.can_mode(Port::Plug))
    }

    /// Takes `port` off its bus and gives its pins back.
    pub(super) fn stop_can(&mut self, port: Port) {
        self.can[port as usize].stop();
        match port {
            Port::Plug if self.sbu_function == SbuFunction::Can => {
                self.sbu_function = SbuFunction::Off;
                self.follow_sbu();
            }
            Port::Plug => {}
            Port::Header => self.claims.release(Holder::HeaderCan),
        }
    }

    /// Sets `port` up as the firmware's port task does.
    fn start_can(&mut self, port: Port, hw: HwConfig) -> Result<(), Refusal> {
        if !rules::mode_uses_pins(hw.mode) {
            self.stop_can(port);
            self.can[port as usize].hw = hw;
            return Ok(());
        }
        match port {
            Port::Plug => self.take_sbu(SbuFunction::Can)?,
            Port::Header => {
                let in_use = |by| common_error(Denied::InUse(by));
                self.claims_now().claim(holder(port)).map_err(in_use)?;
                self.claims.claim(holder(port)).map_err(in_use)?;
            }
        }
        self.can[port as usize].hw = hw;
        self.can[port as usize].restart();
        self.check_can_lines(port)?;
        self.can_silenced(port)
    }

    /// `Err`: why the port only listens while it was asked to drive.
    fn can_silenced(&self, port: Port) -> Result<(), Refusal> {
        let asked = self.can[port as usize].hw.mode;
        self.can_permit(port).check(asked).map_err(|s| match s {
            Silenced::Clock => wrong_state(Cause::CanClock),
            Silenced::TargetUnpowered => CommonError::NoPower {
                rail: Detail::Typed(Cause::PlugVbus),
            },
        })
    }

    fn check_can_lines(&mut self, port: Port) -> Result<(), Refusal> {
        let vio_mv = self.line_mv();
        if vio_mv == 0 {
            return Err(no_vio());
        }
        match port {
            Port::Plug => {
                self.check_sbu_supplies()?;
                self.check_sbu_path()
            }
            Port::Header if vio_mv < HEADER_VIO_MIN_MV => Err(wrong_state(Cause::Vio)),
            Port::Header => Ok(()),
        }
    }

    fn configure_can(&mut self, port: Port, hw: HwConfig) -> Result<(), Refusal> {
        let result = self.start_can(port, hw);
        if result.is_err() {
            self.stop_can(port);
        }
        result
    }

    fn can_status(&mut self, port: Port, now_us: u64) -> Status {
        let mode = self.can_mode(port);
        let p = &mut self.can[port as usize];
        p.recover_in_time(now_us);
        rules::status(mode, p.errors, p.last_error, None)
    }

    /// The other node of `port` sends `frame`, at `now_us` of [`MockServer::clock_us`]. It is lost on a port that does
    /// not listen.
    pub fn can_node_sends(&mut self, port: Port, frame: CanFrame, now_us: u64) {
        let mode = self.can_mode(port);
        let p = &mut self.can[port as usize];
        if rules::mode_uses_pins(mode) && mode != Mode::ExternalLoopback && p.node_agrees() {
            p.receive(frame, now_us);
        }
    }
}

fn wrong_state(reason: Cause) -> Refusal {
    CommonError::WrongState {
        reason: Detail::Typed(reason),
    }
}

fn wrong_state_text(reason: &'static str) -> Error {
    CommonError::WrongState {
        reason: Detail::text(reason),
    }
    .into()
}

fn config_error(e: ConfigError) -> Error {
    match e {
        ConfigError::Unsupported => CommonError::Unsupported.into(),
        ConfigError::Invalid(reason) => CommonError::InvalidArgument {
            arg: ww_si::Index::new(0),
            reason: Detail::Typed(reason),
        }
        .into(),
        ConfigError::OutOfFilters { max } => CanError::OutOfFilters {
            max: ww_si::Fixed::new(max),
        }
        .into(),
    }
}

fn port(index_chain: [ResourceIndex; 1]) -> Port {
    if index_chain[0].get().0 == 0 {
        Port::Plug
    } else {
        Port::Header
    }
}

/// The streams of `can[]`, and what observers of the ports' state know.
pub(crate) struct CanStreams {
    rx: [Counted; 2],
    tx: [SinkCredit; 2],
    events: [Counted; 2],
    tellers: [Teller<Told>; 2],
    /// Observers are being answered: a silenced port gives its value to them, where a read gets the reason.
    pub(crate) is_for_observers: bool,
}

impl CanStreams {
    pub(crate) fn new() -> Self {
        CanStreams {
            rx: [Counted::new(), Counted::new()],
            tx: [SinkCredit::new(TX_CREDIT), SinkCredit::new(TX_CREDIT)],
            events: [Counted::new(), Counted::new()],
            tellers: [const { Teller::new((ErrorState::Stopped, HwConfig::OFF, Mode::Off, None)) };
                2],
            is_for_observers: false,
        }
    }

    /// The link is down.
    pub(crate) fn detach(&mut self) {
        self.rx.iter_mut().for_each(Counted::detach);
        self.tx.iter_mut().for_each(SinkCredit::close);
        self.events.iter_mut().for_each(Counted::detach);
    }
}

// ---- ww_can_bus::Can at can[] ----

impl MockServer {
    pub(super) fn valid_indices_root_can(&mut self) -> ValidIndices<'_> {
        ValidIndices::range_u32(0..2)
    }

    /// The standard firmware leaves `can[]` out: every item answers `Unimplemented`.
    fn is_can_left_out(&self) -> bool {
        self.state.firmware_variant != FirmwareVariant::Lab
    }

    pub(super) async fn can_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ResourceIndex; 1],
    ) -> RpcResult<Capabilities<'_>> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        Ready(rules::capabilities(RX_FRAMES, TX_FRAMES))
    }

    pub(super) async fn can_configure(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
        config: CanConfig,
    ) -> RpcResult<Result<CanConfig, Error>> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        let port = port(index_chain);
        let hw = match rules::resolve(port, &config) {
            Ok(hw) => hw,
            Err(e) => return Ready(Err(config_error(e))),
        };
        let result = self.set_can(port, hw, cx).await;
        Ready(result.map(|()| hw.to_config(hw.mode)))
    }

    async fn set_can(
        &mut self,
        port: Port,
        hw: HwConfig,
        out: &mut impl EventOut,
    ) -> Result<(), Error> {
        let sbu = self.state.sbu_function;
        let result = self.state.configure_can(port, hw);
        if self.state.sbu_function != sbu {
            self.mark_changed_sbu_function();
        }
        self.send_can(out).await;
        result.map_err(Error::from)
    }

    pub(super) async fn can_config(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<CanConfig> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        let port = port(index_chain);
        let hw = self.state.can[port as usize].hw;
        Ready(hw.to_config(self.state.can_mode(port)))
    }

    pub(super) async fn get_can_status(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> GetResult<Status, CommonError<'_, Cause>> {
        if self.is_can_left_out() {
            return GetResult::Unimplemented;
        }
        let port = port(index_chain);
        match self.state.can_silenced(port) {
            Err(why) if !self.can.is_for_observers => GetError(why),
            _ => Value(self.state.can_status(port, self.clock_us)),
        }
    }

    pub(super) async fn can_rx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ResourceIndex; 1],
    ) -> RpcResult<()> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        Ready(())
    }

    pub(super) async fn close_can_rx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ResourceIndex; 1],
    ) {
    }

    pub(super) async fn stream_can_rx(&mut self, index_chain: [ResourceIndex; 1]) -> &mut Counted {
        &mut self.can.rx[port(index_chain) as usize]
    }

    pub(super) async fn can_tx_events(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ResourceIndex; 1],
    ) -> RpcResult<()> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        Ready(())
    }

    pub(super) async fn close_can_tx_events(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ResourceIndex; 1],
    ) {
    }

    pub(super) async fn stream_can_tx_events(
        &mut self,
        index_chain: [ResourceIndex; 1],
    ) -> &mut Counted {
        &mut self.can.events[port(index_chain) as usize]
    }

    pub(super) fn credit_can_tx(&mut self, index_chain: [ResourceIndex; 1]) -> &mut SinkCredit {
        &mut self.can.tx[port(index_chain) as usize]
    }

    pub(super) async fn sideband_can_tx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ResourceIndex; 1],
        _sideband: StreamSideband,
    ) -> Option<StreamSideband> {
        None
    }

    pub(super) async fn write_can_tx(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
        value: TxFrame<'_>,
    ) {
        let port = port(index_chain);
        let credit = self.can.tx[port as usize].last_item_len();
        let mode = self.state.can_mode(port);
        let p = &mut self.state.can[port as usize];
        match rules::tx_plan(&value.frame, &p.hw, mode) {
            Ok(plan) => p.pending.push_back(Pending {
                frame: planned(&plan, &value.frame),
                marker: value.marker,
                credit,
            }),
            Err(_) => {
                let refused = Pending {
                    frame: CanFrame {
                        id: value.frame.id,
                        kind: value.frame.kind,
                        data: Vec::new(),
                    },
                    marker: value.marker,
                    credit,
                };
                p.finish(&refused, TxOutcome::Rejected, self.clock_us);
            }
        }
        self.send_can(cx).await;
    }

    pub(super) async fn can_set_mode(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
        mode: Mode,
    ) -> RpcResult<Result<Mode, Error>> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        let port = port(index_chain);
        let hw = self.state.can[port as usize].hw;
        if hw == HwConfig::OFF && mode != Mode::Off {
            return Ready(Err(wrong_state_text("not configured")));
        }
        let hw = match rules::with_mode(&hw, mode) {
            Ok(hw) => hw,
            Err(e) => return Ready(Err(config_error(e))),
        };
        let result = self.set_can(port, hw, cx).await;
        Ready(result.map(|()| mode))
    }

    pub(super) async fn can_recover(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<Result<(), Error>> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        let port = port(index_chain);
        let p = &mut self.state.can[port as usize];
        if !p.errors.bus_off {
            return Ready(Err(wrong_state_text("not bus-off")));
        }
        p.restart();
        self.send_can(cx).await;
        Ready(Ok(()))
    }

    pub(super) async fn can_tx_abort(
        &mut self,
        cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<ww_si::Fixed<ww_si::units::Frame, ww_si::prefix::One, u32>> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        let p = &mut self.state.can[port(index_chain) as usize];
        let dropped = p.drop_pending(TxOutcome::Aborted, self.clock_us);
        self.send_can(cx).await;
        Ready(ww_si::Fixed::new(dropped))
    }

    pub(super) async fn can_protocol_status(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<ProtocolStatus> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        /// `PSR.ACT` of a controller on an idle bus
        const IDLE: u8 = 1;
        let port = port(index_chain);
        let status = self.state.can_status(port, self.clock_us);
        let runs = rules::mode_runs(self.state.can_mode(port));
        // a read takes the last error, as `PSR.LEC` does
        self.state.can[port as usize].last_error = None;
        Ready(ProtocolStatus {
            status,
            activity: rules::activity(if runs { IDLE } else { 0 }),
            error_log: runs.then(|| ww_si::Fixed::new(0)),
            last_fd_frame: None,
            protocol_exception: false,
            tdc_value: None,
            memory_errors: None,
        })
    }

    pub(super) async fn can_set_filters(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
        filters: FilterConfig<'_>,
    ) -> RpcResult<Result<(), Error>> {
        if self.is_can_left_out() {
            return RpcResult::Unimplemented;
        }
        let mut filled = HwFilters::ACCEPT_ALL;
        if let Err(e) = filled.fill(&filters) {
            return Ready(Err(config_error(e)));
        }
        self.state.can[port(index_chain) as usize].filters = filled;
        Ready(Ok(()))
    }

    /// Marks `can[].status` of a port when it changed, not more often than [`Teller`] lets it.
    pub(crate) fn mark_can(&mut self) {
        for port in Port::ALL {
            let i = port as usize;
            let state = self.state.can_status(port, self.clock_us).state;
            let hw = self.state.can[i].hw;
            let told = (
                state,
                hw,
                self.state.can_mode(port),
                self.state.can_silenced(port).err(),
            );
            if self.can.tellers[i].look(self.clock_us, told) {
                self.mark_changed_can_status([ResourceIndex::new(UNib32(port.index()))]);
            }
        }
    }

    /// The state of a port changes without a request: a bus-off ends, or a change waits to be told.
    pub(crate) fn can_changes_in_time(&self) -> bool {
        self.can.tellers.iter().any(|t| t.due_us().is_some())
            || self.state.can.iter().any(CanPort::recovers)
    }

    /// Puts waiting frames on the bus, and sends the host what the ports received and the credit of what they sent.
    pub(super) async fn send_can(&mut self, out: &mut impl EventOut) {
        for port in Port::ALL {
            let i = port as usize;
            let mode = self.state.can_mode(port);
            let p = &mut self.state.can[i];
            p.send_pending(mode, self.clock_us);
            while let Some(queued) = p.received.pop_front() {
                let (frame, element, at_us) = match queued {
                    Queued::Frame {
                        frame,
                        element,
                        at_us,
                    } => (frame, element, at_us),
                    Queued::Lost(n) => {
                        self.can.rx[i].lost(n.into());
                        continue;
                    }
                };
                let filter = element.and_then(|e| p.filters.host_index(frame.id.is_extended(), e));
                let item = RxFrame {
                    frame: Frame {
                        id: frame.id,
                        kind: frame.kind,
                        data: MaxLen::new_unchecked(RefVec::new_bytes(&frame.data)),
                    },
                    filter,
                };
                _ = api_impl::stream_data_ser()
                    .can(i as u32)
                    .rx_send(
                        &mut self.can.rx[i],
                        &item,
                        1,
                        Some(Second::micro(at_us)),
                        out,
                    )
                    .await;
            }
            for (event, at_us) in core::mem::take(&mut p.done) {
                _ = api_impl::stream_data_ser()
                    .can(i as u32)
                    .tx_events_send(
                        &mut self.can.events[i],
                        &event,
                        1,
                        Some(Second::micro(at_us)),
                        out,
                    )
                    .await;
            }
            self.can.tx[i].free(core::mem::take(&mut p.freed));
            if let Some(ack) = self.can.tx[i].take_ack() {
                _ = api_impl::stream_data_ser()
                    .can(i as u32)
                    .tx_sideband_send(ack, out)
                    .await;
            }
        }
    }
}
