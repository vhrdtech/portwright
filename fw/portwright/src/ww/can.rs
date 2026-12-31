//! `can[]` (API-31, FW-36, feature `can`): `ww_can_bus::Can` on the plug (0) and the header (1). `portwright_board::can`
//! checks what the host asks, a port's task (`src/can/port.rs`) sets it up, and frames go through the queues of
//! `src/can.rs`.
//!
//! Left out (`omit` in `mod.rs`): bus errors, bus load, timing detection, memory layout, dedicated buffers,
//! transceiver, termination and test pins. `status` is observed: an interrupt or a task sets a flag, and
//! `can_tell` marks a change for every client, at most ten a second.

use super::clients::{Servers, open_answer, owner_or_usb};
use super::{Context, ServerState};
use crate::can::driver::{self, Command, Reply};
use crate::can::port;
use cnt::cnt;
use portwright_api::Cause;
use portwright_board::can::observed::Teller;
use portwright_board::can::queue::{DATA_MAX, FrameMeta, Outcome, Popped};
use portwright_board::can::{self as rules, ConfigError, HwConfig, HwState, Port, TxReject};
use portwright_board::clients::Owner;
use portwright_board::per_port;
use portwright_board::per_port::PerPort;
use wire_weaver::prelude::*;
use ww_can_bus::{
    CanConfig, CanError, CanId, Capabilities, ErrorState, FdFrameFlags, FilterConfig, Frame,
    FrameKind, Mode, ProtocolStatus, RxFrame, Second, Status, TxEvent, TxMarker,
};
use ww_client_server::{ResourceIndex, StreamSideband};
use ww_stream::sink::SinkCredit;
use ww_stream::tx::Counted;

use super::clients::Client;

/// Received frames passed on per port and turn of the server task, so requests keep being served.
const RX_PER_TURN: usize = 64;

type Error<'a> = wire_weaver::Error<'a, CanError, Cause>;

/// What an observer of `can[].status` hears a change of: the error state, the configuration, the mode in effect, and why
/// the port is silenced. The counters move with every frame and don't count.
type Told = (
    ErrorState,
    HwConfig,
    Mode,
    Option<CommonError<'static, Cause>>,
);

/// A port after boot.
const AT_BOOT: Told = (ErrorState::Stopped, HwConfig::OFF, Mode::Off, None);

/// The server's side of the ports' streams, and what observers of their state know.
pub(super) struct CanStreams {
    pub(super) rx: PerPort<Counted>,
    pub(super) tx: PerPort<SinkCredit>,
    pub(super) events: PerPort<Counted>,
    pub(super) rx_owner: PerPort<Owner<Client>>,
    pub(super) tx_owner: PerPort<Owner<Client>>,
    pub(super) events_owner: PerPort<Owner<Client>>,
    tellers: PerPort<Teller<Told>>,
    /// Observers are being answered: a silenced port gives its value to them, where a read gets the reason. An error
    /// would send them nothing.
    pub(super) is_for_observers: bool,
}

impl CanStreams {
    pub(super) const fn new() -> Self {
        Self {
            rx: per_port!(Counted::new()),
            tx: per_port!(SinkCredit::new(crate::can::TX_CREDIT)),
            events: per_port!(Counted::new()),
            rx_owner: per_port!(Owner::new()),
            tx_owner: per_port!(Owner::new()),
            events_owner: per_port!(Owner::new()),
            tellers: per_port!(Teller::new(AT_BOOT)),
            is_for_observers: false,
        }
    }

    /// After a request of `client`: who has which stream now.
    pub(super) fn settle(&mut self, client: Client) {
        for (owner, rx) in self.rx_owner.iter_mut().zip(&self.rx) {
            owner.settle(client, rx.is_attached());
        }
        for (owner, events) in self.events_owner.iter_mut().zip(&self.events) {
            owner.settle(client, events.is_attached());
        }
        for (owner, tx) in self.tx_owner.iter_mut().zip(&self.tx) {
            owner.settle(client, tx.is_open());
        }
    }

