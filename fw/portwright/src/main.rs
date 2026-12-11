#![no_std]
#![no_main]

mod adc;
mod board;
mod boot;
mod button;
#[cfg(swd_host)]
mod cmsis_dap;
mod cpu;
mod hub;
mod i2c;
mod init;
mod last_reset;
mod led;
mod log;
mod pd;
mod pins;
mod power;
mod sbu_uart;
mod settings;
mod swd;
mod sync;
mod uart;
mod ucpd;
mod ww;

use cnt::cnt; // cnt::bkp_cnt! for counters in backup registers
use defmt::{error, info, unwrap};

use assign_resources::assign_resources;
use cortex_m_rt::exception;
use embassy_stm32::{
    Peri, bind_interrupts, dma, i2c as i2c_drv, peripherals,
    rcc::{
        AHBPrescaler, APBPrescaler, Hsi, Hsi48Config, HsiSysDiv, LsConfig, Pll, PllMul, PllPDiv,
        PllPreDiv, PllRDiv, PllSource, Sysclk,
        mux::{Adcsel, Usbsel},
    },
    usart,
};

// The pins and timers that differ between board revisions are `board::BoardResources` (src/board.rs): the hub's,
// the VBUS switches', the SWD host's and the plug UART's among them.
assign_resources! {
    adc: AdcResources {
        adc: ADC1,
        /// Must match the DMA interrupt bound in Irqs
        dma: DMA1_CH1,
        /// H0 on rev A (IO9): only used there
        pa2: PA2,
        pa3: PA3,
        pa7: PA7,
        pb0: PB0,
        /// H0 on rev B: only used there
        pb1: PB1,
    }
    usb: UsbResources {
        usb: USB,
        /// USB D+
        pa12: PA12,
        /// USB D-
        pa11: PA11,
    }
    pwr: PwrResources {
        /// The microsecond clock of the timed plug VBUS edges (FW-32): 32 bits, its compare interrupts.
        tim2: TIM2,
    }
    uart: UartResources {
        usart5: USART5,
        /// IO7, header pin 1: USART5_TX (`src/uart.rs`)
        pb3: PB3,
        /// IO8, header pin 2: USART5_RX
        pb4: PB4,
        tx_dma: DMA1_CH2,
        /// Must match the DMA interrupt bound in Irqs
        rx_dma: DMA1_CH3,
    }
    i2c: I2cResources {
        /// `i2c[0]` on the plug SBU lines (`src/i2c.rs`, API-16); its pins are the claim table's, as the plug UART's.
        i2c1: I2C1,
        /// `i2c[1]` on the header's IO7 / IO8.
        i2c3: I2C3,
        /// The async driver needs DMA channels (`new_no_dma` panics in its async calls): DMA2 channels 2 to 5, bound
        /// in Irqs.
        i2c1_tx_dma: DMA2_CH2,
        i2c1_rx_dma: DMA2_CH3,
        i2c3_tx_dma: DMA2_CH4,
        i2c3_rx_dma: DMA2_CH5,
    }
    pd: PdResources {
        /// The plug CC PHY: the PD source (`src/pd/mod.rs`, API-30). Its pins are shared with the SWD host's CC drive
        /// through the claim table (`Holder::PdSource`, src/board.rs).
        ucpd2: UCPD2,
        /// Must match the DMA interrupt bound in Irqs
        rx_dma: DMA1_CH4,
        tx_dma: DMA1_CH5,
    }
    settings: SettingsResources {
        /// The ww_settings store in the last 4 pages of bank 2 (`SETTINGS` in memory.x, API-19).
        flash: FLASH,
    }
}

bind_interrupts!(pub struct Irqs {
    DMA1_CHANNEL1 => dma::InterruptHandler<peripherals::DMA1_CH1>;
    DMA1_CHANNEL2_3 => dma::InterruptHandler<peripherals::DMA1_CH2>, dma::InterruptHandler<peripherals::DMA1_CH3>;
    USART1 => usart::InterruptHandler<peripherals::USART1>;
    I2C1 => i2c_drv::EventInterruptHandler<peripherals::I2C1>, i2c_drv::ErrorInterruptHandler<peripherals::I2C1>;
    I2C2_3 => i2c_drv::EventInterruptHandler<peripherals::I2C3>, i2c_drv::ErrorInterruptHandler<peripherals::I2C3>;
    USART3_4_5_6_LPUART1 => usart::InterruptHandler<peripherals::USART3>, usart::InterruptHandler<peripherals::USART5>;
    DMA1_CH4_7_DMA2_CH1_5_DMAMUX1_OVR => dma::InterruptHandler<peripherals::DMA1_CH4>, dma::InterruptHandler<peripherals::DMA1_CH5>,
        dma::InterruptHandler<peripherals::DMA1_CH6>, dma::InterruptHandler<peripherals::DMA1_CH7>,
        dma::InterruptHandler<peripherals::DMA2_CH1>, dma::InterruptHandler<peripherals::DMA2_CH2>,
        dma::InterruptHandler<peripherals::DMA2_CH3>, dma::InterruptHandler<peripherals::DMA2_CH4>,
        dma::InterruptHandler<peripherals::DMA2_CH5>;
    // one vector for both: each handler looks at its own flags
    USB_UCPD1_2 => bedrock_usb::v4::embassy::InterruptHandler<peripherals::USB>, pd::phy::InterruptHandler;
});

