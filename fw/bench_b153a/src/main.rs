//! Bench image for the one rev A board (B153A): runs the release firmware's USB, network, boot, settings and ADC code
//! on real hardware (FW-120). README.md has the pin states, the ways back and the run list.
//!
//! The modules under test are the release's own files, taken by path. The modules that drive rev B's pins are not in
//! this image: [`power`], [`vio`], [`swd`] and the others here have their names and answer "off" or "refused", so no
//! call of the API can move a pin of the plug, the SBU lines, the header or a power switch.
#![no_std]
#![no_main]

#[path = "../../portwright/src/acm.rs"]
mod acm;
#[expect(dead_code, reason = "only the release's pin modules use the rest")]
#[path = "../../portwright/src/adc.rs"]
mod adc;
mod bench;
mod board;
#[cfg_attr(
    not(feature = "boot-page"),
    expect(dead_code, reason = "image 1 reads the boot word itself")
)]
#[path = "../../portwright/src/boot.rs"]
mod boot;
#[path = "../../portwright/src/button.rs"]
mod button;
#[path = "../../portwright/src/can/trim.rs"]
mod can_trim;
mod clock;
#[path = "../../portwright/src/cmsis_dap.rs"]
mod cmsis_dap;
#[path = "../../portwright/src/cpu.rs"]
mod cpu;
mod expander;
mod gate;
mod hub;
mod i2c;
#[path = "../../portwright/src/init.rs"]
mod init;
#[path = "../../portwright/src/last_reset.rs"]
mod last_reset;
mod led;
#[path = "../../portwright/src/log.rs"]
mod log;
#[path = "../../portwright/src/net/mod.rs"]
mod net;
mod pd;
mod pin_events;
mod pins;
mod plug_gpio;
mod power;
mod pwr_cut;
#[expect(
    dead_code,
    unused_imports,
    reason = "only the release's pin modules use the rest"
)]
#[path = "../../portwright/src/rx_pool.rs"]
mod rx_pool;
mod sbu_path;
mod sbu_uart;
#[path = "../../portwright/src/settings.rs"]
mod settings;
mod swd;
#[path = "../../portwright/src/sync.rs"]
mod sync;
mod target;
mod uart;
mod ucpd;
mod vio;
#[path = "../../portwright/src/ww/mod.rs"]
mod ww;

use assign_resources::assign_resources;
use cnt::cnt;
use cortex_m_rt::exception;
use defmt::{error, info, unwrap};
use embassy_stm32::rcc::mux::{Adcsel, Usbsel};
use embassy_stm32::rcc::{
    AHBPrescaler, APBPrescaler, Hsi, Hsi48Config, HsiSysDiv, LsConfig, Pll, PllMul, PllPDiv,
    PllPreDiv, PllRDiv, PllSource, Sysclk,
};
use embassy_stm32::{Peri, bind_interrupts, dma, peripherals};

assign_resources! {
    adc: AdcResources {
        adc: ADC1,
        /// Must match the DMA interrupt bound in Irqs
        dma: DMA1_CH1,
        pa3: PA3,
        pa7: PA7,
        pb0: PB0,
    }
    usb: UsbResources {
        usb: USB,
        pa12: PA12,
        pa11: PA11,
    }
    settings: SettingsResources {
        flash: FLASH,
    }
    clock: ClockResources {
        tim17: TIM17,
        /// The release's trim measures with it (`can_trim`)
        tim14: TIM14,
    }
}

bind_interrupts!(pub struct Irqs {
    DMA1_CHANNEL1 => dma::InterruptHandler<peripherals::DMA1_CH1>;
    USB_UCPD1_2 => bedrock_usb::v4::embassy::InterruptHandler<peripherals::USB>;
});

/// HCLK as set up in `boot`: bedrock_usb's short waits count in it.
const HCLK_HZ: u32 = 64_000_000;

#[cortex_m_rt::entry]
fn main() -> ! {
    log::init_rtt();
    // image 1 has no boot page: it decides itself, before anything else runs (src/bench.rs)
    let start = bench::early();
    board::power_off();
    pins::capture_boot();
    cpu::run(|spawner| spawner.spawn(unwrap!(boot(spawner, start))))
}