    /// When a change of a port's state goes out that came too soon after the last one.
    pub(super) fn tell_at(&self) -> Option<u64> {
        self.tellers.iter().filter_map(Teller::due_us).min()
    }

    /// The link of `client` is down.
    pub(super) fn client_down(&mut self, client: Client) {
        for (owner, rx) in self.rx_owner.iter_mut().zip(&mut self.rx) {
            if owner.release(client) {
                rx.detach();
            }
        }
        for (owner, events) in self.events_owner.iter_mut().zip(&mut self.events) {
            if owner.release(client) {
                events.detach();
            }
        }
        for (owner, tx) in self.tx_owner.iter_mut().zip(&mut self.tx) {
            if owner.release(client) {
                tx.close();
            }
        }
    }
}

/// The port a request is for. The generated code refused every other index before
/// (`valid_indices_root_can`), so `None` answers a host that can't be there.
fn port(index_chain: [ResourceIndex; 1]) -> Option<Port> {
    Port::from_index(index_chain[0].get().0)
}

fn config_error(e: ConfigError) -> Error<'static> {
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

impl ServerState {
    pub(super) fn valid_indices_root_can(&mut self) -> ValidIndices<'_> {
        ValidIndices::range_u32(0..crate::can::COUNT as u32)
    }

    pub(super) fn can_capabilities(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ResourceIndex; 1],
    ) -> RpcResult<Encoded<Capabilities<'static>>> {
        const { assert!(crate::can::RX_FRAMES == portwright_answers::CAN_RX_FRAMES) };
        const { assert!(crate::can::TX_FRAMES == portwright_answers::CAN_TX_FRAMES) };
        Ready(portwright_answers::CAN)
    }

    pub(super) async fn can_configure(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
        config: CanConfig,
    ) -> RpcResult<Result<CanConfig, Error<'_>>> {
        let Some(port) = port(index_chain) else {
            return Ready(Err(CommonError::Unsupported.into()));
        };
        let hw = match rules::resolve(port, &config) {
            Ok(hw) => hw,
            Err(e) => return Ready(Err(config_error(e))),
        };
        Ready(match port::configure(port, hw).await {
            Ok(()) => Ok(hw.to_config(hw.mode)),
            Err(e) => Err(e.into()),
        })
    }

    pub(super) fn can_config(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<CanConfig> {
        let Some(port) = port(index_chain) else {
            return Unimplemented.into();
        };
        let (hw, mode) = crate::can::state(port);
        Ready(hw.to_config(mode))
    }

    pub(super) fn get_can_status(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> GetResult<Status, CommonError<'_, Cause>> {
        let Some(port) = port(index_chain) else {
            return GetError(CommonError::Unsupported);
        };
        // the counters are in `protocol_status` too
        match port::silenced(port) {
            Some(why) if !self.can.is_for_observers => GetError(why),
            _ => Value(status(port).0),
        }
    }

    // rx: a counted stream fed from the port's queue by `can_pump`

    pub(super) fn can_rx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        let Some(port) = port(index_chain) else {
            return Ready(Err(CommonError::Unsupported));
        };
        open_answer(self.can.rx_owner[port].allows(self.active))
    }

    pub(super) fn close_can_rx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ResourceIndex; 1],
    ) {
    }

    pub(super) fn stream_can_rx(&mut self, index_chain: [ResourceIndex; 1]) -> &mut Counted {
        match port(index_chain) {
            Some(port) if self.can.rx_owner[port].allows(self.active) => &mut self.can.rx[port],
            _ => &mut self.unopened,
        }
    }

    // tx_events: a counted stream too, for the frames that have a marker

    pub(super) fn can_tx_events(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<Result<(), CommonError<'_, Cause>>> {
        let Some(port) = port(index_chain) else {
            return Ready(Err(CommonError::Unsupported));
        };
        open_answer(self.can.events_owner[port].allows(self.active))
    }

    pub(super) fn close_can_tx_events(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        _index_chain: [ResourceIndex; 1],
    ) {
    }

    pub(super) fn stream_can_tx_events(&mut self, index_chain: [ResourceIndex; 1]) -> &mut Counted {
        match port(index_chain) {
            Some(port) if self.can.events_owner[port].allows(self.active) => {
                &mut self.can.events[port]
            }
            _ => &mut self.unopened,
        }
    }

    // tx: credit in front of the port's queue; it comes back when a frame is done on the bus

    pub(super) fn credit_can_tx(&mut self, index_chain: [ResourceIndex; 1]) -> &mut SinkCredit {
        match port(index_chain) {
            Some(port) if self.can.tx_owner[port].allows(self.active) => &mut self.can.tx[port],
            _ => &mut self.tx_refused,
        }
    }

    pub(super) fn sideband_can_tx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
        sideband: StreamSideband,
    ) -> Option<StreamSideband> {
        // as `uart[].tx`: an open has no handler to refuse it
        let refused =
            port(index_chain).is_none_or(|port| !self.can.tx_owner[port].allows(self.active));
        (refused && matches!(sideband, StreamSideband::Open)).then(|| {
            cnt!(can_tx_open_refused: u32);
            StreamSideband::Close
        })
    }

    /// Queues a frame, or drops it with its credit back when it can't be sent as the port is set.
    pub(super) fn write_can_tx(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
        value: ww_can_bus::TxFrame<'_>,
    ) {
        let Some(port) = port(index_chain) else {
            cnt!(can_tx_no_port: u32, warn);
            return;
        };
        let credit = self.can.tx[port].last_item_len();
        let (hw, mode) = crate::can::state(port);
        let marker = value.marker.map(|m| m.0.0);
        let queued = match rules::tx_plan(&value.frame, &hw, mode) {
            Ok(plan) => {
                let meta = FrameMeta {
                    id: plan.id,
                    extended: plan.extended,
                    remote: plan.is_remote(),
                    fd: plan.fd,
                    brs: plan.brs,
                    esi: false,
                    len: plan.bus_len(),
                    filter: None,
                    stamp: credit,
                    marker,
                };
                let queued = crate::can::send(port, &meta, plan.data());
                if !queued {
                    // the queue holds all of the credit
                    cnt!(can_tx_queue_full: u32, warn);
                }
                queued
            }
            Err(TxReject::Mode) => {
                cnt!(can_tx_not_sending: u32);
                false
            }
            Err(TxReject::FdOff | TxReject::BadLength | TxReject::Unsupported) => {
                cnt!(can_tx_rejected: u32);
                false
            }
        };
        if !queued {
            self.can.tx[port].free(credit);
            if let Some(marker) = marker {
                let id = value.frame.id;
                crate::can::rejected(port, marker, id.raw(), id.is_extended());
            }
            // the credit's ack goes out with the next turn
            super::OBSERVE.wake();
        }
    }

    pub(super) async fn can_set_mode(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
        mode: Mode,
    ) -> RpcResult<Result<Mode, Error<'_>>> {
        let Some(port) = port(index_chain) else {
            return Ready(Err(CommonError::Unsupported.into()));
        };
        let (hw, _) = crate::can::state(port);
        if hw == HwConfig::OFF && mode != Mode::Off {
            // no bit rate to go on the bus with
            return Ready(Err(wrong_state("not configured")));
        }
        let hw = match rules::with_mode(&hw, mode) {
            Ok(hw) => hw,
            Err(e) => return Ready(Err(config_error(e))),
        };
        Ready(match port::configure(port, hw).await {
            Ok(()) => Ok(mode),
            Err(e) => Err(e.into()),
        })
    }

    pub(super) async fn can_recover(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<Result<(), Error<'_>>> {
        let Some(port) = port(index_chain) else {
            return Ready(Err(CommonError::Unsupported.into()));
        };
        Ready(match driver::command(port, Command::Recover).await {
            Reply::Done => Ok(()),
            Reply::NotBusOff | Reply::Failed | Reply::Aborted(_) => Err(wrong_state("not bus-off")),
        })
    }

    pub(super) async fn can_tx_abort(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<ww_si::Fixed<ww_si::units::Frame, ww_si::prefix::One, u32>> {
        let Some(port) = port(index_chain) else {
            return Unimplemented.into();
        };
        let dropped = match driver::command(port, Command::TxAbort).await {
            Reply::Aborted(n) => n,
            Reply::Done | Reply::Failed | Reply::NotBusOff => 0,
        };
        Ready(ww_si::Fixed::new(dropped))
    }

    pub(super) fn can_protocol_status(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
    ) -> RpcResult<ProtocolStatus> {
        let Some(port) = port(index_chain) else {
            return Unimplemented.into();
        };
        let (hw, _) = crate::can::state(port);
        let (status, snapshot) = status(port);
        let Some(s) = snapshot else {
            return Ready(ProtocolStatus {
                status,
                activity: rules::activity(0),
                error_log: None,
                last_fd_frame: None,
                protocol_exception: false,
                tdc_value: None,
                memory_errors: None,
            });
        };
        Ready(ProtocolStatus {
            status,
            activity: s.activity,
            error_log: Some(ww_si::Fixed::new(driver::take_error_log(port))),
            last_fd_frame: s.fd_frame.map(|(esi, brs)| FdFrameFlags { esi, brs }),
            protocol_exception: s.protocol_exception,
            tdc_value: hw
                .data
                .and_then(|d| d.tdc)
                .map(|_| ww_si::Fixed::new(s.tdc_value)),
            memory_errors: None,
        })
    }

    pub(super) async fn can_set_filters(
        &mut self,
        _cx: &mut Context<'_, impl EventOut>,
        index_chain: [ResourceIndex; 1],
        filters: FilterConfig<'_>,
    ) -> RpcResult<Result<(), Error<'_>>> {
        let Some(port) = port(index_chain) else {
            return Ready(Err(CommonError::Unsupported.into()));
        };
        if let Err(e) = crate::can::set_filters(port, &filters) {
            return Ready(Err(config_error(e)));
        }
        Ready(match driver::command(port, Command::Filters).await {
            Reply::Done => Ok(()),
            Reply::Failed | Reply::NotBusOff | Reply::Aborted(_) => Err(CommonError::Refused {
                reason: Detail::Typed(Cause::CanFilter),
            }
            .into()),
        })
    }

    /// Credit of sent frames back to their sender, received frames out on `rx`; with no client they count as lost.
    pub(super) async fn can_pump(&mut self, servers: &mut Servers) {
        for port in Port::ALL {
            self.can_credit(servers, port).await;
            self.can_receive(servers, port).await;
            self.can_outcomes(servers, port).await;
            self.can_tell(port);
        }
    }

    /// Marks `can[port].status` for the observers of every client when it changed, not more often than [`Teller`] lets
    /// it.
    fn can_tell(&mut self, port: Port) {
        let now_us = embassy_time::Instant::now().as_micros();
        let teller = &mut self.can.tellers[port];
        if !crate::can::take_change(port) && teller.due_us().is_none_or(|at| now_us < at) {
            return;
        }
        let (hw, mode) = crate::can::state(port);
        let errors = driver::error_state(port).unwrap_or_default();
        let state = rules::status(mode, errors, None, None).state;
        if !teller.look(now_us, (state, hw, mode, port::silenced(port))) {
            return;
        }
        let active = self.active;
        for &client in Client::ALL {
            self.select_client(client);
            self.mark_changed_can_status([ResourceIndex::new(UNib32(port.index()))]);
        }
        self.select_client(active);
    }

    async fn can_credit(&mut self, servers: &mut Servers, port: Port) {
        self.can.tx[port].free(crate::can::take_freed(port));
        let Some(ack) = self.can.tx[port].take_ack() else {
            return;
        };
        let mut out = servers.out(owner_or_usb(&self.can.tx_owner[port]));
        if super::server_impl::stream_data_ser()
            .can(port.index())
            .tx_sideband_send(ack, &mut out)
            .await
            .is_err()
        {
            cnt!(can_tx_ack_errors: u32);
        }
    }

    async fn can_outcomes(&mut self, servers: &mut Servers, port: Port) {
        let mut out = servers.out(owner_or_usb(&self.can.events_owner[port]));
        for _ in 0..RX_PER_TURN {
            let meta = match crate::can::take_done(port) {
                None => return,
                Some(Popped::Lost(n)) => {
                    self.can.events[port].lost(u64::from(n));
                    continue;
                }
                Some(Popped::Frame(meta)) => meta,
            };
            let Some(event) = Outcome::of(&meta).and_then(tx_event) else {
                cnt!(can_done_bad: u32, warn);
                self.can.events[port].lost(1);
                continue;
            };
            if super::server_impl::stream_data_ser()
                .can(port.index())
                .tx_events_send(
                    &mut self.can.events[port],
                    &event,
                    1,
                    Some(Second::micro(meta.stamp)),
                    &mut out,
                )
                .await
                .is_err()
            {
                cnt!(can_done_send_errors: u32);
                self.can.events[port].lost(1);
            }
        }
        super::OBSERVE.wake();
    }

    async fn can_receive(&mut self, servers: &mut Servers, port: Port) {
        let mut data = [0; DATA_MAX];
        let mut out = servers.out(owner_or_usb(&self.can.rx_owner[port]));
        for _ in 0..RX_PER_TURN {
            let meta = match crate::can::receive(port, &mut data) {
                None => return,
                Some(Popped::Lost(n)) => {
                    self.can.rx[port].lost(u64::from(n));
                    continue;
                }
                Some(Popped::Frame(meta)) => meta,
            };
            let Some(frame) = rx_frame(port, &meta, &data) else {
                cnt!(can_rx_bad_id: u32, warn);
                self.can.rx[port].lost(1);
                continue;
            };
            if super::server_impl::stream_data_ser()
                .can(port.index())
                .rx_send(
                    &mut self.can.rx[port],
                    &frame,
                    1,
                    Some(Second::micro(meta.stamp)),
                    &mut out,
                )
                .await
                .is_err()
            {
                cnt!(can_rx_send_errors: u32);
                self.can.rx[port].lost(1);
            }
        }
        // more may wait: requests first
        super::OBSERVE.wake();
    }
}

