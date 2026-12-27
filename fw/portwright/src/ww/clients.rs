//! The clients served side by side (API-21): the host on the USB function and, with the feature `net`, one on the
//! network (WebSocket or UDP, `src/net/`). Both go to the one [ServerState]:
//!
//! - requests are served one at a time, whichever client they come from; the last write of a property wins, and a
//!   change is told to every client observing it, whoever made it ([ServerState::take_marks]);
//! - each client has its own observe table;
//! - a stream (`uart[].rx`, `uart[].tx`, `uart[].monitor`, `pd_log`, `inputs.events`, `can[].rx`, `can[].tx`,
//!   `device.log.frames`, `gpio[].pin[].event`) belongs to
//!   the client that opened it, until it closes it or its link goes down ([StreamOwners]). Another client opening it is
//!   refused (`InUse`), and its other requests on the stream reach a closed stand-in, so they can't disturb the owner.

use super::{ServerState, UsbServer};
use portwright_api::Cause;
use portwright_board::clients::Owner;
use wire_weaver::prelude::*;
use wire_weaver::shrink_wrap::Error as SwError;
use wire_weaver::{EventOut, EventWriter, Route, SendError};
use ww_client_server::StreamSideband;
use ww_client_server::stream::{StreamHead, StreamStatus};
use ww_device::{EmbassyClock, LinkEvent, MessageRx, Ready as LinkReady};
use ww_stream::codec::CountedState;
use ww_stream::sched::StreamReady;
use ww_stream::sink::SinkCredit;
use ww_stream::tx::{Counted, Outgoing};
use ww_stream::{Opened, ResumeError, Run, StreamCursor};

/// Which client a request came from: the medium of the servers, in every handler's context.
#[derive(Clone, Copy, Debug, PartialEq, Eq, defmt::Format)]
pub enum Client {
    /// The WireWeaver function of the USB device.
    Usb,
    /// The network interface: WebSocket or UDP, one client at a time.
    #[cfg(feature = "net")]
    Net,
}

/// Number of [Client]s: per-client state is an array of this many.
pub(super) const CLIENTS: usize = Client::ALL.len();

impl Client {
    pub(super) const ALL: &'static [Client] = &[
        Client::Usb,
        #[cfg(feature = "net")]
        Client::Net,
    ];
}

/// Context of a handler: answers and events go to the client the request came from.
pub(super) type Context<'c, O> = wire_weaver::Context<'c, O, Client>;
/// Address of a deferred answer.
pub type ReplyTo = wire_weaver::ReplyTo<Client>;

/// The servers of all clients.
pub(super) struct Servers {
    pub(super) usb: UsbServer,
    #[cfg(feature = "net")]
    pub(super) net: crate::net::NetServer,
    /// Which client [Servers::wait] looks at first, the other one each time: neither can starve the other.
    #[cfg(feature = "net")]
    pub(super) net_first: bool,
}

impl Servers {
    pub(super) fn is_up(&self, client: Client) -> bool {
        match client {
            Client::Usb => self.usb.is_up(),
            #[cfg(feature = "net")]
            Client::Net => self.net.is_up(),
        }
    }

    /// Where events to `client` go.
    pub(super) fn out(&mut self, client: Client) -> ClientOut<'_> {
        match client {
            Client::Usb => ClientOut::Usb(self.usb.sink()),
            #[cfg(feature = "net")]
            Client::Net => ClientOut::Net(self.net.sink()),
        }
    }

    /// Sends one event to `client`, `item` the stream and the head it took for it: what cannot be sent counts as lost
    /// there. The pumps of the counted streams share this one future, about 500 bytes of flash each of its own.
    pub(super) async fn send_event(
        &mut self,
        client: Client,
        item: Option<(&mut Counted, &StreamHead)>,
        ser: &mut dyn FnMut(&mut [u8]) -> Result<usize, SwError>,
    ) -> Result<(), SendError> {
        let sent = self.out(client).send_erased(Route::EVENT, ser).await;
        if let (Err(_), Some((stream, head))) = (&sent, item) {
            stream.unsent(head);
        }
        sent
    }

    /// Waits for something to [handle](Self::handle) on any server, or until `at`. Cancel-safe.
    #[cfg(not(feature = "net"))]
    pub(super) async fn wait(&mut self, at: Option<ww_device::Instant>) -> (Client, LinkReady) {
        (Client::Usb, self.usb.wait_until(at).await)
    }

    /// Waits for something to [handle](Self::handle) on any server, or until `at`. Cancel-safe.
    #[cfg(feature = "net")]
    pub(super) async fn wait(&mut self, at: Option<ww_device::Instant>) -> (Client, LinkReady) {
        use embassy_futures::select::{Either, select};
        self.net_first = !self.net_first;
        let usb = self.usb.wait_until(at);
        // `at` once is enough
        let net = self.net.wait_until(None);
        if self.net_first {
            match select(net, usb).await {
                Either::First(ready) => (Client::Net, ready),
                Either::Second(ready) => (Client::Usb, ready),
            }
        } else {
            match select(usb, net).await {
                Either::First(ready) => (Client::Usb, ready),
                Either::Second(ready) => (Client::Net, ready),
            }
        }
    }

    pub(super) async fn handle(
        &mut self,
        client: Client,
        ready: LinkReady,
        state: &mut ServerState,
    ) -> Option<LinkEvent> {
        match client {
            Client::Usb => self.usb.handle(ready, state).await.map(|e| e.event),
            #[cfg(feature = "net")]
            Client::Net => {
                let event = self.net.handle(ready, state).await.map(|e| e.event);
                // not when another client took the session over
                if matches!(event, Some(LinkEvent::Down(_))) && !self.net.is_up() {
                    self.net.rx_mut().client_left();
                }
                event
            }
        }
    }
}

