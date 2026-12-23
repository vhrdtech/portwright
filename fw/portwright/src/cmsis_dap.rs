//! CMSIS-DAP v2 (bulk) USB interface for probe-rs (FW-15): moves the packets between the endpoints, the commands of
//! `portwright_dap::dap` and the SWD host (`src/swd.rs`). A DAP packet is 512 bytes over Full-Speed 64-byte bulk
//! endpoints (FW-19): a request is put together from several OUT packets and an answer split over several IN packets.
//! Where a request ends, what happens to a truncated one and when an answer gets a zero-length packet is
//! `portwright_dap`'s, with the reasoning and the unit tests.
//!
//! The 512-byte buffers are the memory of the function on SBU (`src/sbu_buffers.rs`), so only a session has them.
//! Without one the commands that work fit in 64 bytes, and a longer request gets its command's refusal.
//!
//! [FUNCTION] is a function of the composite USB device (`src/ww/mod.rs`, bedrock_usb); its endpoints are taken from
//! the driver by [CmsisDap::new].

use bedrock_usb::buffer::Single;
use bedrock_usb::desc::{Endpoint, Function, Interface, Item, MsOsFeature, RegValue, Str};
use bedrock_usb::v4::{BulkIn, BulkOut, EndpointError, Mmio};
use cnt::cnt;
use embassy_futures::select::{Either, Either4, select, select4};
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::mutex::MutexGuard;
use embassy_time::{Duration, Timer, with_timeout};
use portwright_dap::dap::{self, Dap, Host};
use portwright_dap::silence::{Silence, TICK_MS};
use portwright_dap::{Assembler, DAP_PACKET_SIZE, Dropped, Event, response_needs_zlp};

use crate::power;
use crate::sbu_buffers::{self, BUFFERS, Buffers};
use crate::swd::{self, SwdHost};
use crate::ww::UsbDriver;

/// Not part of the CMSIS-DAP spec as a class/subclass/protocol triplet: probes identify the interface by this
/// substring in its string descriptor.
const INTERFACE_STRING: &str = "CMSIS-DAP v2 Interface";

/// Its endpoint register: 1 and 2 are WireWeaver's (`src/ww/mod.rs`).
const EP_CMSIS_DAP: u8 = 3;

/// Full speed's bulk packet.
const MAX_PACKET_SIZE: usize = 64;

/// WinUSB on the CMSIS-DAP function on Windows, with the device interface GUID of CMSIS-DAP v2 (`{CDB3B5AD-293B-4663-AA36-1AAE46463776}`), so tools find the probe without a driver
/// install. A function subset of its own in the MS OS 2.0 descriptor set (FW-66).
const MS_OS_FEATURES: &[MsOsFeature] = &[
    MsOsFeature::CompatibleId {
        id: "WINUSB",
        sub_id: "",
    },
    MsOsFeature::Registry {
        name: "DeviceInterfaceGUIDs",
        value: RegValue::MultiSz(&["{CDB3B5AD-293B-4663-AA36-1AAE46463776}"]),
    },
];

/// The CMSIS-DAP v2 function: one vendor interface with a bulk OUT and a bulk IN endpoint, no HID (v1) fallback
/// and no SWO trace endpoint (not wired on this hardware). Both on endpoint register
/// [EP_CMSIS_DAP] (OUT and IN share it), fixed so the address doesn't move when another interface is added (API-8).
pub const FUNCTION: Function = Function {
    interfaces: &[Interface {
        string: Str::Const(INTERFACE_STRING),
        items: &[
            Item::Endpoint(Endpoint::bulk_out(
                EP_CMSIS_DAP,
                MAX_PACKET_SIZE as u16,
                bedrock_usb::Buffering::Single,
            )),
            Item::Endpoint(Endpoint::bulk_in(
                EP_CMSIS_DAP,
                MAX_PACKET_SIZE as u16,
                bedrock_usb::Buffering::Single,
            )),
        ],
        ..Interface::vendor()
    }],
    ms_os: MS_OS_FEATURES,
    ..Function::vendor()
};

