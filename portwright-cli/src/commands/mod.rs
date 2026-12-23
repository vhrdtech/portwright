pub mod adc;
pub mod can;
pub mod completions;
pub mod config;
pub mod debug;
pub mod device;
pub mod each;
pub mod external;
pub mod fw;
pub mod gpio;
pub mod header;
pub mod hub;
pub mod i2c;
pub mod info;
pub mod input;
pub mod led;
pub mod pd;
pub mod power;
mod power_calibrate;
mod power_plot;
pub mod sbu;
pub mod settings;
pub mod swd;
pub mod trace;
pub mod uart;
pub mod udev;
pub mod usb;
pub mod vio;

use crate::cli::Command;
use crate::context::Context;
use crate::exit::ExitCode;
use portwright_core::Selector;

pub fn dispatch(ctx: &Context, command: Command) -> anyhow::Result<ExitCode> {
    match command {
        Command::Info => info::run(ctx),
        Command::Device(cmd) => device::run(ctx, cmd),
        Command::Each(args) => each::run(ctx, args),
        Command::Usb(cmd) => usb::run(ctx, cmd),
        Command::Pd(cmd) => pd::run(ctx, cmd),
        Command::Power(cmd) => power::run(ctx, cmd),
        Command::Header(cmd) => header::run(ctx, cmd),
        Command::Hub(cmd) => hub::run(ctx, cmd),
        Command::Input(cmd) => input::run(ctx, cmd),
        Command::Gpio(cmd) => gpio::run(ctx, cmd),
        Command::I2c(cmd) => i2c::run(ctx, cmd),
        Command::Adc(cmd) => adc::run(ctx, cmd),
        Command::Sbu(cmd) => sbu::run(ctx, cmd),
        Command::Vio(cmd) => vio::run(ctx, cmd),
        Command::Swd(cmd) => swd::run(ctx, cmd),
        Command::Led(cmd) => led::run(ctx, cmd),
        Command::Uart(cmd) => uart::run(ctx, cmd),
        Command::Can(cmd) => can::run(ctx, cmd),
        Command::Trace(cmd) => trace::run(ctx, cmd),
        Command::Settings(cmd) => settings::run(ctx, cmd),
        Command::Debug(cmd) => debug::run(ctx, cmd),
        Command::Completions(args) => completions::run(ctx, args),
        Command::Fw(cmd) => fw::run(ctx, cmd),
        Command::Udev(cmd) => udev::run(ctx, cmd),
        Command::Config(cmd) => config::run(ctx, cmd),
        Command::External(cmd) => external::run(ctx, cmd),
    }
}

/// The async runtime of one command: the WireWeaver client runs its event loop on it.
pub(crate) fn runtime() -> anyhow::Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

/// `--device` / `PORTWRIGHT_DEVICE`, parsed.
pub(crate) fn selector(ctx: &Context) -> anyhow::Result<Option<Selector>> {
    Ok(ctx
        .device
        .as_deref()
        .map(str::parse::<Selector>)
        .transpose()?)
}

/// How a command takes the host lock of the dongle it opens (CORE-8): `--lock-wait`, the host's lock folder.
pub(crate) fn lock_options(ctx: &Context) -> portwright_core::lock::LockOptions {
    let options = portwright_core::lock::LockOptions::new(ctx.lock_wait, ctx.command_line.clone());
    match &ctx.host.lock_dir {
        Some(dir) => options.in_dir(dir.clone()),
        None => options,
    }
}

/// Opens the dongle `selector` picks among the host's devices (CLI-57), under the host lock (CORE-8).
pub(crate) async fn open(
    ctx: &Context,
    selector: Option<&Selector>,
) -> portwright_core::Result<portwright_core::Dongle> {
    match &ctx.host.devices {
        Some(devices) => {
            let entry = portwright_core::device::select(devices, selector)?;
            portwright_core::Dongle::open_entry_with(entry.clone(), &lock_options(ctx)).await
        }
        None => portwright_core::Dongle::open_with(selector, &lock_options(ctx)).await,
    }
}

/// Opens the dongle `selector` picks through the dynamic client, which reaches a firmware on any wire line of
/// `portwright_api` (CLI-66), under the host lock (CORE-8).
pub(crate) async fn open_any_line(
    ctx: &Context,
    selector: Option<&Selector>,
) -> portwright_core::Result<portwright_core::any_line::AnyLine> {
    let listed = list(ctx).await?;
    let entry = portwright_core::device::select(&listed, selector)?;
    portwright_core::any_line::AnyLine::open_entry_with(entry.clone(), &lock_options(ctx)).await
}

/// The host's devices: USB (and `PORTWRIGHT_MOCK`), or the list a test gave.
pub(crate) async fn list(
    ctx: &Context,
) -> portwright_core::Result<Vec<portwright_core::DeviceEntry>> {
    match &ctx.host.devices {
        // a fixed list (tests, `pw each`): its descriptors follow what each dongle runs now, as a listing's would
        Some(devices) => {
            let mut listed = Vec::with_capacity(devices.len());
            for entry in devices {
                listed.push(entry.clone().relisted().await);
            }
            for mut dongle in ctx.host.rom_boards.sim_dongles().await {
                dongle.index = listed.len();
                listed.push(dongle);
            }
            Ok(listed)
        }
        None => portwright_core::device::list().await,
    }
}

/// Opens the selected dongle, runs `f` on it, closes the link and tears down the runtime: the shape every
/// `power` / `usb` / `header` command needs.
pub(crate) fn with_dongle<T>(
    ctx: &Context,
    f: impl AsyncFnOnce(&portwright_core::Dongle) -> portwright_core::Result<T>,
) -> anyhow::Result<T> {
    let selector = selector(ctx)?;
    with_selected(ctx, selector.as_ref(), f)
}

/// [with_dongle] on the dongle `selector` picks, whatever `--device` says.
pub(crate) fn with_selected<T>(
    ctx: &Context,
    selector: Option<&Selector>,
    f: impl AsyncFnOnce(&portwright_core::Dongle) -> portwright_core::Result<T>,
) -> anyhow::Result<T> {
    let result: portwright_core::Result<T> = runtime()?.block_on(async {
        let dongle = open(ctx, selector).await?;
        let result = f(&dongle).await;
        dongle.close().await?;
        result
    });
    Ok(result?)
}

/// `Ok(None)` for an item the firmware doesn't implement yet, instead of failing the whole command.
pub(crate) fn optional<T>(r: portwright_core::Result<T>) -> portwright_core::Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.is_unimplemented() => Ok(None),
        Err(e) => Err(e),
    }
}
