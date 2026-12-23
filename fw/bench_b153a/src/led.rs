//! Rev A's LEDs, green on PF1 (TIM15_CH1N) and red on PF0, with the release's `bedrock_led` animations and the same
//! calls as its `src/led.rs`. Only the pins and timers are this module's. The red one is on or off without a fade: its
//! only timer is TIM14, which the release's trim needs (`src/clock.rs`).

use bedrock_led::{Channel, Indication, SharedTime};
pub use bedrock_led::{DEFAULT_PEAK, Mode};
use embassy_stm32::gpio::{Level, Output, OutputType, Speed};
use embassy_stm32::peripherals::TIM15;
use embassy_stm32::time::{Hertz, khz};
use embassy_stm32::timer;
use embassy_stm32::timer::complementary_pwm::{ComplementaryPwm, ComplementaryPwmPin};
use embassy_stm32::timer::low_level::CountingMode;

use crate::board::LedResources;

const PWM_FREQ: Hertz = khz(1);

#[derive(Clone, Copy, PartialEq, Eq, defmt::Format)]
pub enum Led {
    /// LED_RED
    Power = 0,
    /// LED_GREEN
    Status = 1,
}

static LEDS: Indication<2> = Indication::new();

pub fn set(led: Led, mode: Mode) {
    LEDS.set(led as usize, mode);
}

pub fn set_visible(led: Led, visible: bool) {
    LEDS.set_visible(led as usize, visible);
}

pub fn set_peak(peak: u8) {
    LEDS.set_peak(peak);
}

pub fn identify(ms: u32) {
    LEDS.identify(ms);
}

/// The green LED is on the complementary output, which is low while the channel is active: the duty is turned round.
struct Green {
    pwm: ComplementaryPwm<'static, TIM15>,
    max: u32,
}

impl Channel for Green {
    fn max_duty(&self) -> u32 {
        self.max
    }

    fn set_duty(&mut self, duty: u32) {
        self.pwm
            .set_duty(timer::Channel::Ch1, self.max.saturating_sub(duty));
    }
}

#[embassy_executor::task]
pub async fn led_task(r: LedResources) {
    let mut power = Output::new(r.red, Level::Low, Speed::Low);

    let mut green = ComplementaryPwm::new(
        r.green_tim,
        None,
        Some(ComplementaryPwmPin::new(r.green, OutputType::PushPull)),
        None,
        None,
        None,
        None,
        None,
        None,
        PWM_FREQ,
        CountingMode::EdgeAlignedUp,
    );
    let max = green.get_max_duty();
    green.set_duty(timer::Channel::Ch1, max);
    green.enable(timer::Channel::Ch1);
    let mut status = Green { pwm: green, max };

    LEDS.run_with(
        [Mode::Off; 2],
        || {
            crate::sync::SYNC.shared_now().map(|s| SharedTime {
                us: s.us,
                generation: s.generation,
            })
        },
        |leds| {
            power.set_level((leds.level(Led::Power as usize) > 0).into());
            status.set_level(leds.level(Led::Status as usize));
        },
    )
    .await
}