/// The release's clock tree. Only UCPD1 differs: rev A has Rd resistors on the receptacle.
fn clocks() -> embassy_stm32::Config {
    let mut config = embassy_stm32::Config::default();
    config.rcc.hsi = Some(Hsi {
        sys_div: HsiSysDiv::Div1,
    });
    config.rcc.pll = Some(Pll {
        source: PllSource::Hsi,
        prediv: PllPreDiv::Div1,
        mul: PllMul::Mul8,
        divp: Some(PllPDiv::Div4),
        divq: None,
        divr: Some(PllRDiv::Div2),
    });
    config.rcc.sys = Sysclk::Pll1R;
    config.rcc.ahb_pre = AHBPrescaler::Div1;
    config.rcc.apb1_pre = APBPrescaler::Div1;
    config.rcc.hsi48 = Some(Hsi48Config {
        sync_from_usb: true,
    });
    config.rcc.mux.adcsel = Adcsel::Pll1P;
    config.rcc.mux.usbsel = Usbsel::Hsi48;
    // the backup domain (boot word, the hub's reset line) survives a reset only while this matches what BDCR holds
    config.rcc.ls = LsConfig::default_lsi();
    config
}

#[embassy_executor::task]
async fn boot(spawner: embassy_executor::Spawner, start: bench::Start) {
    info!("portwright bench B153A starting...");
    let last_reset = last_reset::boot();
    let warm = !matches!(
        last_reset.view().cause,
        bedrock_crash::Cause::PowerOn | bedrock_crash::Cause::Brownout
    );
    let p = embassy_stm32::init(clocks());
    // The flash prefetch off again, as the release does and for its reason (ES0548 2.2.10, ../portwright/src/main.rs)
    embassy_stm32::pac::FLASH
        .acr()
        .modify(|w| w.set_prften(false));
    init::init();
    boot::keep_word(start.word);
    let r = split_resources!(p);
    let b = board::split_board!(p);
    board::hold(b.fixed);
    // sets PB10 to analog, which the hub's bus takes over after it
    let adc_inputs = board::adc_inputs(b.adc);

    // The hub before anything that can fail: the ROM bootloader is seen on USB only behind a running hub, and the hub
    // keeps running through every reset from here on.
    let hub = hub::bring_up(b.hub, warm).await;
    if start.is_rescue {
        bench::rescue(start.word);
    }
    bench::crash_if_asked();
    spawner.spawn(unwrap!(boot::feed_task()));
    spawner.spawn(unwrap!(boot::healthy_task()));
    spawner.spawn(unwrap!(boot::reboot_task()));
    spawner.spawn(unwrap!(hub::watchdog_task(hub)));
    spawner.spawn(unwrap!(bench::crash_task()));

    spawner.spawn(unwrap!(led::led_task(b.leds)));
    led::set(led::Led::Power, led::Mode::Off);
    led::set(led::Led::Status, bedrock_led::look::OK.mode);

    spawner.spawn(unwrap!(adc::adc_task(r.adc, adc_inputs)));
    spawner.spawn(unwrap!(button::button_task()));
    spawner.spawn(unwrap!(clock::clock_task(r.clock.tim17)));
    spawner.spawn(unwrap!(clock::release_trim_task(spawner, r.clock.tim14)));
    spawner.spawn(unwrap!(uart::loopback_task()));
    spawner.spawn(unwrap!(sbu_uart::loopback_task()));

    let usb_driver = bedrock_usb::v4::embassy::new::<ww::Desc, _, _>(
        r.usb.usb,
        Irqs,
        r.usb.pa12,
        r.usb.pa11,
        &ww::USB_STATE,
        HCLK_HZ,
    );
    let settings = settings::open(r.settings.flash).await;
    ww::start(spawner, usb_driver, last_reset, settings).await;
    info!("init done");
}

#[exception]
unsafe fn DefaultHandler(irqn: i16) {
    cnt!(unhandled_exceptions: u32, warn);
    cnt::bkp_cnt!(unhandled_exceptions_total: u32, warn);
    error!("unhandled exception, IRQn = {}", irqn);
}

#[exception]
unsafe fn HardFault(ef: &cortex_m_rt::ExceptionFrame) -> ! {
    let exc_return = bedrock_crash::exc_return!(); // first: lr still holds EXC_RETURN here
    pwr_cut::force_off();
    // SAFETY: the frame and EXC_RETURN are this fault's
    unsafe { bedrock_crash::capture_fault(ef, exc_return, last_reset::uptime_ms()) };
    cnt::bkp_cnt!(hard_faults: u32, error);
    error!(
        "HardFault pc={=u32:#010x} lr={=u32:#010x}",
        ef.pc(),
        ef.lr()
    );
    bedrock_crash::reset()
}
