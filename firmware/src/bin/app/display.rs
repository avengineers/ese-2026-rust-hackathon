//! Display task: owns the SSD1306 and draws each `View` from the main logic.
//!
//! This is the drawing part of `src/bin/display.rs` (layouts in `docs/display-ui.md`,
//! section 5.4), moved into its own task. It only draws: it decides nothing.

use core::fmt::Write as _;

use defmt::{Debug2Format, warn};
use embassy_rp::{i2c::I2c, mode::Async};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Receiver};
// `as _` imports a trait (a set of functions a type provides, like a table of function
// pointers) only so its functions can be called, here `.draw()`, `.bounding_box()` and
// `write!` into a string.
use embedded_graphics::{
    Drawable as _,
    geometry::{Dimensions as _, Point},
    mono_font::{
        MonoTextStyle,
        ascii::{FONT_6X10, FONT_9X18_BOLD},
    },
    pixelcolor::BinaryColor,
    primitives::{Primitive as _, PrimitiveStyleBuilder, StrokeAlignment},
    text::{Alignment, Text},
};
use ese_ui::{
    air_quality::{self, AirQuality},
    format::write_fixed,
    orientation::Orientation,
    screen::Screen,
};
use ssd1306::{I2CDisplayInterface, Ssd1306Async, prelude::*};

use ese_2026_firmware::bme690::Measurement;

/// Everything the display needs for one picture: the message from the main logic to the
/// display task. `measurement` is None before the first one and after a failed one.
#[derive(Clone, Copy)]
pub struct View {
    pub screen: Screen,
    pub orientation: Orientation,
    pub measurement: Option<Measurement>,
    pub air_quality: AirQuality,
}

/// Receives a `View` from the VIEWS queue and draws it.
#[embassy_executor::task]
pub async fn task(
    i2c: I2c<'static, Async>,
    views: Receiver<'static, CriticalSectionRawMutex, View, 4>,
) {
    // Buffered mode: we draw into a frame buffer in RAM and send it in one go with flush(),
    // so the display never shows a half-drawn picture.
    let mut display = Ssd1306Async::new(
        I2CDisplayInterface::new(i2c),
        DisplaySize128x64,
        DisplayRotation::Rotate0,
    )
    .into_buffered_graphics_mode();
    // Small font for title, unit and page number, big bold font for the value.
    let small = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);
    let big = MonoTextStyle::new(&FONT_9X18_BOLD, BinaryColor::On);
    let border = PrimitiveStyleBuilder::new()
        .stroke_color(BinaryColor::On)
        .stroke_width(3)
        .stroke_alignment(StrokeAlignment::Inside)
        .build();
    // true = the display must be set up (init) before the next picture.
    let mut needs_init = true;
    loop {
        // Sleeps until the main logic sends something to show.
        let view = views.receive().await;

        // Set the display up at the start, and again after an I2C error. Why: a display that
        // was unplugged and plugged in again has lost its settings (it is off). Doing it for
        // every picture would also work, but init() switches the display off for a moment,
        // and that is a visible blink.
        // set_rotation() first, because init() sends the stored rotation. The display
        // controller turns the picture itself; for 90 and 270 degrees it also swaps width and
        // height, so the layout below reads the size from the display.
        let mut setup = display.set_rotation(rotation(view.orientation)).await;
        if setup.is_ok() && needs_init {
            setup = display.init().await;
        }
        // A missing display must not stop the app: log it and try again with the next picture.
        if let Err(error) = setup {
            warn!("display not reachable: {}", Debug2Format(&error));
            needs_init = true;
            continue;
        }
        needs_init = false;

        // The value as text. `heapless::String<16>` is a fixed-size string on the stack,
        // no heap (C: char number[16]).
        let mut number: heapless::String<16> = heapless::String::new();
        match view.measurement {
            // write_fixed(out, value, digits hidden in the value, digits to show)
            Some(m) => match view.screen {
                // 2345 = 23.45 degC
                Screen::Temperature => {
                    write_fixed(&mut number, m.temperature_centi_celsius.into(), 2, 2)
                }
                // 54_575 = 54.575 % -> "54.6"
                Screen::Humidity => write_fixed(&mut number, m.humidity_milli_percent.into(), 3, 1),
                // 99_693 Pa = 996.93 hPa -> "996.9"
                Screen::Pressure => write_fixed(&mut number, m.pressure_pa.into(), 2, 1),
                // Ohm -> whole kOhm; None = gas heater not stable yet
                Screen::Gas => match m.gas_resistance_ohm {
                    Some(ohm) => write_fixed(&mut number, ohm.into(), 3, 0),
                    None => number.push_str("--").map_err(|_| core::fmt::Error),
                },
                // Implements: FR-11
                Screen::AirQuality => air_quality::write_text(&mut number, view.air_quality),
                Screen::About => number.push_str("Rust!").map_err(|_| core::fmt::Error),
            }
            .unwrap(),
            None => number.push_str("--").unwrap(),
        }
        // Page indicator like "1/5"
        let mut page: heapless::String<8> = heapless::String::new();
        write!(&mut page, "{}/{}", view.screen.number(), Screen::COUNT).unwrap();

        // Wipe the frame buffer, otherwise the old picture stays underneath.
        display.clear_buffer();
        // 128 x 64 (landscape) or 64 x 128 (portrait). `as i32` is a cast, like (int32_t)x.
        let size = display.bounding_box().size;
        let center_x = size.width as i32 / 2;
        let height = size.height as i32;
        display
            .bounding_box()
            .into_styled(border)
            .draw(&mut display)
            .unwrap();
        // A closure is a small local function that can use the variables around it, here
        // `display` and `center_x` (C: a helper function that gets them passed in).
        // y values are text baselines (bottom of the letters).
        let mut draw_text = |text: &str, y: i32, style| {
            Text::with_alignment(text, Point::new(center_x, y), style, Alignment::Center)
                .draw(&mut display)
                .unwrap();
        };
        // No "%" on the air-quality screen during the warm-up. Implements: FR-11
        let unit = match view.screen {
            Screen::AirQuality => air_quality::unit(view.air_quality),
            _ => view.screen.unit(),
        };
        if view.orientation.is_portrait() {
            // Portrait 64 x 128: short title, number, unit on its own line.
            // The big font fits 6 characters; longer text ("warm-up") uses the small one.
            let value_style = if number.len() > 6 { small } else { big };
            draw_text(view.screen.title_short(), 20, small);
            draw_text(&number, 60, value_style);
            draw_text(unit, 78, small);
            draw_text(&page, height - 8, small);
        } else {
            // Landscape 128 x 64: number and unit on one line, e.g. "23.45 C"
            let mut value: heapless::String<24> = heapless::String::new();
            if unit.is_empty() {
                write!(&mut value, "{}", number).unwrap();
            } else {
                write!(&mut value, "{} {}", number, unit).unwrap();
            }
            draw_text(view.screen.title_long(), 16, small);
            draw_text(&value, 40, big);
            draw_text(&page, 57, small);
        }
        // Send the frame buffer to the display over I2C.
        if let Err(error) = display.flush().await {
            warn!("display not reachable: {}", Debug2Format(&error));
            needs_init = true;
        }
    }
}

/// Translate the UI orientation into the display driver's type.
fn rotation(orientation: Orientation) -> DisplayRotation {
    match orientation {
        Orientation::Deg0 => DisplayRotation::Rotate0,
        Orientation::Deg90 => DisplayRotation::Rotate90,
        Orientation::Deg180 => DisplayRotation::Rotate180,
        Orientation::Deg270 => DisplayRotation::Rotate270,
    }
}
