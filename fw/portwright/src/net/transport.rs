//! The API server's transport on the network: one client at a time, over WebSocket or UDP, whichever comes first.
//! While it is there, another WebSocket gets `503` (`http.rs`) and datagrams of others are dropped. The one exception
//! is a UDP client that starts over from another port: it takes the place of the UDP client before it, which is most
//! likely the same program restarted.

use super::{HTTP_SOCKETS, SEND_TIMEOUT, UDP_LEN};
use crate::ww::MAX_MESSAGE_LEN;
use cnt::cnt;
use core::cell::Cell;
use core::future::poll_fn;
use core::task::Poll;
use embassy_futures::select::{Either, select};
use embassy_net::tcp::TcpSocket;
use embassy_net::udp::{RecvError, UdpSocket};
use embassy_net::{IpAddress, IpEndpoint, Ipv4Address};
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_time::with_timeout;
use portwright_board::net::http::{KEY_LEN, UPGRADE_HEAD_LEN, upgrade_head};
use static_cell::{ConstStaticCell, StaticCell};
use wire_weaver::{Peer, Priority};
use ww_device::udp::{DatagramSocket, SocketSink, SocketSource};
use ww_device::ws::{Socket, WS_OVERHEAD, WsConnection, WsRx, WsTx};
use ww_device::ww_link::{Hello, Kind};
use ww_device::{FramedRx, FramedTx, MessageRx, MessageTx, RxBuffer, SessionKey};

/// A checked WebSocket upgrade: the head was read, `101` is not sent yet.
pub struct Upgrade {
    pub slot: usize,
    pub key: [u8; KEY_LEN],
    pub socket: TcpSocket<'static>,
}

/// The socket of an [Upgrade] on its way back to the HTTP task it came from.
pub struct Returned {
    pub socket: TcpSocket<'static>,
    /// The API was served on it; otherwise another client was faster, and it is owed an answer.
    pub served: bool,
}

#[derive(Copy, Clone, PartialEq, Eq)]
enum Medium {
    WebSocket,
    Udp,
}

/// Between the HTTP tasks and the server task.
pub struct Hub {
    /// The API server waits for a client.
    accepting: Cell<bool>,
    /// What the client is connected by.
    active: Cell<Option<Medium>>,
    upgrades: Channel<NoopRawMutex, Upgrade, 1>,
    returned: [Signal<NoopRawMutex, Returned>; HTTP_SOCKETS],
}

impl Hub {
    pub fn new() -> Self {
        Hub {
            accepting: Cell::new(false),
            active: Cell::new(None),
            upgrades: Channel::new(),
            returned: core::array::from_fn(|_| Signal::new()),
        }
    }

    pub fn is_accepting(&self) -> bool {
        self.accepting.get()
    }

    /// Hands an upgrade to the API server, or gives it back when that has a client.
    pub fn offer(&self, upgrade: Upgrade) -> Result<(), Upgrade> {
        if !self.accepting.get() {
            return Err(upgrade);
        }
        self.upgrades.try_send(upgrade).map_err(|e| match e {
            embassy_sync::channel::TrySendError::Full(upgrade) => upgrade,
        })
    }

    pub async fn wait_returned(&self, slot: usize) -> Returned {
        match self.returned.get(slot) {
            Some(returned) => returned.wait().await,
            // slots are numbered by the array of HTTP tasks
            None => core::future::pending().await,
        }
    }

    fn give_back(&self, slot: usize, socket: TcpSocket<'static>, served: bool) {
        if let Some(returned) = self.returned.get(slot) {
            returned.signal(Returned { socket, served });
        }
    }

    /// A client is there: an upgrade that was offered too late goes back.
    fn stop_accepting(&self) {
        self.accepting.set(false);
        if let Ok(late) = self.upgrades.try_receive() {
            self.give_back(late.slot, late.socket, false);
        }
    }
}

