//! LED task: owns the RGB LED and the 10-LED strip.
//!
//! - RGB LED: rating of the value on the screen (green = good, yellow = borderline,
//!   red = bad, blue = not rated, off = no value).
//! - LED strip: screen number in binary on LEDs 1-3 (dimmed), LED 4 dark as a gap, and a
//!   level bar of the shown value on LEDs 5-10.
//!
//! This is the LED part of `src/bin/display.rs`, moved into its own task. What to show is
//! decided in the `ese-ui` crate (`ui/src/rating.rs` and `ui/src/bar.rs`); this task only
//! puts it on the pins.
//!
//! Both have to be in ONE task: strip LED 1 (GPIO 20) and the red LED (GPIO 21) are the two
//! channels of the same PWM slice 2, and only one owner can have a slice.

use embassy_rp::gpio::{Level, Output};
use embassy_rp::pwm::{self, Pwm};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Receiver};
use ese_ui::bar;
use ese_ui::rating::Rating;

/// What the LEDs should show, sent by main after every change.
/// `Copy`: it is small, so it is copied into the queue like a C struct.
#[derive(Clone, Copy)]
pub struct Leds {
    /// Color of the RGB LED
    pub rating: Rating,
    /// Strip LEDs from left (GPIO 20) to right (GPIO 11), from `bar::pattern`
    pub strip: [bool; bar::LED_COUNT],
}

/// Receives `Leds` from the LEDS queue and sets all LEDs.
// PWM slices (main sets up the pins and passes them in):
//   slice 1: A = GPIO 18 (strip LED 3), B = GPIO 19 (strip LED 2)
//   slice 2: A = GPIO 20 (strip LED 1), B = GPIO 21 (RGB red)
//   slice 3: A = GPIO 22 (RGB green),   B = GPIO 23 (RGB blue)
// `strip_rest` = strip LEDs 4-10 (GPIO 17 .. GPIO 11), plain on/off outputs.
#[embassy_executor::task]
pub async fn task(
    mut strip_bits: Pwm<'static>,
    mut red_and_strip_1: Pwm<'static>,
    mut green_blue: Pwm<'static>,
    mut strip_rest: [Output<'static>; bar::LED_COUNT - 3],
    leds: Receiver<'static, CriticalSectionRawMutex, Leds, 4>,
) {
    let mut strip_bits_config = config();
    let mut red_config = config();
    let mut green_blue_config = config();
    // Binary LEDs are dimmed: lit = this many percent, off = 0 %.
    let dim: u16 = bar::SCREEN_LED_BRIGHTNESS_PERCENT.into();
    let duty = |on: bool| if on { dim } else { 0 };

    loop {
        // Sleeps until the main logic sends a new state.
        let Leds { rating, strip } = leds.receive().await;

        // ----- RGB LED -----
        // Brightness in percent = PWM compare value (top is 99).
        let (r, g, b) = rating.rgb_percent();
        // `.into()` converts the u8 into the type the field needs (u16), like a C cast
        // that the compiler checks can not lose data.
        red_config.compare_b = r.into();
        green_blue_config.compare_a = g.into();
        green_blue_config.compare_b = b.into();
        green_blue.set_config(&green_blue_config);

        // ----- Strip LEDs 1-3: binary screen number, dimmed via PWM -----
        red_config.compare_a = duty(strip[0]); // LED 1 = GPIO 20, same slice as red
        red_and_strip_1.set_config(&red_config);
        strip_bits_config.compare_b = duty(strip[1]); // LED 2 = GPIO 19
        strip_bits_config.compare_a = duty(strip[2]); // LED 3 = GPIO 18
        strip_bits.set_config(&strip_bits_config);

        // ----- Strip LEDs 4-10: gap + level bar, plain on/off -----
        // `zip` walks two lists side by side (C: for (i = 0; i < 7; i++) with pin[i], on[i])
        for (pin, &on) in strip_rest.iter_mut().zip(&strip[bar::GAP_LED..]) {
            // Active LOW: Low = LED on
            pin.set_level(if on { Level::Low } else { Level::High });
        }
    }
}

/// PWM setup for the LEDs, all channels off. main needs it too, to create the slices.
// top = 99: the compare value 0..=100 is the brightness in percent (100 = always on).
// Divider 255: 150 MHz / 255 / 100 = about 5.9 kHz, far too fast to see flicker.
// The LEDs are active LOW, so both channels are inverted: a higher compare means brighter.
pub fn config() -> pwm::Config {
    let mut config = pwm::Config::default();
    config.top = 99;
    config.divider_x16 = 255 * 16;
    config.invert_a = true;
    config.invert_b = true;
    config.compare_a = 0;
    config.compare_b = 0;
    config
}