fn wrong_state(reason: &'static str) -> Error<'static> {
    CommonError::WrongState {
        reason: Detail::text(reason),
    }
    .into()
}

/// The status of `port`, and what its controller said unless it did not start.
fn status(port: Port) -> (Status, Option<driver::Snapshot>) {
    let (_, mode) = crate::can::state(port);
    let snapshot = driver::status(port);
    let (state, last, last_data) = snapshot
        .as_ref()
        .map_or((HwState::default(), None, None), |s| {
            (s.state, s.last_error, s.last_data_error)
        });
    (rules::status(mode, state, last, last_data), snapshot)
}

fn can_id(id: u32, extended: bool) -> Option<CanId> {
    if extended {
        CanId::extended(id)
    } else {
        CanId::standard(u16::try_from(id).ok()?)
    }
}

fn tx_event(o: Outcome) -> Option<TxEvent> {
    Some(TxEvent {
        marker: Some(TxMarker(UNib32(o.marker))),
        id: can_id(o.id, o.extended)?,
        outcome: o.outcome,
        // not measured
        queued: None,
    })
}

fn rx_frame<'d>(port: Port, meta: &FrameMeta, data: &'d [u8; DATA_MAX]) -> Option<RxFrame<'d>> {
    let id = can_id(meta.id, meta.extended)?;
    let kind = if meta.fd {
        FrameKind::Fd {
            brs: meta.brs,
            esi: meta.esi,
        }
    } else if meta.remote {
        FrameKind::Remote {
            len: U4::new(meta.len.min(8))?,
        }
    } else {
        FrameKind::Data
    };
    // a remote frame's length is not of data
    let len = if meta.remote {
        0
    } else {
        usize::from(meta.len)
    };
    Some(RxFrame {
        frame: Frame {
            id,
            kind,
            data: MaxLen::new_unchecked(RefVec::new_bytes(data.get(..len)?)),
        },
        filter: meta.filter.and_then(|element| {
            crate::can::with_filters(port, |f| f.host_index(meta.extended, element))
        }),
    })
}
