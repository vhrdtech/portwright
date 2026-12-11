//! Animated LEDs, red (power) and green (status), on the pins of the board revision (src/board.rs): rev A PF0
//! (TIM14_CH1) and PF1 (TIM15_CH1N), rev B PD0 (TIM16_CH1) and PD1 (TIM17_CH1). Each runs its own animation ([`set`]), shown through one
//! global indication (API-9, `leds` in the API): which LEDs are [visible](set_visible), one [peak](set_peak)
//! brightness for both, and [`identify`], which blinks both for a while and then returns to the animations. The
//! animation, its math and the driver loop are embedded_bedrock's `bedrock_led` (DEV-12, host-tested there); this
//! module sets up the timers. While `crate::sync::SYNC` has shared time (host-steered, FW-44), breath and blink
//! align to it (`run_with`), so Portwright's LEDs breathe in phase with other boards on the same host; free-running
//! otherwise, as before.
//!
//! NOTE: The 64-bit multiply and divide routines have one caller left, embassy's calculate_psc_arr. That function runs once, when
//! the PWM drivers are created, to work out the timer settings from 1 kHz. Removing it would mean setting up the
//! timers directly through the register-level API instead of SimplePwm and ComplementaryPwm. bedrock_led keeps to
//! 32-bit math.

use bedrock_led::{Channel, Indication, Pwm, SharedTime};
pub use bedrock_led::{DEFAULT_PEAK, Mode};
use embassy_stm32::gpio::OutputType;
#[cfg(feature = "rev_a")]
use embassy_stm32::peripherals::TIM15;
use embassy_stm32::time::{Hertz, khz};
#[cfg(feature = "rev_a")]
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

/// Change the mode of one LED. Takes effect on the next animation tick; breath and blink restart from dark.
pub fn set(led: Led, mode: Mode) {
    LEDS.set(led as usize, mode);
}

/// Show or hide one LED (default shown); its animation keeps running hidden.
pub fn set_visible(led: Led, visible: bool) {
    LEDS.set_visible(led as usize, visible);
}

/// Peak brightness of both LEDs (default [`DEFAULT_PEAK`]), without restarting their animations.
pub fn set_peak(peak: u8) {
    LEDS.set_peak(peak);
}

/// Blink both LEDs at full brightness for `ms` (restarts a running identify, 0 ends it), then show the animations
/// again.
pub fn identify(ms: u32) {
    LEDS.identify(ms);
}

/// Rev A's TIM15_CH1N: the inverse of OC1REF, so the compare value is inverted (CCR1 = max means off). ComplementaryPwm has
/// no embedded-hal `SetDutyCycle`.
#[cfg(feature = "rev_a")]
struct StatusLed {
    pwm: ComplementaryPwm<'static, TIM15>,
    max: u32,
}

#[cfg(feature = "rev_a")]
impl Channel for StatusLed {
    fn max_duty(&self) -> u32 {
        self.max
    }

    fn set_duty(&mut self, duty: u32) {
        self.pwm
            .set_duty(embassy_stm32::timer::Channel::Ch1, self.max - duty);
    }
}

#[embassy_executor::task]
pub async fn led_task(r: LedResources) {
    let mut pwm0 = SimplePwm::new(
        r.red_tim,
        Some(PwmPin::new(r.red, OutputType::PushPull)),
        None,
        None,
        None,
        PWM_FREQ,
        CountingMode::EdgeAlignedUp,
    );
    let mut ch0 = pwm0.ch1();
    ch0.set_duty_cycle_fully_off();
    ch0.enable();
    let mut power = Pwm::new(ch0);

    #[cfg(feature = "rev_a")]
    let mut status = {
        let mut pwm1 = ComplementaryPwm::new(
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
        let max = pwm1.get_max_duty();
        pwm1.set_duty(embassy_stm32::timer::Channel::Ch1, max);
        pwm1.enable(embassy_stm32::timer::Channel::Ch1);
        StatusLed { pwm: pwm1, max }
    };
    // rev B: TIM17_CH1, active high like the red LED
    #[cfg(not(feature = "rev_a"))]
    let mut pwm1 = SimplePwm::new(
        r.green_tim,
        Some(PwmPin::new(r.green, OutputType::PushPull)),
        None,
        None,
        None,
        PWM_FREQ,
        CountingMode::EdgeAlignedUp,
    );
    #[cfg(not(feature = "rev_a"))]
    let mut status = {
        let mut ch1 = pwm1.ch1();
        ch1.set_duty_cycle_fully_off();
        ch1.enable();
        Pwm::new(ch1)
    };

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
