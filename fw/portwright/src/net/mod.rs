//! The USB network interface (feature `net`, API-21): CDC-NCM on the composite device, an IP stack with one static
//! address, a DHCP server for the computer at the other end, the start page (`http.rs`) and the WireWeaver API over
//! WebSocket and UDP (`transport.rs`). What needs no hardware is in `portwright_board::net`, with its tests.
//!
//! The subnet is a /30 made from the chip UID: the dongle is 10.x.y.1, the computer 10.x.y.2. The dongle gives out no
//! router and no DNS server, so the computer's default route stays where it is, and has no route of its own out of the
//! subnet, so nothing beyond the computer gets an answer.
//!
//! Everything received is untrusted: buffers have fixed sizes, every wait on the other end has a limit, what doesn't
//! fit or isn't expected is counted and dropped.

mod http;
mod transport;

pub use transport::{NetRx, NetTx};

use crate::ww::{Client, Desc, MAX_MESSAGE_LEN, UsbDriver};
use bedrock_usb::buffer::Single;
use bedrock_usb::ncm;
use bedrock_usb::v4::{BulkIn, BulkOut, InterruptIn, Mmio};
use cnt::cnt;
use defmt::{info, unwrap};
use embassy_executor::Spawner;
use embassy_net::tcp::TcpSocket;
use embassy_net::udp::{PacketMetadata, UdpSocket};
use embassy_net::{
    IpEndpoint, IpListenEndpoint, Ipv4Address, Ipv4Cidr, StackResources, StaticConfigV4,
};
use embassy_time::{Duration, with_timeout};
use portwright_board::net::{Addresses, PREFIX_LEN, UDP_PORT, dhcp, uid_hash};
use static_cell::{ConstStaticCell, StaticCell};
use transport::Hub;
use ww_device::EmbassyClock;

/// Endpoint registers of the network function, fixed like those of `src/ww/mod.rs`.
pub const EP_DATA: u8 = 5;
pub const EP_NOTIFY: u8 = 7;
/// Biggest notification packet.
pub const NOTIFY_PACKET: u16 = 16;

/// Two blocks from the host and two frames to it.
type Net = ncm::State<2048, 2, 2>;
type NcmRunner = ncm::Runner<2048, 2, 2>;
type NetDevice = ncm::Device<2048, 2, 2>;
static NET: Net = Net::new();

/// The WireWeaver server of the network client.
pub type NetServer =
    ww_device::Server<'static, NetTx, NetRx, EmbassyClock, Client, 1, crate::ww::holds::Requests>;

/// Connections served at a time on port 80: one can carry the API while the page is loaded over the other.
const HTTP_SOCKETS: usize = 2;
/// The HTTP sockets, UDP and DHCP.
const SOCKETS: usize = HTTP_SOCKETS + 2;
/// Two full segments: one is under way while the next is filled.
const TCP_TX: usize = 2 * 1460;
const TCP_RX: usize = 1024;
const UDP_LEN: usize = ww_device::ww_link::UDP_MAX_DATAGRAM_LEN;
/// Small datagrams waiting at once: link setup is two in a row.
const UDP_RX_COUNT: usize = 4;
/// A client that takes nothing for this long is dropped: the server task waits for it, and serves the USB client
/// too. The same limit as on USB.
const SEND_TIMEOUT: Duration = Duration::from_millis(250);

/// All zeros, so it takes RAM only. One byte that is not would put its 13 KiB into flash as initial values (FW-64):
/// the packets' metadata is apart in [Metadata].
struct Buffers {
    tcp_rx: [[u8; TCP_RX]; HTTP_SOCKETS],
    tcp_tx: [[u8; TCP_TX]; HTTP_SOCKETS],
    udp_rx: [u8; UDP_LEN],
    udp_tx: [u8; UDP_LEN],
    dhcp_rx: [u8; dhcp::REQUEST_MAX],
    dhcp_tx: [u8; dhcp::ANSWER_LEN],
    /// Replies and link messages
    scratch: [u8; MAX_MESSAGE_LEN],
    /// Events sent from handlers and through `server.sink()`
    event_scratch: [u8; MAX_MESSAGE_LEN],
}

static BUFFERS: ConstStaticCell<Buffers> = ConstStaticCell::new(Buffers {
    tcp_rx: [[0; TCP_RX]; HTTP_SOCKETS],
    tcp_tx: [[0; TCP_TX]; HTTP_SOCKETS],
    udp_rx: [0; UDP_LEN],
    udp_tx: [0; UDP_LEN],
    dhcp_rx: [0; dhcp::REQUEST_MAX],
    dhcp_tx: [0; dhcp::ANSWER_LEN],
    scratch: [0; MAX_MESSAGE_LEN],
    event_scratch: [0; MAX_MESSAGE_LEN],
});

struct Metadata {
    udp_rx: [PacketMetadata; UDP_RX_COUNT],
    udp_tx: [PacketMetadata; 2],
    dhcp_rx: [PacketMetadata; 2],
    dhcp_tx: [PacketMetadata; 1],
}

static METADATA: ConstStaticCell<Metadata> = ConstStaticCell::new(Metadata {
    udp_rx: [PacketMetadata::EMPTY; UDP_RX_COUNT],
    udp_tx: [PacketMetadata::EMPTY; 2],
    dhcp_rx: [PacketMetadata::EMPTY; 2],
    dhcp_tx: [PacketMetadata::EMPTY; 1],
});

