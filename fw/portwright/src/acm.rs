//! The serial port of the computer (feature `acm`, API-20): a CDC-ACM function on the composite device, a second door to
//! `uart[0]`. Any terminal program opens it, which is why it is a COM port: the other functions need our software.
//!
//! Who has the UART, and what the terminal is told, is [portwright_board::acm]'s; the server task runs that
//! (`src/ww/acm.rs`), as it opens and closes `uart[0]` for WireWeaver too. The task here moves bytes:
//!
//! - **To the line**: a packet is taken from the host only once the ones before it are in the UART's queue, so the
//!   host waits while the line is slow. Between two line settings it waits as well ([Gate::Hold]).
//! - **To the host**: received bytes go through [TO_HOST]. The receiver waits for room for [ROOM_WAIT] at most, then the
//!   terminal counts as stalled and loses bytes, counted, until it reads again: the copy on `uart[0].rx` goes on.
//!
//! It is kept small, as the image has little flash left: one task with two loops, which look at the gate and the queue
//! every [POLL] only while they hold a packet. The notification endpoint stays silent, so the terminal's driver does
//! not count line errors; `uart[0].rx` carries them.
//!
//! Known limit: a program that never raises DTR does not open the port.

use core::sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering};

use crate::sbu_uart;
use crate::ww::{Desc, UsbDriver};
use bedrock_usb::acm::{Control, LineCoding, Port, State, Status};
use bedrock_usb::buffer::Single;
use bedrock_usb::desc::{Function, Str};
use bedrock_usb::v4::{BulkIn, BulkOut, Mmio};
use cnt::cnt;
use embassy_futures::join::join;
use embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;
use embassy_sync::pipe::Pipe;
use embassy_time::{Duration, Timer};
use portwright_api::UartOwner;
use portwright_board::acm::{Gate, Line, Text};

/// Endpoint registers of the function, fixed like those of `src/ww/mod.rs`.
const EP_DATA: u8 = 4;
const EP_NOTIFY: u8 = 6;
const PACKET: usize = 64;

pub const FUNCTION: Function = bedrock_usb::acm_function! {
    data: EP_DATA, notify: EP_NOTIFY, max_packet: PACKET as u16, name: Str::Const("Portwright UART (SBU)")
};

/// Bytes for the host held here, 2.5 ms at 1 Mbaud: the host asks several times per ms.
const TO_HOST_LEN: usize = 256;
const _: () = assert!(TO_HOST_LEN >= portwright_board::acm::TEXT_MAX);
/// How long a receiver waits for a host that does not read: its DMA ring holds 5 ms at 5.8 Mbaud.
const ROOM_WAIT: Duration = Duration::from_millis(2);
const ROOM_POLL: Duration = Duration::from_micros(250);
/// How often a held packet asks whether it may go, and an endpoint without a host whether there is one.
const POLL: Duration = Duration::from_millis(1);

/// How many looks a packet waits for the server task to see that the port was opened: it looks every 10 ms.
const OPEN_TURNS: u32 = 30;

static STATE: State = State::new();
static TO_HOST: Pipe<CriticalSectionRawMutex, TO_HOST_LEN> = Pipe::new();
/// [TO_HOST] stayed full: the terminal does not read.
static STALLED: AtomicBool = AtomicBool::new(false);
/// [Gate] as the server task set it.
static GATE: AtomicU8 = AtomicU8::new(Gate::Closed as u8);
/// Bytes of a packet on their way into the UART's queue.
static IN_HAND: AtomicU32 = AtomicU32::new(0);

/// The bulk pair, taken before the USB device is connected.
pub struct Endpoints {
    out: BulkOut<Mmio, EP_DATA, Single>,
    inp: BulkIn<Mmio, EP_DATA, Single>,
}

/// The function's part of endpoint 0 for the USB device, its status for the server task and its endpoints.
pub fn split(driver: &UsbDriver) -> (Control, Port, Endpoints) {
    let (control, _silent, port) = STATE.split::<Desc>(supported);
    let endpoints = Endpoints {
        out: driver.bulk_out::<EP_DATA, Single>(),
        inp: driver.bulk_in::<EP_DATA, Single>(),
    };
    (control, port, endpoints)
}

/// The line `uart[0]` runs for a line coding, `None` for one it does not have.
fn line_of(coding: &LineCoding) -> Option<Line> {
    Line::from_coding(coding.to_bytes()).filter(|l| crate::uart::rate_for(l.baud).is_some())
}

fn supported(coding: &LineCoding) -> bool {
    line_of(coding).is_some()
}

