//! Rev A's LEDs, red on PF0 (TIM14_CH1) and green on PF1 (TIM15_CH1N), with the release's `bedrock_led` animations and
//! the same calls as its `src/led.rs`. Only the pins and timers are this module's.

use bedrock_led::{Channel, Indication, Pwm, SharedTime};
pub use bedrock_led::{DEFAULT_PEAK, Mode};
use embassy_stm32::gpio::OutputType;
use embassy_stm32::peripherals::TIM15;
use embassy_stm32::time::{Hertz, khz};
use embassy_stm32::timer;
use embassy_stm32::timer::complementary_pwm::{ComplementaryPwm, ComplementaryPwmPin};
use embassy_stm32::timer::low_level::CountingMode;
use embassy_stm32::timer::simple_pwm::{PwmPin, SimplePwm};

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
    let mut red = SimplePwm::new(
        r.red_tim,
        Some(PwmPin::new(r.red, OutputType::PushPull)),
        None,
        None,
        None,
        PWM_FREQ,
        CountingMode::EdgeAlignedUp,
    );
    let mut red = red.ch1();
    red.set_duty_cycle_fully_off();
    red.enable();
    let mut power = Pwm::new(red);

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
            power.set_level(leds.level(Led::Power as usize));
            status.set_level(leds.level(Led::Status as usize));
        },
    )
    .await
}