/// How long the host may take to read a whole response. probe-rs gives up on its read after 1 s (50 ms while
/// probing the packet size), so nobody is waiting for the rest after that; without a limit a host that stopped
/// reading would keep this task, and with it `swd::release()`, stuck in the write.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(1);

/// The function's two endpoints.
pub struct CmsisDap {
    read_ep: BulkOut<Mmio, EP_CMSIS_DAP, Single>,
    write_ep: BulkIn<Mmio, EP_CMSIS_DAP, Single>,
}

impl CmsisDap {
    /// Takes the endpoints of [FUNCTION] from the driver, before it is connected.
    pub fn new(driver: &UsbDriver) -> Self {
        CmsisDap {
            read_ep: driver.bulk_out(),
            write_ep: driver.bulk_in(),
        }
    }

    async fn wait_connection(&mut self) {
        self.read_ep.wait_enabled().await;
    }

    async fn read_packet(&mut self, data: &mut [u8]) -> Result<usize, EndpointError> {
        self.read_ep.read(data).await
    }

    /// One response as one bulk transfer: whole packets, then a short or zero-length one.
    async fn write_response(&mut self, data: &[u8]) -> Result<(), EndpointError> {
        for packet in data.chunks(MAX_PACKET_SIZE) {
            self.write_ep.write(packet).await?;
        }
        if response_needs_zlp(data.len(), MAX_PACKET_SIZE, DAP_PACKET_SIZE) {
            self.write_ep.write(&[]).await?;
        }
        Ok(())
    }
}

/// Waits for the assembler's timeout, or forever between requests.
async fn expire(after: Option<portwright_dap::Timeout>) {
    match after {
        Some(timeout) => Timer::after(Duration::from_millis(timeout.millis() as u64)).await,
        None => core::future::pending().await,
    }
}

/// Waits for the next tick of the host's silence, or forever without a session.
async fn silence_tick(session: bool) {
    if session {
        Timer::after(Duration::from_millis(u64::from(TICK_MS))).await;
    } else {
        core::future::pending().await
    }
}

const _: () = assert!(DAP_PACKET_SIZE <= sbu_buffers::LEN, "a DAP packet fits");

/// The longest answer without a session: `DAP_Info`'s firmware version.
const IDLE_ANSWER: usize = 16;
const _: () = assert!(VERSION.len() + 3 <= IDLE_ANSWER, "the version fits");
const VERSION: &str = env!("REPO_VERSION");

/// The CMSIS-DAP v2 interface with its SWD host. A static: as arguments of async functions its parts would be in their
/// futures twice.
pub struct Bridge {
    usb: CmsisDap,
    host: SwdHost,
    dap: Dap,
    packets: Packets,
}

/// A request and its answer.
struct Packets {
    /// Without a session.
    request: [u8; MAX_PACKET_SIZE],
    answer: [u8; IDLE_ANSWER],
    /// With one.
    session: Option<MutexGuard<'static, CriticalSectionRawMutex, Buffers>>,
}

impl Packets {
    fn both(&mut self) -> (&mut [u8], &mut [u8]) {
        match self.session.as_deref_mut() {
            Some(Buffers { first, second }) => (
                &mut first[..DAP_PACKET_SIZE],
                &mut second[..DAP_PACKET_SIZE],
            ),
            None => (&mut self.request, &mut self.answer),
        }
    }
}

impl Bridge {
    /// Before any function has the SBU pins ([`SwdHost::new`]).
    pub fn new(usb: CmsisDap) -> Self {
        Self {
            usb,
            host: SwdHost::new(),
            dap: Dap::new(VERSION),
            packets: Packets {
                request: [0; MAX_PACKET_SIZE],
                answer: [0; IDLE_ANSWER],
                session: None,
            },
        }
    }

