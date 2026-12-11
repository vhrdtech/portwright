//! Hardware check of the console (CORE-9) on the plug UART: opens it and waits for a line in the call patterns the
//! Python binding and the CLI use, to tell which one loses the received bytes.
//!
//! ```sh
//! cargo run -p portwright-core --example console_probe -- --pattern phase one-task
//! cargo run -p portwright-core --example console_probe -- --pattern phase spawn
//! cargo run -p portwright-core --example console_probe -- --pattern phase read-at-open
//! cargo run -p portwright-core --example console_probe -- --pattern phase raw
//! ```
//!
//! * `one-task`: open, power on and wait in one `block_on`, as `pw uart expect` does.
//! * `spawn`: open the port in one `block_on`, power on in another, wait in a task spawned later and polled by short
//!   `block_on`s, as `uart.plug.open()` and `console.expect()` of the Python binding do.
//! * `read-at-open`: `spawn`, with a receive of `--read-s` seconds right after the port opens, in its `block_on`.
//! * `raw`: `spawn` without the console: the spawned task prints every stream event it receives.
//!
//! `--open-first` opens the port before the power goes on; by default the power goes on first. `--orientation` sets
//! `plug.orientation` before the port opens and puts the old value back at the end. The power is off at the end. Examples build with portwright-core's `mock` feature (its dev-dependency); on a USB dongle the mock's
//! pacing stays off.

use std::num::NonZeroUsize;
use std::time::{Duration, Instant};

use anyhow::Result;
use clap::{Parser, ValueEnum};
use portwright_core::api::{Orientation, VbusMode};
use portwright_core::console::Console;
use portwright_core::console::expect::{ExpectOptions, Pattern};
use portwright_core::levels::{Side, UartPort};
use portwright_core::{Dongle, Selector, vbus};
use tokio::runtime::Runtime;
use wire_weaver_client::StreamEvent;

/// How often the waiting thread looks up from the task, as the binding's signal check.
const POLL: Duration = Duration::from_millis(100);

