//! The API server's transport on the network: one WebSocket client at a time. While it is there, another WebSocket gets
//! `503` (`http.rs`).

use super::{HTTP_SOCKETS, SEND_TIMEOUT};
use crate::ww::MAX_MESSAGE_LEN;
use cnt::cnt;
use core::cell::Cell;
use embassy_net::tcp::TcpSocket;
use embassy_sync::blocking_mutex::raw::NoopRawMutex;
use embassy_sync::channel::Channel;
use embassy_sync::signal::Signal;
use embassy_time::with_timeout;
use portwright_board::net::http::{KEY_LEN, UPGRADE_HEAD_LEN, upgrade_head};
use static_cell::{ConstStaticCell, StaticCell};
use ww_device::ws::{Socket, WS_OVERHEAD, WsConnection, WsRx, WsTx};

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

/// Between the HTTP tasks and the server task.
pub struct Hub {
    /// The API server waits for a client.
    accepting: Cell<bool>,
    upgrades: Channel<NoopRawMutex, Upgrade, 1>,
    returned: [Signal<NoopRawMutex, Returned>; HTTP_SOCKETS],
}

impl Hub {
    pub fn new() -> Self {
        Hub {
            accepting: Cell::new(false),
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
    /// starts this wait anew every time it wakes for something else.
    async fn accept(&mut self) {
        if let Some(client) = self.client.take() {
            self.hub.give_back(client.slot, client.socket, true);
        }
        self.hub.accepting.set(true);
        self.client = Some(self.hub.upgrades.receive().await);
        self.head_read = 0;
        self.hub.stop_accepting();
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

struct Buffers {
    ws_rx: [u8; MAX_MESSAGE_LEN + WS_OVERHEAD],
    ws_tx: [u8; MAX_MESSAGE_LEN + WS_OVERHEAD],
}

static BUFFERS: ConstStaticCell<Buffers> = ConstStaticCell::new(Buffers {
    ws_rx: [0; MAX_MESSAGE_LEN + WS_OVERHEAD],
    ws_tx: [0; MAX_MESSAGE_LEN + WS_OVERHEAD],
});

/// The two halves of the transport.
pub type NetTx = WsTx<'static, WsSocket>;
pub type NetRx = WsRx<'static, WsSocket>;

/// The two halves of the transport, once.
pub fn split(hub: &'static Hub) -> (NetTx, NetRx) {
    static WS: StaticCell<WsConnection<WsSocket>> = StaticCell::new();
    let b = BUFFERS.take();
    let ws: &'static _ = WS.init(WsConnection::new(WsSocket {
        hub,
        client: None,
        head_read: 0,
    }));
    (WsTx::new(ws, &mut b.ws_tx), WsRx::new(ws, &mut b.ws_rx))
}
