//! Display output: draws a `Screen` on the SSD1306 in the given orientation.
//!
//! This task is the only code that touches the display. The other modules only say what to
//! show, so the drawing code can change without touching them.

use embassy_rp::{i2c::I2c, mode::Async};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Receiver};
// `as _` imports a trait (a set of functions a type provides, like a table of function
// pointers) only so its functions can be called, here `.draw()` and `.bounding_box()`.
use embedded_graphics::{
    Drawable as _,
    geometry::Dimensions as _,
    mono_font::{MonoTextStyle, ascii::FONT_10X20},
    pixelcolor::BinaryColor,
    text::{Alignment, Baseline, Text, TextStyleBuilder},
};
use ssd1306::{I2CDisplayInterface, Ssd1306Async, prelude::*};

use crate::orientation::Orientation;

/// What the display shows: the message from the main logic to the display task.
// `&'static str` is a pointer to a text that lives for the whole program, like a
// `const char *` to a string literal.
pub struct Screen {
    pub text: &'static str,
    pub orientation: Orientation,
}

#[embassy_executor::task]
pub async fn task(
    i2c: I2c<'static, Async>,
    screens: Receiver<'static, CriticalSectionRawMutex, Screen, 4>,
) {
    // Buffered mode: we draw into a frame buffer in RAM and send it in one go with flush(),
    // so the display never shows a half-drawn picture.
    let mut display = Ssd1306Async::new(
        I2CDisplayInterface::new(i2c),
        DisplaySize128x64,
        DisplayRotation::Rotate0,
    )
    .into_buffered_graphics_mode();
    display.init().await.unwrap();
    // 10x20 pixel font: big enough to read from a distance, "Hello ESE" still fits in 128 px.
    let font = MonoTextStyle::new(&FONT_10X20, BinaryColor::On);
    // Center the text both ways around one point.
    let centered = TextStyleBuilder::new()
        .alignment(Alignment::Center)
        .baseline(Baseline::Middle)
        .build();
    loop {
        // Sleeps until the main logic sends something to show.
        let screen = screens.receive().await;
        // The display controller rotates the picture itself, so the drawing code below is
        // the same for both orientations.
        let rotation = match screen.orientation {
            Orientation::Normal => DisplayRotation::Rotate0,
            Orientation::UpsideDown => DisplayRotation::Rotate180,
        };
        display.set_rotation(rotation).await.unwrap();
        display.clear_buffer();
        Text::with_text_style(screen.text, display.bounding_box().center(), font, centered)
            .draw(&mut display)
            .unwrap();
        display.flush().await.unwrap();
    }
}