/// The WebSocket server's socket: its clients come from the HTTP tasks. The head of each was read and checked there,
/// so [read](Socket::read) starts with a short one that has the client's key.
pub struct WsSocket {
    hub: &'static Hub,
    client: Option<Upgrade>,
    /// Bytes of the short head already read
    head_read: usize,
}

/// The client is gone, or took nothing for [SEND_TIMEOUT].
pub struct ClientGone;

impl Socket for WsSocket {
    type Error = ClientGone;

    /// Cancelling it leaves `accepting` set and an offered upgrade in its place, for the next call: the server task
    /// starts this wait anew every time it wakes for something else. [NetRx::wait_connected] ends it.
    async fn accept(&mut self) {
        if let Some(client) = self.client.take() {
            self.hub.give_back(client.slot, client.socket, true);
        }
        self.hub.accepting.set(true);
        self.client = Some(self.hub.upgrades.receive().await);
        self.head_read = 0;
    }

    async fn read(&mut self, buf: &mut [u8]) -> Result<usize, ClientGone> {
        let client = self.client.as_mut().ok_or(ClientGone)?;
        if self.head_read < UPGRADE_HEAD_LEN {
            let head = upgrade_head(&client.key);
            let rest = head.get(self.head_read..).unwrap_or(&[]);
            let mut copied = 0;
            for (to, from) in buf.iter_mut().zip(rest) {
                *to = *from;
                copied += 1;
            }
            self.head_read += copied;
            return Ok(copied);
        }
        client.socket.read(buf).await.map_err(|_| ClientGone)
    }

    async fn write(&mut self, bytes: &[u8]) -> Result<usize, ClientGone> {
        let client = self.client.as_mut().ok_or(ClientGone)?;
        match with_timeout(SEND_TIMEOUT, client.socket.write(bytes)).await {
            Ok(written) => written.map_err(|_| ClientGone),
            Err(_) => {
                cnt!(ws_send_timeouts: u32, warn);
                Err(ClientGone)
            }
        }
    }
}

/// The UDP server's socket: only the computer at the other end is heard.
pub struct HostSocket {
    socket: UdpSocket<'static>,
    host: IpAddress,
}

impl DatagramSocket for HostSocket {
    type Addr = IpEndpoint;
    type RecvError = RecvError;
    type SendError = ClientGone;

    async fn recv_from(&self, buf: &mut [u8]) -> Result<(usize, IpEndpoint), RecvError> {
        loop {
            let (len, meta) = self.socket.recv_from(buf).await?;
            if meta.endpoint.addr == self.host {
                return Ok((len, meta.endpoint));
            }
            cnt!(udp_foreign: u32);
        }
    }

    async fn send_to(&self, datagram: &[u8], addr: IpEndpoint) -> Result<(), ClientGone> {
        match with_timeout(SEND_TIMEOUT, self.socket.send_to(datagram, addr)).await {
            Ok(Ok(())) => Ok(()),
            _ => {
                cnt!(udp_send_errors: u32, warn);
                Err(ClientGone)
            }
        }
    }
}

/// Whom the API server talks to: messages of a UDP client carry its address, so one that starts over from another port
/// takes the session over.
#[derive(Copy, Clone, PartialEq, Eq)]
pub enum NetPeer {
    WebSocket,
    Udp(IpEndpoint),
}

impl SessionKey for NetPeer {
    fn peer(&self) -> Peer {
        match self {
            // the computer at the other end, but its port stays with the TCP socket
            NetPeer::WebSocket => Peer::Unknown,
            NetPeer::Udp(endpoint) => endpoint.peer(),
        }
    }
}

struct Buffers {
    ws_rx: [u8; MAX_MESSAGE_LEN + WS_OVERHEAD],
    ws_tx: [u8; MAX_MESSAGE_LEN + WS_OVERHEAD],
    udp_rx: RxBuffer<UDP_LEN, MAX_MESSAGE_LEN>,
    udp_tx: [u8; UDP_LEN],
}

