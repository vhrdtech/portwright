//! CMSIS-DAP v2 (bulk) USB interface for probe-rs, carrying the `dap_rs` command processor in `src/swd.rs`
//! (FW-15). The DAP packet is 512 bytes (`dap_rs`'s `usb-hs` feature, which only changes the size it reports in
//! `DAP_Info`) over Full-Speed 64-byte bulk endpoints (FW-19): a request is put together from several OUT packets
//! and a response split over several IN packets. Where a request ends, what happens to a truncated one and when
//! a response gets a zero-length packet is decided in the `portwright_dap` crate (repo root), which has the reasoning
//! and the unit tests; this file only moves the packets.
//!
//! [FUNCTION] is the second function of the composite USB device (`src/ww/mod.rs`, bedrock_usb); its endpoints
//! are taken from the driver by [CmsisDap::new]. Neither is used until B153B's SWD host runs (FW-89).
#![expect(
    dead_code,
    reason = "runs once FW-89 builds an SwdHost on B153B's SBU path"
)]

use bedrock_usb::buffer::Single;
use bedrock_usb::desc::{Endpoint, Function, Interface, Item, MsOsFeature, RegValue, Str};
use bedrock_usb::v4::{BulkIn, BulkOut, EndpointError, Mmio};
use cnt::cnt;
use dap_rs::dap::{Command, DapVersion};
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_time::{Duration, Timer, with_timeout};
use portwright_dap::{Assembler, DAP_PACKET_SIZE, Dropped, Event, response_needs_zlp};

use crate::swd::{self, SwdHost, SwdLines, SwdTarget};
use crate::ww::UsbDriver;

/// Not part of the CMSIS-DAP spec as a class/subclass/protocol triplet: probes identify the interface by this
/// substring in its string descriptor (what dap-rs's own `usb::dap_v2` module uses, and what probe-rs scans for).
const INTERFACE_STRING: &str = "CMSIS-DAP v2 Interface";

/// Its endpoint register: 1 and 2 are WireWeaver's (`src/ww/mod.rs`).
const EP_CMSIS_DAP: u8 = 3;

/// Full speed's bulk packet.
const MAX_PACKET_SIZE: usize = 64;

/// WinUSB on the CMSIS-DAP function on Windows, with the device interface GUID of CMSIS-DAP v2 (the one dap-rs's
/// `usb::winusb` declares, `{CDB3B5AD-293B-4663-AA36-1AAE46463776}`), so tools find the probe without a driver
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
/// and no SWO trace endpoint (not wired on this hardware, see `src/swd.rs`). Both on endpoint register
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

// `dap_rs` reports its own constant in `DAP_Info`, the buffers here are sized by ours.
const _: () = assert!(dap_rs::usb::DAP2_PACKET_SIZE as usize == DAP_PACKET_SIZE);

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

/// Runs the CMSIS-DAP v2 interface: puts every request from the host together from its bulk OUT packets,
/// processes it against `host.dap` and writes the response back. Also services `swd::release()` requests
/// (FW-15's Hi-Z disconnect) concurrently, so a bench harness is not stuck waiting behind an idle or stalled
/// probe-rs connection.
///
/// A request that never completes is dropped when the assembler's timeout runs out, so the next one starts
/// clean; dropped requests get no response (the host runs into its own timeout) and are counted.
///
/// A clean `DAP_Disconnect` already releases the SWD-host pins to Hi-Z, inside `host.dap.process_command`
/// (`dap_rs` calls `SwdPins::high_impedance_mode` on its own state machine). But a session can also end without
/// one: the host process dying, a cable pull, or any other USB reset/suspend that disables this interface's
/// endpoints. [`EndpointError::Disabled`] from either endpoint covers that case, so a bench harness only has to
/// detach probe-rs (ending the session one way or another) before cutting the DUT's power, without also having
/// to remember an explicit `sbu.release` call; `sbu.release` stays for cases that want it mid-session.
///
/// Generic over the board's pins: an embassy task that names them calls it.
pub async fn run<L: SwdLines, T: SwdTarget>(mut class: CmsisDap, mut host: SwdHost<L, T>) -> ! {
    let mut request = [0u8; DAP_PACKET_SIZE];
    let mut response = [0u8; DAP_PACKET_SIZE];
    let mut assembler = Assembler::new();
    loop {
        match select(class.wait_connection(), swd::wait_release_request()).await {
            Either::First(()) => {}
            Either::Second(()) => {
                host.release();
                swd::signal_release_done();
                continue;
            }
        }
        assembler.reset();
        loop {
            // Always room for a packet: an incomplete request is a whole number of packets short of the buffer.
            let packet = class.read_packet(&mut request[assembler.len()..]);
            let event = match select3(
                packet,
                swd::wait_release_request(),
                expire(assembler.pending()),
            )
            .await
            {
                Either3::First(Ok(n)) => assembler.packet(&request, n, MAX_PACKET_SIZE),
                Either3::First(Err(EndpointError::Disabled)) => {
                    host.release();
                    break;
                }
                Either3::First(Err(EndpointError::BufferOverflow)) => {
                    cnt!(dap_usb_overflows: u32);
                    assembler.reset();
                    continue;
                }
                Either3::Second(()) => {
                    host.release();
                    swd::signal_release_done();
                    continue;
                }
                Either3::Third(()) => assembler.timeout(),
            };
            let n = match event {
                Event::Continue => continue,
                Event::Execute(n) => n,
                Event::Dropped(Dropped::Truncated) => {
                    cnt!(dap_requests_truncated: u32);
                    continue;
                }
                Event::Dropped(Dropped::TooLong) => {
                    cnt!(dap_requests_too_long: u32);
                    continue;
                }
                Event::Dropped(Dropped::ResponseTooLong) => {
                    cnt!(dap_responses_too_long: u32);
                    continue;
                }
            };
            let command = Command::try_from(request[0]);
            // a command that moves the SWD pins runs only while no other function holds the SBU pins (API-15)
            let refused = portwright_dap::refusal(request[0]).filter(|_| match command {
                Ok(Command::DAP_Connect) => !host.prepare_connect(),
                _ => !host.claim_pins(),
            });
            let n_out = if let Some(answer) = refused {
                match response.get_mut(..answer.len()) {
                    Some(out) => {
                        out.copy_from_slice(answer);
                        answer.len()
                    }
                    None => 0,
                }
            } else {
                host.dap
                    .process_command(&request[..n], &mut response, DapVersion::V2)
            };
            // The plug CC drive (FW-17, see `src/swd.rs` module doc) goes by these two command bytes, not a real connect/disconnect callback through `dap_rs`. `response[1]` is
            // `ConnectPortResponse`, 0 = Failed.
            match command {
                Ok(Command::DAP_Connect) if n_out >= 2 && response[1] != 0 => {
                    host.connected().await
                }
                Ok(Command::DAP_Disconnect) => host.release(),
                _ => {}
            }
            if n_out == 0 {
                continue;
            }
            match with_timeout(RESPONSE_TIMEOUT, class.write_response(&response[..n_out])).await {
                Ok(Ok(())) => {}
                Ok(Err(_)) => {
                    host.release();
                    break;
                }
                Err(_) => {
                    cnt!(dap_response_timeouts: u32);
                }
            }
        }
    }
}