/// Where the events of a server with the transport halves `Tx` and `Rx` go.
type Sink<'s, Tx, Rx> = ww_device::Sink<'s, 'static, Tx, EmbassyClock, <Rx as MessageRx>::Key, 1>;

/// Events to one of the clients. One type for all, so the code that sends them is in flash once.
pub(super) enum ClientOut<'s> {
    Usb(EventWriter<'s, Sink<'s, super::WwTx, super::WwRx>>),
    #[cfg(feature = "net")]
    Net(EventWriter<'s, Sink<'s, crate::net::NetTx, crate::net::NetRx>>),
}

impl ClientOut<'_> {
    /// [`EventOut::send_reply_with`] of every type of answer and event: the sending is in flash once, not once per type.
    async fn send_erased(
        &mut self,
        route: Route,
        ser: &mut dyn FnMut(&mut [u8]) -> Result<usize, SwError>,
    ) -> Result<(), SendError> {
        match self {
            ClientOut::Usb(out) => out.send_reply_with(route, ser).await,
            #[cfg(feature = "net")]
            ClientOut::Net(out) => out.send_reply_with(route, ser).await,
        }
    }
}

impl EventOut for ClientOut<'_> {
    async fn send_with<F>(&mut self, ser: F) -> Result<(), SendError>
    where
        F: FnMut(&mut [u8]) -> Result<usize, SwError>,
    {
        self.send_reply_with(Route::EVENT, ser).await
    }

    fn max_message_len(&self) -> usize {
        match self {
            ClientOut::Usb(out) => out.max_message_len(),
            #[cfg(feature = "net")]
            ClientOut::Net(out) => out.max_message_len(),
        }
    }

    async fn send_reply_with<F>(&mut self, route: Route, mut ser: F) -> Result<(), SendError>
    where
        F: FnMut(&mut [u8]) -> Result<usize, SwError>,
    {
        self.send_erased(route, &mut ser).await
    }

    async fn send_reply_bytes(&mut self, route: Route, message: &[u8]) -> Result<(), SendError> {
        match self {
            ClientOut::Usb(out) => out.send_reply_bytes(route, message).await,
            #[cfg(feature = "net")]
            ClientOut::Net(out) => out.send_reply_bytes(route, message).await,
        }
    }
}

/// Which client has each stream open.
pub(super) struct StreamOwners {
    pub(super) log_frames: Owner<Client>,
    pub(super) uart_rx: [Owner<Client>; super::uart::COUNT],
    pub(super) uart_tx: [Owner<Client>; super::uart::COUNT],
    pub(super) uart_monitor: Owner<Client>,
    pub(super) pd_log: Owner<Client>,
    pub(super) inputs_events: Owner<Client>,
}

impl StreamOwners {
    pub(super) const fn new() -> Self {
        StreamOwners {
            log_frames: Owner::new(),
            uart_rx: [const { Owner::new() }; super::uart::COUNT],
            uart_tx: [const { Owner::new() }; super::uart::COUNT],
            uart_monitor: Owner::new(),
            pd_log: Owner::new(),
            inputs_events: Owner::new(),
        }
    }
}

/// The client that has a stream, or the USB one: what is sent on a stream nobody has open counts as lost there.
pub(super) fn owner_or_usb(owner: &Owner<Client>) -> Client {
    owner.get().unwrap_or(Client::Usb)
}

/// The error of a client that opens a stream another client has.
pub(super) fn in_use_by_other() -> CommonError<'static, Cause> {
    // text: `Cause` names parts of the board, not clients
    CommonError::InUse {
        by: Detail::text("another client (USB or network)"),
    }
}

/// The answer to opening a stream, `allowed` unless another client has it.
pub(super) fn open_answer(allowed: bool) -> RpcResult<Result<(), CommonError<'static, Cause>>> {
    Ready(if allowed {
        Ok(())
    } else {
        Err(in_use_by_other())
    })
}

impl ServerState {
    /// Before a request of `client`, or before events are sent to it: the accessors of `server_impl` answer for it.
    pub(super) fn select_client(&mut self, client: Client) {
        self.active = client;
        // no session of an earlier request on it
        self.tx_refused = SinkCredit::new(0);
    }