static BUFFERS: ConstStaticCell<Buffers> = ConstStaticCell::new(Buffers {
    ws_rx: [0; MAX_MESSAGE_LEN + WS_OVERHEAD],
    ws_tx: [0; MAX_MESSAGE_LEN + WS_OVERHEAD],
    udp_rx: RxBuffer::new(),
    udp_tx: [0; UDP_LEN],
});

/// The two halves of the transport, once.
pub fn split(hub: &'static Hub, socket: UdpSocket<'static>, host: Ipv4Address) -> (NetTx, NetRx) {
    static WS: StaticCell<WsConnection<WsSocket>> = StaticCell::new();
    static UDP: StaticCell<HostSocket> = StaticCell::new();
    let b = BUFFERS.take();
    let ws: &'static _ = WS.init(WsConnection::new(WsSocket {
        hub,
        client: None,
        head_read: 0,
    }));
    let udp: &'static HostSocket = UDP.init(HostSocket {
        socket,
        host: host.into(),
    });
    let tx = NetTx {
        hub,
        ws: WsTx::new(ws, &mut b.ws_tx),
        udp: FramedTx::new(SocketSink::new(udp), &mut b.udp_tx),
    };
    let rx = NetRx {
        hub,
        ws: WsRx::new(ws, &mut b.ws_rx),
        udp: FramedRx::new(SocketSource::new(udp), b.udp_rx.assembly_buf(UDP_LEN)),
        socket: udp,
        first_hello: false,
        left: false,
    };
    (tx, rx)
}

type UdpTx = FramedTx<'static, SocketSink<'static, HostSocket>>;

pub struct NetTx {
    hub: &'static Hub,
    ws: WsTx<'static, WsSocket>,
    udp: UdpTx,
}

impl MessageTx for NetTx {
    type Error = ClientGone;
    type Key = NetPeer;
    /// The UDP framer's; a WebSocket has one client for as long as it is open.
    type PeerState = <UdpTx as MessageTx>::PeerState;

    async fn write_message(
        &mut self,
        kind: u8,
        priority: Priority,
        message: &[u8],
    ) -> Result<(), ClientGone> {
        match self.hub.active.get() {
            Some(Medium::WebSocket) => self
                .ws
                .write_message(kind, priority, message)
                .await
                .map_err(|_| ClientGone),
            Some(Medium::Udp) => self
                .udp
                .write_message(kind, priority, message)
                .await
                .map_err(|_| ClientGone),
            None => Err(ClientGone),
        }
    }

    async fn flush(&mut self) -> Result<(), ClientGone> {
        match self.hub.active.get() {
            Some(Medium::WebSocket) => self.ws.flush().await.map_err(|_| ClientGone),
            Some(Medium::Udp) => self.udp.flush().await.map_err(|_| ClientGone),
            None => Err(ClientGone),
        }
    }

    fn reset(&mut self) {
        self.ws.reset();
        self.udp.reset();
    }

    fn new_session(&mut self) {
        self.ws.new_session();
        self.udp.new_session();
    }

    fn switch_to(&mut self, to: NetPeer, state: Self::PeerState) -> Self::PeerState {
        match to {
            NetPeer::WebSocket => Self::PeerState::default(),
            NetPeer::Udp(endpoint) => self.udp.switch_to(endpoint, state),
        }
    }

    async fn write_hello(&mut self, hello: &Hello) -> Result<(), ClientGone> {
        match self.hub.active.get() {
            Some(Medium::WebSocket) => self.ws.write_hello(hello).await.map_err(|_| ClientGone),
            Some(Medium::Udp) => self.udp.write_hello(hello).await.map_err(|_| ClientGone),
            None => Err(ClientGone),
        }
    }
}

type UdpRx = FramedRx<'static, SocketSource<'static, HostSocket>>;

pub struct NetRx {
    hub: &'static Hub,
    ws: WsRx<'static, WsSocket>,
    udp: UdpRx,
    socket: &'static HostSocket,
    /// The hello that ended the last [wait_connected](MessageRx::wait_connected) waits in `udp`.
    first_hello: bool,
    /// The UDP client's session is over, see [NetRx::client_left].
    left: bool,
}

