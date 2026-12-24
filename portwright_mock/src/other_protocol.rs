//! A mock dongle whose firmware speaks another version of WireWeaver's own protocol, such as one from
//! before link w2.0: it answers the hello that opens link setup, and refuses no host itself, but every host of this
//! build refuses it there.

use tokio::sync::mpsc;
use wire_weaver::ww_version::{CompactVersion, FullVersion, Version};
use wire_weaver_client::in_process::{DeviceRx, DeviceTx};
use ww_device::ww_link::{self, DeviceInfo, Generations, Hello, Kind, Message, Role};
use ww_device::{MessageRx, MessageTx, Priority};

use super::server::{MockServer, api_impl};
use super::{Job, MAX_MESSAGE_LEN, pace};

/// How the firmware's protocol differs from this build's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OtherProtocol {
    /// The link generation before this build's.
    Older,
    /// The link generation after this build's.
    Newer,
    /// So old that it does not know the hello, and answers it with its `DeviceInfo`.
    BeforeHello,
    /// It answers the hello with bytes that this build cannot read.
    Unreadable,
}

impl OtherProtocol {
    /// Its answer to the hello `payload` of a host: a message kind and the message. `None` for bytes that are no hello.
    fn answer(self, payload: &[u8]) -> Option<(Kind, Vec<u8>)> {
        let host = Hello::from_bytes(payload).ok()?;
        let ours = Generations::this_build(ww_client_server::GENERATION);
        let link = match self {
            OtherProtocol::Older => ours.link.checked_sub(1)?,
            OtherProtocol::Newer => ours.link.checked_add(1)?,
            OtherProtocol::BeforeHello => {
                return Some((Kind::DeviceInfo, info_before_hello(payload)?));
            }
            OtherProtocol::Unreadable => return Some((Kind::Hello, b"no hello".to_vec())),
        };
        let hello = Hello {
            role: Role::Device,
            generations: Generations { link, ..ours },
            token: host.token,
        };
        Some((Kind::Hello, hello.to_bytes().to_vec()))
    }
}

/// The `DeviceInfo` of a firmware from before the hello: it took the first 8 bytes of the hello for the host's token.
fn info_before_hello(hello: &[u8]) -> Option<Vec<u8>> {
    let token = u64::from_le_bytes(*hello.first_chunk()?);
    let link = CompactVersion::new(ww_link::LINK_VERSION.gid, 0, 1, 0);
    let info = DeviceInfo {
        dev_link_version: link,
        api_model_version: ww_client_server::COMPACT_VERSION,
        user_api_version: FullVersion::new("portwright_api", Version::new(0, 1, 0)),
        hash: api_impl::api_hash(),
        dev_max_message_len: u32::try_from(MAX_MESSAGE_LEN).ok()?,
        packet_accumulation_time_us: 0,
        token,
        image_facts: Default::default(),
        user_api_wire: None,
        request_context: false,
        rx_frames: 0,
    };
    let mut scratch = [0; MAX_MESSAGE_LEN];
    let (_, message) = Message::DeviceInfo(info).encode(&mut scratch).ok()?;
    Some(message.to_vec())
}

/// Waits for a host, then for its next message. Cancel safe: both waits are.
async fn next_message(rx: &mut DeviceRx, is_connected: &mut bool) {
    loop {
        if !*is_connected {
            rx.wait_connected().await;
            *is_connected = true;
        }
        *is_connected = rx.wait_message().await.is_ok();
        if *is_connected {
            return;
        }
    }
}

/// Answers every host's hello as `protocol` does, until the [MockDevice](super::MockDevice) is dropped.
pub(super) async fn serve(
    protocol: OtherProtocol,
    (mut tx, mut rx): (DeviceTx, DeviceRx),
    mut server: MockServer,
    job_rx: &mut mpsc::UnboundedReceiver<Job>,
    ask_rx: &mut mpsc::UnboundedReceiver<pace::Ask>,
) {
    let mut is_connected = false;
    loop {
        tokio::select! {
            () = next_message(&mut rx, &mut is_connected) => {
                let answer = rx
                    .message()
                    .filter(|(_, kind, _)| *kind == Kind::Hello as u8)
                    .and_then(|(_, _, payload)| protocol.answer(payload));
                rx.consume();
                if let Some((kind, message)) = answer {
                    // a host that is gone already needs no answer
                    _ = tx.write_message(kind as u8, Priority::URGENT, &message).await;
                }
            }
            // no host gets as far as a paced receiver
            Some(ask) = ask_rx.recv() => {
                _ = ask.done.send(pace::Asked::Nothing);
            }
            job = job_rx.recv() => match job {
                Some(job) => job(&mut server),
                None => return, // MockDevice dropped
            },
        }
    }
}