/// The interface before the USB device is connected: [Interface::start] brings it to life.
pub struct Interface {
    addresses: Addresses,
    seed: u64,
    ncm: NcmRunner,
    device: NetDevice,
    out: BulkOut<Mmio, EP_DATA, Single>,
    inp: BulkIn<Mmio, EP_DATA, Single>,
    notify: InterruptIn<Mmio, EP_NOTIFY>,
}

impl Interface {
    /// Takes the endpoints of the network function from `driver`, before it is connected. The control half goes into
    /// the USB device.
    pub fn new(driver: &UsbDriver, uid: &[u8; 12]) -> (ncm::Control, Self) {
        let addresses = Addresses::from_uid(uid);
        let (control, ncm, device) = NET.split::<Desc>(addresses.device_mac, addresses.host_mac);
        let interface = Interface {
            addresses,
            seed: u64::from(uid_hash(uid)),
            ncm,
            device,
            out: driver.bulk_out::<EP_DATA, Single>(),
            inp: driver.bulk_in::<EP_DATA, Single>(),
            notify: driver.interrupt_in::<EP_NOTIFY>(),
        };
        (control, interface)
    }

    /// Spawns the tasks of the interface and returns the API server of its client. Not inlined, so its buffers' frame
    /// isn't part of the boot task's.
    #[inline(never)]
    pub fn start(self, spawner: Spawner) -> NetServer {
        static RESOURCES: StaticCell<StackResources<SOCKETS>> = StaticCell::new();
        static RUNNER: StaticCell<embassy_net::Runner<'static, NetDevice>> = StaticCell::new();
        static HUB: StaticCell<Hub> = StaticCell::new();

        let device_ip = Ipv4Address::from(self.addresses.device);
        let config = embassy_net::Config::ipv4_static(StaticConfigV4 {
            address: Ipv4Cidr::new(device_ip, PREFIX_LEN),
            gateway: None,
            dns_servers: Default::default(),
        });
        let (stack, runner) = embassy_net::new(
            self.device,
            config,
            RESOURCES.init_with(StackResources::new),
            self.seed,
        );
        info!("net: {}", self.addresses);

        let b = BUFFERS.take();
        let meta = METADATA.take();
        let mut dhcp_socket = UdpSocket::new(
            stack,
            &mut meta.dhcp_rx,
            &mut b.dhcp_rx,
            &mut meta.dhcp_tx,
            &mut b.dhcp_tx,
        );
        // fails for port 0 or a socket bound before
        unwrap!(dhcp_socket.bind(dhcp::SERVER_PORT));
        let mut udp_socket = UdpSocket::new(
            stack,
            &mut meta.udp_rx,
            &mut b.udp_rx,
            &mut meta.udp_tx,
            &mut b.udp_tx,
        );
        unwrap!(udp_socket.bind(IpListenEndpoint {
            addr: Some(device_ip.into()),
            port: UDP_PORT,
        }));

        spawner.spawn(unwrap!(ncm_task(self.ncm, self.out, self.inp, self.notify)));
        spawner.spawn(unwrap!(stack_task(RUNNER.init(runner))));
        spawner.spawn(unwrap!(dhcp_task(dhcp_socket, self.addresses)));
        let hub: &'static Hub = HUB.init_with(Hub::new);
        for (slot, (rx, tx)) in b.tcp_rx.iter_mut().zip(&mut b.tcp_tx).enumerate() {
            let socket = TcpSocket::new(stack, rx, tx);
            spawner.spawn(unwrap!(http::http_task(
                slot,
                socket,
                hub,
                self.addresses.device
            )));
        }

        let (tx, rx) = transport::split(hub, udp_socket, Ipv4Address::from(self.addresses.host));
        let server = ww_device::Server::new(
            crate::ww::link_config(),
            tx,
            rx,
            EmbassyClock,
            &mut b.scratch,
            &mut b.event_scratch,
        )
        .with_medium(Client::Net);
        #[cfg(feature = "holds")]
        let server = server.with_lifecycle(&crate::ww::holds::HOLDS);
        server
    }
}

#[embassy_executor::task]
async fn ncm_task(
    runner: NcmRunner,
    out: BulkOut<Mmio, EP_DATA, Single>,
    inp: BulkIn<Mmio, EP_DATA, Single>,
    notify: InterruptIn<Mmio, EP_NOTIFY>,
) -> ! {
    runner.run(out, inp, notify).await
}

#[embassy_executor::task]
async fn stack_task(runner: &'static mut embassy_net::Runner<'static, NetDevice>) -> ! {
    runner.run().await
}

/// Gives the computer its address. Answers go to everyone on the link, as a client without an address needs: that is
/// the computer alone.
#[embassy_executor::task]
async fn dhcp_task(mut socket: UdpSocket<'static>, addresses: Addresses) -> ! {
    let config = dhcp::Config {
        server: addresses.device,
        client: addresses.host,
        prefix_len: PREFIX_LEN,
    };
    let client = IpEndpoint::new(Ipv4Address::BROADCAST.into(), dhcp::CLIENT_PORT);
    loop {
        let answer = socket
            .recv_from_with(|request, _| dhcp::answer(request, &config))
            .await;
        let Some(answer) = answer else {
            // a release, an information request, or no DHCP at all
            cnt!(dhcp_ignored: u32);
            continue;
        };
        match with_timeout(SEND_TIMEOUT, socket.send_to(&answer, client)).await {
            Ok(Ok(())) => {
                cnt!(dhcp_answers: u32);
            }
            // the client asks again
            _ => {
                cnt!(dhcp_send_errors: u32, warn);
            }
        }
    }
}