/// The line of the terminal: an unsupported coding never gets into the status.
pub fn line(status: &Status) -> Line {
    line_of(&status.line).unwrap_or(Line::DEFAULT)
}

pub fn set_gate(gate: Gate) {
    GATE.store(gate as u8, Ordering::Relaxed);
}

/// Bytes of the terminal that are not on the line yet.
pub fn pending() -> u32 {
    IN_HAND.load(Ordering::Relaxed) + sbu_uart::tx_pending()
}

/// Shows `text` in the terminal, whole or not at all.
pub fn say(text: Text) {
    let text = text.as_str().as_bytes();
    if TO_HOST.free_capacity() < text.len() {
        cnt!(acm_text_dropped: u32);
        return;
    }
    received(text);
}

/// Drops what a terminal that is gone did not read.
pub fn forget() {
    TO_HOST.clear();
    STALLED.store(false, Ordering::Relaxed);
}

/// Waits until [TO_HOST] has room for a packet, unless the terminal is stalled or has no session.
pub async fn wait_room() {
    let has_room = || TO_HOST.free_capacity() >= PACKET;
    if sbu_uart::owner() != UartOwner::Acm {
        return;
    }
    if has_room() {
        STALLED.store(false, Ordering::Relaxed);
        return;
    }
    if STALLED.load(Ordering::Relaxed) {
        return;
    }
    for _ in 0..ROOM_WAIT.as_ticks() / ROOM_POLL.as_ticks() {
        Timer::after(ROOM_POLL).await;
        if has_room() {
            return;
        }
    }
    STALLED.store(true, Ordering::Relaxed);
}

/// How many bytes the receiver may take at once so that none is lost: all it can while the terminal is stalled.
pub fn room() -> usize {
    if sbu_uart::owner() != UartOwner::Acm || STALLED.load(Ordering::Relaxed) {
        usize::MAX
    } else {
        TO_HOST.free_capacity()
    }
}

/// Bytes for the terminal; what finds no room is lost and counted.
pub fn received(bytes: &[u8]) {
    let mut rest = bytes;
    while !rest.is_empty() {
        let Ok(n) = TO_HOST.try_write(rest) else {
            cnt!(acm_rx_lost: u32);
            return;
        };
        rest = rest.get(n..).unwrap_or_default();
    }
}

/// Serves the function for the life of the firmware.
#[embassy_executor::task]
pub async fn acm_task(e: Endpoints) {
    join(to_line(e.out), to_host(e.inp)).await;
}

/// Packets of the host into the UART's queue.
async fn to_line(mut out: BulkOut<Mmio, EP_DATA, Single>) {
    let mut packet = [0; PACKET];
    loop {
        // an error: the host has no configuration set
        let n = out.read(&mut packet).await.unwrap_or(0);
        let mut rest = packet.get(..n).unwrap_or_default();
        let mut turn = 0u32;
        loop {
            rest = deliver(rest, turn);
            turn = turn.saturating_add(1);
            if rest.is_empty() && n > 0 {
                break;
            }
            Timer::after(POLL).await;
            if n == 0 {
                break;
            }
        }
    }
}

/// Moves what may go of a packet that is held for `turn` looks, and gives the rest.
fn deliver(packet: &[u8], turn: u32) -> &[u8] {
    let gate = GATE.load(Ordering::Relaxed);
    // a packet that began to go out goes with its session
    let has_begun = IN_HAND.load(Ordering::Relaxed) > 0;
    let rest =
        if gate == Gate::Pass as u8 && sbu_uart::begun() || gate == Gate::Hold as u8 && has_begun {
            packet.get(sbu_uart::queue(packet)..).unwrap_or_default()
        } else if gate == Gate::Drop as u8 || gate == Gate::Closed as u8 && turn >= OPEN_TURNS {
            cnt!(acm_tx_dropped: u32);
            &[]
        } else {
            return packet;
        };
    IN_HAND.store(rest.len() as u32, Ordering::Relaxed);
    rest
}

/// [TO_HOST] to the host.
async fn to_host(mut inp: BulkIn<Mmio, EP_DATA, Single>) {
    let mut packet = [0; PACKET];
    let mut n = 0;
    loop {
        // a full last packet: without an empty one after it the driver keeps the data back
        n = if n == PACKET && TO_HOST.is_empty() {
            0
        } else {
            TO_HOST.read(&mut packet).await
        };
        if inp
            .write(packet.get(..n).unwrap_or_default())
            .await
            .is_err()
        {
            // the host took the configuration away
            Timer::after(POLL).await;
        }
    }
}