impl NetRx {
    /// Drops the datagrams that came while a WebSocket client was served: whoever sent them has given up, or asks
    /// again.
    async fn drop_datagrams(&self) {
        let mut buf = [0u8; 1];
        // no more than the socket holds, so a sender that goes on can't keep this going
        for _ in 0..super::UDP_RX_COUNT {
            let dropped = poll_fn(|cx| {
                Poll::Ready(self.socket.socket.poll_recv_from(&mut buf, cx).is_ready())
            })
            .await;
            if !dropped {
                break;
            }
            cnt!(udp_while_ws: u32);
        }
    }

    /// The client's session ended, and no other took it over. A UDP client has no connection that closes, so this lets
    /// the next one in, whichever way it comes; a WebSocket is let go of when it closes.
    pub fn client_left(&mut self) {
        self.left = self.hub.active.get() == Some(Medium::Udp);
    }
}

/// Waits for a datagram that starts a session: any other must not keep WebSockets out. Cancel-safe.
async fn wait_hello(udp: &mut UdpRx) {
    loop {
        if udp.wait_message().await.is_err() {
            // several datagrams in a row could not be received, and are gone
            cnt!(udp_recv_errors: u32, warn);
            continue;
        }
        if matches!(udp.message(), Some((_, kind, _)) if kind == Kind::Hello as u8) {
            return;
        }
        udp.consume();
        cnt!(udp_no_session: u32);
    }
}

impl MessageRx for NetRx {
    type Error = ClientGone;
    type Key = NetPeer;

    async fn wait_message(&mut self) -> Result<(), ClientGone> {
        if self.left {
            return Err(ClientGone);
        }
        match self.hub.active.get() {
            Some(Medium::WebSocket) => self.ws.wait_message().await.map_err(|_| ClientGone),
            Some(Medium::Udp) => self.udp.wait_message().await.map_err(|_| ClientGone),
            None => Err(ClientGone),
        }
    }

    fn message(&self) -> Option<(NetPeer, u8, &[u8])> {
        match self.hub.active.get()? {
            Medium::WebSocket => {
                let ((), kind, message) = self.ws.message()?;
                Some((NetPeer::WebSocket, kind, message))
            }
            Medium::Udp => {
                let (endpoint, kind, message) = self.udp.message()?;
                Some((NetPeer::Udp(endpoint), kind, message))
            }
        }
    }

    fn consume(&mut self) {
        self.first_hello = false;
        match self.hub.active.get() {
            Some(Medium::WebSocket) => self.ws.consume(),
            Some(Medium::Udp) => self.udp.consume(),
            None => {}
        }
    }

    /// Of the WebSocket: a long message comes in many pieces there, a datagram is whole.
    fn received(&self) -> u64 {
        self.ws.received()
    }

    async fn wait_connected(&mut self) {
        self.left = false;
        // `None` when this wait was cancelled and starts again: a link setup that came meanwhile is kept
        if self.hub.active.take() == Some(Medium::WebSocket) {
            self.drop_datagrams().await;
        }
        // The WebSocket first: its wait also lets go of the client before. Once it has an upgrade it is done in the
        // same poll (the head is at hand, the send buffer empty), so UDP never cuts a handshake in two.
        let medium = match select(self.ws.wait_connected(), wait_hello(&mut self.udp)).await {
            Either::First(()) => Medium::WebSocket,
            Either::Second(()) => {
                self.first_hello = true;
                Medium::Udp
            }
        };
        self.hub.active.set(Some(medium));
        self.hub.stop_accepting();
    }

    fn reset(&mut self) {
        self.ws.reset();
        // the server starts every connection with a reset: the hello that made this one stays
        if !self.first_hello {
            self.udp.reset();
        }
    }

    fn max_message_len(&self) -> usize {
        self.ws.max_message_len().min(self.udp.max_message_len())
    }
}