/// HCLK as set up in `boot` (SYSCLK 64 MHz, AHB undivided): bedrock_usb's short waits (tSTARTUP, ES0548 2.16.1)
/// count in it.
const HCLK_HZ: u32 = 64_000_000;

#[cortex_m_rt::entry]
fn main() -> ! {
    log::init_rtt(); // before the first log line, so RTT has the whole boot log (src/log.rs)
    // the GPIO registers as the reset left them, before anything sets a pin up (`debug.boot_pins`, API-18)
    pins::capture_boot();
    // a ROM bootloader request or the ROM's leave: before clocks and embassy, from the reset state (FW-12); the
    // boot-loop count (FW-45)
    let start = boot::early();
    // embassy's thread-mode executor, run by hand to count the CPU's idle time (FW-43)
    cpu::run(|spawner| spawner.spawn(unwrap!(boot(spawner, start))))
}

#[embassy_executor::task]
async fn boot(spawner: embassy_executor::Spawner, start: boot::Start) {
    info!("portwright starting...");
    let last_reset = last_reset::boot(); // reset cause and crash record (src/last_reset.rs), logged
    // the hub may have run through anything but a power cycle (FW-46)
    let warm = !matches!(
        last_reset.view().cause,
        bedrock_crash::Cause::PowerOn | bedrock_crash::Cause::Brownout
    );
    let mut config = embassy_stm32::Config::default();
    // SYSCLK 64 MHz (max): HSI16 / 1 * 8 = 128 MHz VCO, / 2. AHB and APB undivided, also 64 MHz.
    config.rcc.hsi = Some(Hsi {
        sys_div: HsiSysDiv::Div1,
    });
    config.rcc.pll = Some(Pll {
        source: PllSource::Hsi,
        prediv: PllPreDiv::Div1,
        mul: PllMul::Mul8,
        // ADC 32 MHz: the fastest clock at which the longest sample time still gives Vtemp its 5 us
        divp: Some(PllPDiv::Div4),
        divq: None,
        divr: Some(PllRDiv::Div2),
    });
    config.rcc.sys = Sysclk::Pll1R;
    config.rcc.ahb_pre = AHBPrescaler::Div1;
    config.rcc.apb1_pre = APBPrescaler::Div1;
    // USB from HSI48, trimmed by CRS from USB SOF
    config.rcc.hsi48 = Some(Hsi48Config {
        sync_from_usb: true,
    });
    config.rcc.mux.adcsel = Adcsel::Pll1P;
    config.rcc.mux.usbsel = Usbsel::Hsi48;
    // RTC from LSI, embassy's default, said here: the backup domain (TAMP registers: the boot word, bkp_cnt!; RTC_CR:
    // the rev A hub hold, FW-12) survives a system reset only while this matches what BDCR holds, else embassy resets
    // the domain to change it
    config.rcc.ls = LsConfig::default_lsi();
    // Rev B: UCPD1's dead-battery Rd (DBCC1 PA9, DBCC2 PA10) is what keeps the computer's VBUS on, and the board runs
    // from it. embassy's init would strobe it away with UCPD1 off, so it stays until UCPD1 is a sink below. RM0444
    // 7.3.16: "first configure the peripheral then load the configuration to the UCPD_CCx GPIOs through the strobe
    // bits in SYSCFG registers" (notes_b153b.md N7). UCPD2 is strobed by the init as on rev A: its CC1 / DBCC1 pins
    // are the LEDs, and the plug's CC gets no Rd, so a DUT is never asked for VBUS.
    #[cfg(not(feature = "rev_a"))]
    {
        config.enable_ucpd1_dead_battery = true;
    }
    let p = embassy_stm32::init(config);
    // Flash prefetch off again: embassy-stm32 main turns it on with the 2 wait states 64 MHz needs (embassy#7276), but
    // on the G0B1 a prefetch can fail on a branch or call into the other flash bank (ES0548 2.2.10, every silicon
    // revision, no workaround but prefetch off), the CPU then runs wrong instructions. This image spans both 256 KiB
    // banks (FW-38).
    embassy_stm32::pac::FLASH
        .acr()
        .modify(|w| w.set_prften(false));
    init::init();
    let r = split_resources!(p);
    let b = board::split_board!(p);
    board::hold(b.fixed);
    #[cfg(not(feature = "rev_a"))]
    if let Err(e) = ucpd::set_role(portwright_api::UcpdPort::Ucpd1, portwright_api::CcRole::Rd) {
        cnt!(ucpd1_sink_refused: u32, warn);
        error!("UCPD1 sink: {}", e);
    }

    // A boot loop (FW-45): the hub is all the ROM bootloader needs to be seen on USB, and the code that crashes may
    // come after it. Hub up, then reset into the ROM.
    if start == boot::Start::Rescue {
        hub::bring_up(b.hub, warm).await;
        boot::rescue();
    }
    // The FW-45 test image: crashes at every start before USB is up
    if cfg!(feature = "crash-loop-test") {
        panic!("crash-loop-test image (FW-45)");
    }
    spawner.spawn(unwrap!(boot::healthy_task()));

    spawner.spawn(unwrap!(led::led_task(b.leds)));
    // red: plug VBUS (`power`, off from boot on); green: running, all good
    led::set(led::Led::Power, led::Mode::Off);
    led::set(led::Led::Status, bedrock_led::look::OK.mode);

    // Before the ADC task, which feeds its guard: plug and header VBUS off, data connected, relay open (API-11)
    power::init(r.pwr, b.pwr);
    spawner.spawn(unwrap!(power::power_task()));

    spawner.spawn(unwrap!(adc::adc_task(r.adc, adc::ChannelSet::Base)));
    spawner.spawn(unwrap!(button::button_task()));
    spawner.spawn(unwrap!(boot::reboot_task()));

    // The MCU's USB is on hub port 1: nothing enumerates until the hub is configured and attached; a hub that ran
    // through the reset with this config stays as it is, with the DUT on its other ports (FW-46). The watchdog
    // (FW-18) redoes this after a brown-out resets the hub without resetting the MCU.
    let hub = hub::bring_up(b.hub, warm).await;
    spawner.spawn(unwrap!(hub::watchdog_task(hub)));

    // Composite USB device (FS, HSI48 clock above): WireWeaver and CMSIS-DAP v2 (FW-15) on bedrock_usb, see
    // src/ww/mod.rs. Off the bus until ww::start has taken the endpoints and connects it.
    let usb_driver = bedrock_usb::v4::embassy::new::<ww::Desc, _, _>(
        r.usb.usb,
        Irqs,
        r.usb.pa12,
        r.usb.pa11,
        &ww::USB_STATE,
        HCLK_HZ,
    );
    // rev A's SBU pins to their safe state: V_SBU 3.3 V, shifter and pull-ups off, SBU and CC Hi-Z
    #[cfg(feature = "rev_a")]
    let swd_host = swd::SwdHost::new(b.swd);
    // no CMSIS-DAP task to own it: dropping it would hand the pins back to their reset state
    #[cfg(all(feature = "rev_a", not(swd_host)))]
    core::mem::forget(swd_host);
    // device.settings and the label (API-19): their boot values are applied by ww::start
    let settings = settings::open(r.settings.flash).await;
    #[cfg(feature = "header-uart")]
    uart::init(spawner, r.uart);
    // IO7 / IO8 stay in their reset state (analog)
    #[cfg(not(feature = "header-uart"))]
    let _ = r.uart;
    // idle, every SBU pin Hi-Z, until a host configures `uart[0]`; rev B's SBU path is not built yet (FW-97)
    #[cfg(feature = "rev_a")]
    sbu_uart::spawn(spawner, b.plug_uart);
    i2c::spawn(spawner, r.i2c);
    // off until a host sets `plug.pd.source`
    pd::start(r.pd);
    #[cfg(swd_host)]
    ww::start(spawner, usb_driver, swd_host, last_reset, settings).await;
    #[cfg(not(swd_host))]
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
    // Saved for the next boot (src/last_reset.rs, served as device.last_reset), then reset instead of looping
    // (FW-13). With `probe-rs run` the debugger stops at the fault before this handler runs.
    unsafe { bedrock_crash::capture_fault(ef, exc_return, last_reset::uptime_ms()) };
    cnt::bkp_cnt!(hard_faults: u32, error);
    error!(
        "HardFault pc={=u32:#010x} lr={=u32:#010x} xpsr={=u32:#010x} r0={=u32:#x} r1={=u32:#x} r2={=u32:#x} r3={=u32:#x} r12={=u32:#x}",
        ef.pc(),
        ef.lr(),
        ef.xpsr(),
        ef.r0(),
        ef.r1(),
        ef.r2(),
        ef.r3(),
        ef.r12()
    );
    bedrock_crash::reset()
}
