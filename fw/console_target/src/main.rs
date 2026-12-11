//! NUCLEO-G0B1RE bench target for `pw trace`: a console on USART1 whose lines mark steps of the board's current.
//!
//! Every second the firmware alternates two phases and prints one line at each change:
//! - `phase busy n=N`: LD4 (PA5) on, the CPU spins at 64 MHz;
//! - `phase idle n=N`: LD4 off, the CPU sleeps (the executor waits in WFE).
//!
//! USART1 at 115200 8N1 on PC4 (TX, D1) and PC5 (RX, D0); received bytes are echoed back.
#![no_std]
#![no_main]

use defmt::{info, unwrap, warn};
use defmt_rtt as _;
use embassy_executor::Spawner;
use embassy_stm32::{
    bind_interrupts,
    gpio::{Level, Output, Speed},
    peripherals,
    rcc::{Hsi, HsiSysDiv, Pll, PllMul, PllPreDiv, PllRDiv, PllSource, Sysclk},
    usart::{self, BufferedUart, BufferedUartRx, BufferedUartTx},
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, mutex::Mutex};
use embassy_time::{Duration, Instant, Timer, block_for};
use embedded_io_async::Write;
use panic_probe as _;
use static_cell::StaticCell;

bind_interrupts!(struct Irqs {
    USART1 => usart::BufferedInterruptHandler<peripherals::USART1>;
});

/// Length of each phase.
const PHASE: Duration = Duration::from_secs(1);

/// The console's transmitter, shared by the phase loop and the echo task so their writes do not interleave.
type Tx = Mutex<CriticalSectionRawMutex, BufferedUartTx<'static>>;

static TX_BUF: StaticCell<[u8; 256]> = StaticCell::new();
static RX_BUF: StaticCell<[u8; 64]> = StaticCell::new();
static TX: StaticCell<Tx> = StaticCell::new();

#[embassy_executor::main]
async fn main(spawner: Spawner) {
    let mut config = embassy_stm32::Config::default();
    // SYSCLK 64 MHz (the maximum, for a clear busy current): HSI16 / 1 * 8 = 128 MHz VCO, / 2
    config.rcc.hsi = Some(Hsi {
        sys_div: HsiSysDiv::Div1,
    });
    config.rcc.pll = Some(Pll {
        source: PllSource::Hsi,
        prediv: PllPreDiv::Div1,
        mul: PllMul::Mul8,
        divp: None,
        divq: None,
        divr: Some(PllRDiv::Div2),
    });
    config.rcc.sys = Sysclk::Pll1R;
    let p = embassy_stm32::init(config);
    // The image sits in bank 1 only, so the prefetch erratum across banks (ES0548 2.2.10) does not apply.

    let mut led = Output::new(p.PA5, Level::Low, Speed::Low);

    let mut uart_config = usart::Config::default();
    uart_config.baudrate = 115_200;
    // No pull-up on RX: the dongle's `Auto` orientation finds the DUT's TX as the only SBU line idling high
    let uart = unwrap!(BufferedUart::new(
        p.USART1,
        p.PC4,
        p.PC5,
        Irqs,
        TX_BUF.init([0; 256]),
        RX_BUF.init([0; 64]),
        uart_config,
    ));
    let (tx, rx) = uart.split();
    let tx: &'static Tx = TX.init(Mutex::new(tx));
    spawner.spawn(unwrap!(echo(rx, tx)));

    info!("console_target {} up", env!("CARGO_PKG_VERSION"));
    write_line(
        tx,
        concat!(
            "console_target ",
            env!("CARGO_PKG_VERSION"),
            ": NUCLEO-G0B1RE, USART1 115200 8N1, phases busy / idle of 1 s"
        )
        .as_bytes(),
    )
    .await;

    let mut n: u32 = 0;
    let mut deadline = Instant::now();
    loop {
        n = n.wrapping_add(1);
        phase_line(tx, b"phase busy n=", n).await;
        led.set_high();
        deadline += PHASE;
        block_for(deadline.saturating_duration_since(Instant::now()));

        n = n.wrapping_add(1);
        phase_line(tx, b"phase idle n=", n).await;
        led.set_low();
        deadline += PHASE;
        Timer::at(deadline).await;
    }
}

/// Echoes received text: printable ASCII, tab, CR and LF. Other bytes are dropped, such as the junk a floating RX
/// line picks up before the dongle drives it. While a busy phase runs, bytes wait in the RX buffer.
#[embassy_executor::task]
async fn echo(mut rx: BufferedUartRx<'static>, tx: &'static Tx) {
    let mut buf = [0u8; 32];
    loop {
        match rx.read(&mut buf).await {
            Ok(len) => {
                let mut text = [0u8; 32];
                let mut text_len = 0;
                let printable = buf
                    .iter()
                    .take(len)
                    .filter(|b| b.is_ascii_graphic() || matches!(b, b' ' | b'\t' | b'\r' | b'\n'));
                for (slot, byte) in text.iter_mut().zip(printable) {
                    *slot = *byte;
                    text_len += 1;
                }
                let text = text.get(..text_len).unwrap_or_default();
                if !text.is_empty()
                    && let Err(e) = tx.lock().await.write_all(text).await
                {
                    warn!("echo write: {}", e);
                }
            }
            Err(e) => warn!("rx: {}", e),
        }
    }
}

/// Writes `prefix`, `n` in decimal and a line end, without core::fmt.
async fn phase_line(tx: &Tx, prefix: &[u8], n: u32) {
    let mut line = [0u8; 32];
    let mut len = 0;
    for (slot, byte) in line.iter_mut().zip(prefix) {
        *slot = *byte;
        len += 1;
    }
    let mut digits = [0u8; 10];
    let mut count = 0;
    let mut rest = n;
    for slot in &mut digits {
        *slot = b'0' + (rest % 10) as u8;
        count += 1;
        rest /= 10;
        if rest == 0 {
            break;
        }
    }
    for (slot, digit) in line
        .iter_mut()
        .skip(len)
        .zip(digits.iter().take(count).rev())
    {
        *slot = *digit;
        len += 1;
    }
    write_line(tx, line.get(..len).unwrap_or_default()).await;
}

/// Writes one line with a CR LF end, as most consoles send it.
async fn write_line(tx: &Tx, text: &[u8]) {
    let mut tx = tx.lock().await;
    if let Err(e) = tx.write_all(text).await {
        warn!("console write: {}", e);
    }
    if let Err(e) = tx.write_all(b"\r\n").await {
        warn!("console write: {}", e);
    }
}