#[derive(Parser)]
#[command(about = "Plug UART console: which call pattern receives (CORE-9)")]
struct Args {
    /// Which dongle (as `pw --device`), when more than one is connected
    #[arg(long)]
    device: Option<Selector>,
    /// The line to wait for
    #[arg(long, default_value = "phase")]
    pattern: String,
    /// Seconds to wait for it
    #[arg(long, default_value_t = 4.0)]
    timeout_s: f64,
    /// Seconds of the receive at open (`read-at-open`)
    #[arg(long, default_value_t = 2.0)]
    read_s: f64,
    /// Line rate
    #[arg(long, default_value_t = 115_200)]
    baud: u32,
    /// Open the port before the power goes on
    #[arg(long)]
    open_first: bool,
    /// `plug.orientation` while the probe runs
    #[arg(long, value_enum)]
    orientation: Option<Orient>,
    #[arg(value_enum)]
    mode: Mode,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Mode {
    OneTask,
    Spawn,
    ReadAtOpen,
    Raw,
}

#[derive(Clone, Copy, ValueEnum)]
enum Orient {
    Auto,
    Normal,
    Swapped,
}

impl From<Orient> for Orientation {
    fn from(o: Orient) -> Self {
        match o {
            Orient::Auto => Self::Auto,
            Orient::Normal => Self::Normal,
            Orient::Swapped => Self::Swapped,
        }
    }
}

/// Sets `plug.orientation` to `wanted`, answers the value it had.
async fn orient(dongle: &Dongle, wanted: Option<Orient>) -> Result<Orientation> {
    let old = dongle.plug().orientation().await?;
    if let Some(o) = wanted {
        dongle.plug().set_orientation(o.into()).await?;
    }
    println!(
        "orientation: {old:?} -> {:?}",
        dongle.plug().orientation().await?
    );
    Ok(old)
}

fn runtime() -> Result<Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

async fn open_port(dongle: &Dongle, baud: u32) -> Result<UartPort> {
    let uart = dongle.uart(Side::Plug);
    let line = uart.line(Some(baud), None).await?;
    println!("line: {line:?}");
    let (set, port) = uart.open(line).await?;
    println!("set: {set:?}");
    Ok(port)
}

async fn power_on(dongle: &Dongle) -> Result<()> {
    dongle
        .plug()
        .set_vbus_mode(vbus::force_on(vbus::DEFAULT_MAX_VOLTAGE_V))
        .await?;
    println!("power on: {:?}", dongle.plug().vbus().await?);
    Ok(())
}

/// Receives for `secs`, printing what each event is.
async fn receive(port: &mut UartPort, secs: f64) -> u64 {
    let until = tokio::time::Instant::now() + Duration::from_secs_f64(secs);
    let mut bytes = 0;
    while let Ok(event) = tokio::time::timeout_at(until, port.rx.recv_event()).await {
        match event {
            Ok(StreamEvent::Item { value, .. }) => {
                let b = value.bytes.into_inner();
                bytes += b.len() as u64;
                println!(
                    "  item {} bytes: {:?}",
                    b.len(),
                    String::from_utf8_lossy(&b)
                );
            }
            Ok(other) => println!("  event {other:?}"),
            Err(e) => {
                println!("  error {e}");
                break;
            }
        }
    }
    bytes
}

fn options(args: &Args) -> ExpectOptions {
    ExpectOptions {
        pattern: Pattern::text(args.pattern.clone()),
        fail_on: Vec::new(),
        timeout: Duration::from_secs_f64(args.timeout_s),
    }
}

fn report(console: &Console, summary: &portwright_core::console::expect::ExpectSummary) {
    println!(
        "outcome {:?} after {:?}: received {}, lost {}; console log {} bytes: {:?}",
        summary.outcome,
        summary.elapsed,
        console.received(),
        console.lost(),
        console.log().len(),
        String::from_utf8_lossy(console.log())
    );
}

fn one_task(rt: &Runtime, args: &Args) -> Result<()> {
    rt.block_on(async {
        let dongle = Dongle::open(args.device.as_ref()).await?;
        let old = orient(&dongle, args.orientation).await?;
        if !args.open_first {
            power_on(&dongle).await?;
        }
        let port = open_port(&dongle, args.baud).await?;
        if args.open_first {
            power_on(&dongle).await?;
        }
        let mut console = Console::new(port, NonZeroUsize::new(1 << 20).expect("not zero"));
        let summary = console
            .expect(&options(args), std::future::pending())
            .await?;
        report(&console, &summary);
        dongle.plug().set_vbus_mode(VbusMode::ForceOff).await?;
        dongle.plug().set_orientation(old).await?;
        drop(console);
        dongle.close().await?;
        Ok(())
    })
}

fn spawned(rt: &Runtime, args: &Args) -> Result<()> {
    let dongle = rt.block_on(Dongle::open(args.device.as_ref()))?;
    let old = rt.block_on(orient(&dongle, args.orientation))?;
    if !args.open_first {
        rt.block_on(power_on(&dongle))?;
    }
    let read_s = (args.mode == Mode::ReadAtOpen).then_some(args.read_s);
    let mut port = rt.block_on(async {
        let mut port = open_port(&dongle, args.baud).await?;
        if let Some(secs) = read_s {
            let bytes = receive(&mut port, secs).await;
            println!("read at open: {bytes} bytes in {secs} s");
        }
        anyhow::Ok(port)
    })?;
    if args.open_first {
        rt.block_on(power_on(&dongle))?;
    }
    let started = Instant::now();
    if args.mode == Mode::Raw {
        let timeout_s = args.timeout_s;
        let mut task = rt.spawn(async move {
            let bytes = receive(&mut port, timeout_s).await;
            (port, bytes)
        });
        let (port, bytes) = poll(rt, &mut task)?;
        println!("raw: {bytes} bytes in {:?}", started.elapsed());
        drop(port);
    } else {
        let options = options(args);
        let mut console = Console::new(port, NonZeroUsize::new(1 << 20).expect("not zero"));
        let mut task = rt.spawn(async move {
            let summary = console.expect(&options, std::future::pending()).await;
            (console, summary)
        });
        let (console, summary) = poll(rt, &mut task)?;
        report(&console, &summary?);
    }
    rt.block_on(async {
        dongle.plug().set_vbus_mode(VbusMode::ForceOff).await?;
        dongle.plug().set_orientation(old).await?;
        dongle.close().await?;
        anyhow::Ok(())
    })
}

/// Waits for `task` in short `block_on`s, as the binding does between its signal checks.
fn poll<T: Send + 'static>(rt: &Runtime, task: &mut tokio::task::JoinHandle<T>) -> Result<T> {
    loop {
        if let Ok(done) = rt.block_on(async { tokio::time::timeout(POLL, &mut *task).await }) {
            return Ok(done?);
        }
    }
}

fn main() -> Result<()> {
    let args = Args::parse();
    let rt = runtime()?;
    match args.mode {
        Mode::OneTask => one_task(&rt, &args),
        Mode::Spawn | Mode::ReadAtOpen | Mode::Raw => spawned(&rt, &args),
    }
}