    /// After a request of `client`: who has which stream now.
    pub(super) fn settle_streams(&mut self, client: Client) {
        let owners = &mut self.owners;
        owners
            .log_frames
            .settle(client, self.log_frames.stream.is_attached());
        for (owner, rx) in owners.uart_rx.iter_mut().zip(&mut self.uart_rx) {
            owner.settle(client, rx.counted().is_attached());
        }
        for (owner, tx) in owners.uart_tx.iter_mut().zip(&self.uart_tx_credit) {
            owner.settle(client, tx.is_open());
        }
        owners
            .uart_monitor
            .settle(client, self.uart_monitor.counted().is_attached());
        owners.pd_log.settle(client, self.pd_log.is_attached());
        owners
            .inputs_events
            .settle(client, self.inputs_events.is_attached());
        self.pin_events.settle(client);
        #[cfg(feature = "can")]
        self.can.settle(client);
    }

    /// The link of `client` went down: it observes nothing and its streams are closed, those of the other client go
    /// on. A client that comes back opens or resumes them again.
    pub(super) fn client_down(&mut self, client: Client) {
        if let Some(observe) = self.observe.get_mut(client as usize) {
            observe.reset();
        }
        let owners = &mut self.owners;
        if owners.log_frames.release(client) {
            self.log_frames.stream.detach();
        }
        for (owner, rx) in owners.uart_rx.iter_mut().zip(&mut self.uart_rx) {
            if owner.release(client) {
                CountedState::detach(rx);
            }
        }
        for (owner, tx) in owners.uart_tx.iter_mut().zip(&mut self.uart_tx_credit) {
            if owner.release(client) {
                // the session is kept for a host that opens it again
                tx.close();
            }
        }
        if owners.uart_monitor.release(client) {
            CountedState::detach(&mut self.uart_monitor);
            // nobody is there to take the lines over when the serial port closes
            crate::sbu_uart::set_tap(false);
        }
        if owners.pd_log.release(client) {
            self.pd_log.detach();
        }
        if owners.inputs_events.release(client) {
            self.inputs_events.detach();
        }
        self.pin_events.client_down(client);
        #[cfg(feature = "can")]
        self.can.client_down(client);
    }

    /// Hands the changes marked in [OBSERVE](super::OBSERVE) to the observe table of every client.
    pub(super) fn take_marks(&mut self) {
        let marks = super::OBSERVE.take(0);
        if marks == 0 {
            return;
        }
        for observe in &mut self.observe {
            let own = super::server_impl::ObserveSignal::new();
            for i in (0..u32::BITS as usize).filter(|i| marks & (1 << i) != 0) {
                own.mark(i);
            }
            observe.take_changes(&own);
        }
    }

    /// When an observed property is due next, for any client.
    pub(super) fn observe_wake(&mut self) -> Option<u64> {
        let now_us = embassy_time::Instant::now().as_micros();
        self.observe
            .iter_mut()
            .filter_map(|o| o.next_wake(now_us))
            .min()
    }
}

/// `device.log.frames` as the active client sees it: the stream, or a closed one while another client has it.
pub(super) struct LogFrames {
    pub(super) stream: crate::log::Stream,
    /// Another client has it.
    pub(super) refused: bool,
}

type LogError = <crate::log::Store as ww_stream::store::StreamStore>::Error;

impl LogFrames {
    pub(super) async fn open(&mut self, session: u32) -> Result<Opened, LogError> {
        // `device_log_frames` refused the open of a client that can't have it
        self.stream.open(session).await
    }

    pub(super) async fn resume(
        &mut self,
        cursor: StreamCursor,
    ) -> Result<Opened, ResumeError<LogError>> {
        if self.refused {
            return Err(ResumeError::NoSession);
        }
        self.stream.resume(cursor).await
    }

    pub(super) fn detach(&mut self) {
        if !self.refused {
            self.stream.detach();
        }
    }

    pub(super) async fn on_host_sideband(
        &mut self,
        sideband: &StreamSideband,
    ) -> Result<(), LogError> {
        if self.refused {
            return Ok(());
        }
        self.stream.on_host_sideband(sideband).await
    }

    pub(super) fn status(&mut self) -> StreamStatus {
        if self.refused {
            return ww_stream::tx::Counted::new().status();
        }
        self.stream.status()
    }

    pub(super) fn poll_query(&mut self, now_ms: u64) -> Option<StreamSideband> {
        if self.refused {
            return None;
        }
        self.stream.poll_query(now_ms)
    }

    pub(super) fn ready(&self) -> StreamReady {
        let ready = self.stream.ready();
        StreamReady {
            live: ready.live && !self.refused,
            backfill: ready.backfill && !self.refused,
            ..ready
        }
    }

    pub(super) async fn next_event<'b>(
        &mut self,
        run: Run,
        buf: &'b mut [u8],
    ) -> Result<Option<Outgoing<'b>>, LogError> {
        if self.refused {
            return Ok(None);
        }
        self.stream.next_event(run, buf).await
    }
}
