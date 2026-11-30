//! LED task: owns the RGB LED and shows the rating of the value on the screen
//! (green = good, yellow = borderline, red = bad, blue = not rated, off = no value).
//!
//! This is the LED part of `src/bin/display.rs`, moved into its own task. Which color goes
//! with which rating is decided in the `ese-ui` crate (`ui/src/rating.rs`).

use embassy_rp::pwm::{self, Pwm};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Receiver};
use ese_ui::rating::Rating;

/// Receives a `Rating` from the RATINGS queue and sets the LED color.
// The LED uses PWM so that colors can be dimmed: GPIO 21 = slice 2 channel B (red),
// GPIO 22 = slice 3 channel A (green), GPIO 23 = slice 3 channel B (blue). main sets up the
// pins and passes the two PWM slices in.
#[embassy_executor::task]
pub async fn task(
    mut red: Pwm<'static>,
    mut green_blue: Pwm<'static>,
    ratings: Receiver<'static, CriticalSectionRawMutex, Rating, 4>,
) {
    let mut red_config = config();
    let mut green_blue_config = config();
    loop {
        // Sleeps until the main logic sends a new rating.
        let rating = ratings.receive().await;
        // Brightness in percent = PWM compare value (top is 99).
        let (r, g, b) = rating.rgb_percent();
        // `.into()` converts the u8 into the type the field needs (u16), like a C cast
        // that the compiler checks can not lose data.
        red_config.compare_b = r.into();
        red.set_config(&red_config);
        green_blue_config.compare_a = g.into();
        green_blue_config.compare_b = b.into();
        green_blue.set_config(&green_blue_config);
    }
}

/// PWM setup for the LED, all channels off. main needs it too, to create the slices.
// top = 99: the compare value 0..=100 is the brightness in percent (100 = always on).
// Divider 255: 150 MHz / 255 / 100 = about 5.9 kHz, far too fast to see flicker.
// The LED is active LOW, so both channels are inverted: a higher compare means brighter.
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
