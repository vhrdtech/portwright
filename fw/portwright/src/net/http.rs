//! Port 80: the start page, and the WebSocket upgrades that are handed to the API server (`transport.rs`). Who gets
//! what is decided in `portwright_board::net::http`.

use super::HTTP_SOCKETS;
use super::transport::{Hub, Upgrade};
use cnt::cnt;
use embassy_net::tcp::{Error, TcpSocket};
use embassy_time::{Duration, Timer, with_timeout};
use portwright_board::net::http::{Action, Head, Refusal, Request};
use portwright_board::net::{HTTP_PORT, page};

/// For the whole request head: a connection that sends nothing (browsers open spare ones) must not hold a socket.
const HEAD_TIMEOUT: Duration = Duration::from_secs(2);
/// For the whole response.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(5);
/// For the other end to acknowledge what was written, before the connection ends.
const FLUSH_TIMEOUT: Duration = Duration::from_secs(1);
/// For the other end to close too.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(1);
/// TCP gives up on a peer that acknowledges nothing for this long; keep-alives ask it when nothing else does.
const PEER_TIMEOUT: Duration = Duration::from_secs(10);
const KEEP_ALIVE: Duration = Duration::from_secs(3);
/// An upgrade waits this long for the client before it to be let go: a page that is reloaded closes its WebSocket
/// only moments before it opens the next.
const TURN_TIMEOUT: Duration = Duration::from_millis(500);
const TURN_POLL: Duration = Duration::from_millis(20);

#[embassy_executor::task(pool_size = HTTP_SOCKETS)]
pub async fn http_task(
    slot: usize,
    mut socket: TcpSocket<'static>,
    hub: &'static Hub,
    device: [u8; 4],
) -> ! {
    // a frame goes out when the API server says so
    socket.set_nagle_enabled(false);
    loop {
        if socket.accept(HTTP_PORT).await.is_err() {
            cnt!(http_accept_errors: u32, warn);
            socket.abort();
            Timer::after(TURN_POLL).await;
            continue;
        }
        socket.set_timeout(Some(PEER_TIMEOUT));
        socket.set_keep_alive(Some(KEEP_ALIVE));
        socket = serve(slot, socket, hub, device).await;
        close(&mut socket).await;
    }
}

/// One request. Gives the socket back when the connection is done with.
async fn serve(
    slot: usize,
    mut socket: TcpSocket<'static>,
    hub: &'static Hub,
    device: [u8; 4],
) -> TcpSocket<'static> {
    let request = match with_timeout(HEAD_TIMEOUT, read_head(&mut socket)).await {
        Ok(Ok(request)) => request,
        Ok(Err(_)) | Err(_) => {
            cnt!(http_no_request: u32);
            return socket;
        }
    };
    let refusal = match request.and_then(|request| request.decide(device)) {
        Ok(Action::Page { head_only }) => {
            let body = if head_only { "" } else { page::BODY };
            respond(&mut socket, &[page::HEADERS.as_bytes(), body.as_bytes()]).await;
            return socket;
        }
        Ok(Action::Upgrade { key }) => {
            // the time out leaves the answer to `offer`
            _ = with_timeout(TURN_TIMEOUT, async {
                while !hub.is_accepting() {
                    Timer::after(TURN_POLL).await;
                }
            })
            .await;
            match hub.offer(Upgrade { slot, key, socket }) {
                Ok(()) => {
                    let returned = hub.wait_returned(slot).await;
                    socket = returned.socket;
                    if returned.served {
                        return socket;
                    }
                }
                Err(upgrade) => socket = upgrade.socket,
            }
            Refusal::Busy
        }
        Err(refusal) => refusal,
    };
    cnt!(http_refused: u32, info);
    respond(&mut socket, &[refusal.response()]).await;
    socket
}

/// Reads up to the end of the head; bytes after it stay in the socket.
async fn read_head(socket: &mut TcpSocket<'static>) -> Result<Result<Request, Refusal>, Error> {
    let mut head = Head::new();
    loop {
        let fed = socket
            .read_with(|bytes| match head.feed(bytes) {
                Ok((taken, request)) => (taken, Ok(request)),
                Err(refusal) => (bytes.len(), Err(refusal)),
            })
            .await?;
        match fed {
            Ok(None) => {}
            Ok(Some(request)) => return Ok(Ok(request)),
            Err(refusal) => return Ok(Err(refusal)),
        }
    }
}

async fn respond(socket: &mut TcpSocket<'static>, parts: &[&[u8]]) {
    let write = async {
        for part in parts {
            let mut rest = *part;
            while !rest.is_empty() {
                let written = socket.write(rest).await?;
                rest = rest.get(written..).unwrap_or(&[]);
            }
        }
        Ok::<(), Error>(())
    };
    if !matches!(with_timeout(RESPONSE_TIMEOUT, write).await, Ok(Ok(()))) {
        cnt!(http_send_errors: u32);
    }
}

/// Ends the connection: what was written goes out first, and the other end closes too, or is reset. A reset right away
/// would make some systems drop what they have not handed to the browser yet.
///
/// The end (FIN) goes out only when everything before it was acknowledged. Closed with data left and the other end's
/// window shut, smoltcp 0.13.1 sends the end as a window probe and later one empty ACK after the other (FW-131).
async fn close(socket: &mut TcpSocket<'static>) {
    let sent = with_timeout(FLUSH_TIMEOUT, socket.flush()).await;
    if matches!(sent, Ok(Ok(()))) {
        socket.close();
        _ = with_timeout(CLOSE_TIMEOUT, async {
            _ = socket.flush().await;
            let mut rest = [0u8; 32];
            while matches!(socket.read(&mut rest).await, Ok(n) if n > 0) {}
        })
        .await;
    } else {
        cnt!(http_flush_timeouts: u32);
    }
    socket.abort();
    // the reset goes out before the socket listens again
    _ = with_timeout(CLOSE_TIMEOUT, socket.flush()).await;
}