    /// Runs requests until a session starts or ends. The USB connection going ends one, and so does a silent host
    /// ([`Silence`]).
    async fn serve(&mut self) {
        let session = self.host.connected();
        let mut assembler = Assembler::new();
        let mut silence = Silence::new(power::gives_plug_vbus());
        // a request that is half there is finished first: its rest is no request of its own
        while self.host.connected() == session || assembler.pending().is_some() {
            // Always room for a packet: an incomplete request is a whole number of packets short of the buffer.
            let request = self.packets.both().0;
            let packet = self.usb.read_packet(&mut request[assembler.len()..]);
            let event = match select4(
                swd::wait_release_request(),
                packet,
                expire(assembler.pending()),
                // starts again with every packet, which also starts the silence again
                silence_tick(session),
            )
            .await
            {
                Either4::First(()) => {
                    self.host.disconnect();
                    swd::signal_release_done();
                    continue;
                }
                Either4::Second(Ok(n)) => {
                    silence.packet(power::gives_plug_vbus());
                    assembler.packet(self.packets.both().0, n, MAX_PACKET_SIZE)
                }
                Either4::Second(Err(EndpointError::Disabled)) => {
                    self.host.disconnect();
                    return;
                }
                Either4::Second(Err(EndpointError::BufferOverflow)) => {
                    cnt!(dap_usb_overflows: u32);
                    assembler.reset();
                    continue;
                }
                Either4::Third(()) => assembler.timeout(),
                Either4::Fourth(()) => {
                    if silence.tick(power::gives_plug_vbus()) {
                        cnt!(dap_silent_sessions: u32, warn);
                        defmt::warn!(
                            "SWD session ended: the debugger is silent and plug VBUS is off"
                        );
                        self.host.disconnect();
                    }
                    continue;
                }
            };
            let (request, answer) = self.packets.both();
            let len = match event {
                Event::Continue => continue,
                Event::Execute(n) => {
                    self.host.begin();
                    self.dap
                        .process(&mut self.host, &request[..n], answer)
                        .await
                }
                Event::Dropped(Dropped::Truncated) => {
                    cnt!(dap_requests_truncated: u32);
                    continue;
                }
                Event::Dropped(Dropped::TooLong { command }) => refuse(command, answer),
                Event::Dropped(Dropped::ResponseTooLong) => refuse(request[0], answer),
            };
            if len == 0 {
                continue;
            }
            let answer = &self.packets.both().1[..len];
            match with_timeout(RESPONSE_TIMEOUT, self.usb.write_response(answer)).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => {
                    self.host.disconnect();
                    return;
                }
                Err(_) => {
                    cnt!(dap_response_timeouts: u32);
                }
            }
        }
    }
}

/// Runs the CMSIS-DAP v2 interface: every request from the host against the SWD host, and the answer back. Beside it
/// answers `swd::release()`, so a bench is not stuck behind an idle or stalled debugger.
///
/// A request that never completes is dropped when the assembler's timeout runs out, so the next one starts clean; it
/// gets no answer (the host runs into its own timeout) and is counted.
///
/// A session also ends without a `DAP_Disconnect`: with a USB reset or suspend, which disables the endpoints
/// ([`EndpointError::Disabled`]), or once the debugger is silent while plug VBUS is off (`portwright_dap::silence`,
/// FW-71). A debugger that was only silent gets protocol errors after that, until its next `DAP_Connect`.
#[embassy_executor::task]
pub async fn dap_task(bridge: &'static mut Bridge) -> ! {
    loop {
        if bridge.host.connected() {
            bridge.packets.session = Some(BUFFERS.lock().await);
        } else if let Either::First(()) =
            select(swd::wait_release_request(), bridge.usb.wait_connection()).await
        {
            swd::signal_release_done();
            continue;
        }
        bridge.serve().await;
        bridge.packets.session = None;
    }
}

/// The answer to a request that does not fit the buffers, as without a session: its length.
fn refuse(command: u8, answer: &mut [u8]) -> usize {
    cnt!(dap_too_long: u32);
    let refusal = dap::refusal(command).unwrap_or(&[dap::INVALID]);
    match answer.get_mut(..refusal.len()) {
        Some(to) => {
            to.copy_from_slice(refusal);
            refusal.len()
        }
        None => 0,
    }
}
