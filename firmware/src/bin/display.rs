//! Shows sensor values on the SSD1306 display, one screen at a time.
//!
//! - "Next" button: next screen         1 -> 2 -> ... -> 5 -> 1
//! - "Back" button: previous screen     1 -> 5 -> 4 -> ... -> 1
//!   In the normal orientation, LEFT (USER1, GPIO8) = back and RIGHT (USER2, GPIO9) = next.
//! - Hold a button: it keeps stepping, slowly at first and faster the longer you hold.
//! - Hold BOTH buttons for 1 s: rotate the screen 90° clockwise. Keep holding to rotate
//!   further (0° -> 90° -> 180° -> 270° -> 0°). The layout switches between landscape
//!   and portrait, and the buttons are re-mapped so "next" stays right / bottom.
//! - The current screen is redrawn every second, so the temperature stays fresh.
//! - The RGB LED rates the shown value: green = good, yellow = borderline, red = bad,
//!   blue = info, not rated (pressure, About), off = measurement error.
//! - LED strip (10 blue LEDs): LEDs 1-3 show the screen number in binary, dimmed (1 = 001
//!   ... 6 = 110); LED 4 is a dark gap; LEDs 5-10 show the shown value as a level bar
//!   (more LEDs = higher value), filling from the viewer's left/bottom.
//!
//! This file only does the HARDWARE parts (pins, I2C, drawing, waiting).
//! The decisions (which screen is next, what a button means, timing values, number
//! formatting) live in the `ese-ui` crate in `ui/` (repo root), where they are unit-tested.
//! Design and architecture: `firmware/docs/display-ui.md`.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_futures::select::{Either, Either3, select, select3};
use embassy_rp::gpio::{self, Input, Level, Output, Pull};
use embassy_rp::peripherals::{I2C0, I2C1, PIN_8, PIN_9};
use embassy_rp::pwm::{self, Pwm};
use embassy_rp::{bind_interrupts, i2c};
use embassy_time::{Instant, Timer};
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
use ssd1306::{
    I2CDisplayInterface, Ssd1306, mode::DisplayConfig as _, rotation::DisplayRotation,
    size::DisplaySize128x64,
};

// Brings the `write!` formatting into scope for heapless::String (C: snprintf).
use core::fmt::Write;

use defmt::info;
use defmt_rtt as _;
use panic_probe as _;

use ese_2026_firmware::bme690;
use ese_ui::air_quality::{self, AirQualityIndex};
use ese_ui::bar;
use ese_ui::buttons::{
    self, Action, BOTH_WINDOW_MS, DEBOUNCE_MS, REFRESH_MS, ROTATE_HOLD_MS, repeat_delay_ms,
};
use ese_ui::format::write_fixed;
use ese_ui::orientation::Orientation;
use ese_ui::rating::{self, Rating};
use ese_ui::screen::Screen;

// Connect hardware interrupts to Embassy's drivers (C: the IRQHandler functions).
// IO_IRQ_BANK0 = the GPIO interrupt, needed so the buttons can wake us up on a press.
bind_interrupts!(struct Irqs {
    I2C1_IRQ => i2c::InterruptHandler<I2C1>;
    I2C0_IRQ => i2c::InterruptHandler<I2C0>;
    IO_IRQ_BANK0 => gpio::InterruptHandler<PIN_8>, gpio::InterruptHandler<PIN_9>;
});

/// Translate our hardware-independent orientation into the display driver's type.
/// Implements: FR-5
fn to_display_rotation(o: Orientation) -> DisplayRotation {
    match o {
        Orientation::Deg0 => DisplayRotation::Rotate0,
        Orientation::Deg90 => DisplayRotation::Rotate90,
        Orientation::Deg180 => DisplayRotation::Rotate180,
        Orientation::Deg270 => DisplayRotation::Rotate270,
    }
}

#[embassy_executor::main(
    executor = "embassy_rp::executor::Executor",
    entry = "cortex_m_rt::entry"
)]
async fn main(_spawner: Spawner) {
    let p = embassy_rp::init(Default::default());

    // ---------- Display on I2C1 (pins 26/27) ----------
    info!("set up display i2c");
    let i2c = i2c::I2c::new(p.I2C1, p.PIN_27, p.PIN_26, Irqs, i2c::Config::default());
    let interface = I2CDisplayInterface::new(i2c);
    let mut display = Ssd1306::new(interface, DisplaySize128x64, DisplayRotation::Rotate0)
        .into_buffered_graphics_mode();
    display.init().unwrap();

    // Two text styles: small for title/unit/page number, big bold for the value.
    let small_style = MonoTextStyle::new(&FONT_6X10, BinaryColor::On);
    let big_style = MonoTextStyle::new(&FONT_9X18_BOLD, BinaryColor::On);

    let border_stroke = PrimitiveStyleBuilder::new()
        .stroke_color(BinaryColor::On)
        .stroke_width(3)
        .stroke_alignment(StrokeAlignment::Inside)
        .build();

    // ---------- Gas sensor on I2C0 (pins 4/5) ----------
    info!("set up sensor i2c");
    let i2c_gas = i2c::I2c::new(p.I2C0, p.PIN_5, p.PIN_4, Irqs, i2c::Config::default());
    let mut bme = bme690::BME690::new(i2c_gas);
    bme.init().await.unwrap();

    // ---------- Buttons ----------
    // Pressed = LOW, so enable the internal pull-up (C: gpio_pull_up(8)).
    // `new_async` = interrupt-driven input, so we can `.await` a press instead of polling.
    let mut btn_left = Input::new_async(p.PIN_8, Irqs, Pull::Up);
    let mut btn_right = Input::new_async(p.PIN_9, Irqs, Pull::Up);

    // ---------- RGB LED (GPIO21/22/23) via PWM, so colors can be dimmed ----------
    // PWM slices: GPIO21 = slice 2 channel B, GPIO22 = slice 3 A, GPIO23 = slice 3 B.
    // Slice 2 channel A is GPIO20 = strip LED 1, so slice 2 drives BOTH (see LED strip).
    // top = 99 -> compare 0..=100 is the brightness in percent (100 = top + 1 = always on).
    // Divider 255 -> 150 MHz / 255 / 100 ≈ 5.9 kHz, far too fast to see flicker.
    // Active LOW: invert both channels so a higher compare means brighter.
    // Note: the red LED never turns off entirely (series resistor a bit too small).
    let mut led_cfg = pwm::Config::default();
    led_cfg.top = 99;
    led_cfg.divider_x16 = 255 * 16;
    led_cfg.invert_a = true;
    led_cfg.invert_b = true;
    led_cfg.compare_a = 0;
    led_cfg.compare_b = 0;
    // `red_cfg` / `led_red`: slice 2, channel B = red, channel A = strip LED 1 (GPIO20)
    let mut red_cfg = led_cfg.clone();
    let mut green_blue_cfg = led_cfg.clone();
    let mut led_red = Pwm::new_output_ab(p.PWM_SLICE2, p.PIN_20, p.PIN_21, red_cfg.clone());
    let mut led_green_blue =
        Pwm::new_output_ab(p.PWM_SLICE3, p.PIN_22, p.PIN_23, green_blue_cfg.clone());

    // ---------- LED strip: 10 blue LEDs, GPIO20 (left) .. GPIO11 (right) ----------
    // LEDs 1-3 (binary screen number) are dimmed, so they use PWM:
    //   LED 1 = GPIO20 = slice 2 A (shared with red, see above)
    //   LED 2 = GPIO19 = slice 1 B, LED 3 = GPIO18 = slice 1 A
    let mut bits_cfg = led_cfg.clone();
    let mut led_bits = Pwm::new_output_ab(p.PWM_SLICE1, p.PIN_18, p.PIN_19, bits_cfg.clone());
    // LED 4 (gap, always off) and LEDs 5-10 (bar) are plain on/off outputs.
    // Active LOW: Level::High = off. Index 0 here = strip LED 4 (`bar::GAP_LED`).
    // C comparison: an array of pin handles, `gpio_t strip[7]`.
    let mut strip = [
        Output::new(p.PIN_17, Level::High),
        Output::new(p.PIN_16, Level::High),
        Output::new(p.PIN_15, Level::High),
        Output::new(p.PIN_14, Level::High),
        Output::new(p.PIN_13, Level::High),
        Output::new(p.PIN_12, Level::High),
        Output::new(p.PIN_11, Level::High),
    ];

    // ---------- UI state ----------
    let mut screen = Screen::Temperature;
    let mut orientation = Orientation::Deg0;
    // How many steps the currently held button has already done (0 = fresh press).
    let mut repeat_count: u32 = 0;
    // Relative air quality from the gas values (FR-11)
    let mut air_quality_index = AirQualityIndex::new();

    loop {
        // ===== 1. Get the value for the current screen =====
        // Implements: FR-1, FR-8 (fresh reading on every redraw)
        // One forced-mode measurement gives all values at once (temperature, pressure,
        // humidity, and gas because we switch the heater on). Takes ~150 ms.
        let measurement = bme.measure(Some(bme690::Heater::DEFAULT)).await;
        // Implements: FR-11
        let air_quality = air_quality_index.update(
            measurement.as_ref().ok().and_then(|m| m.gas_resistance_ohm),
            Instant::now().as_millis(),
        );

        // Fixed-size string on the stack, no heap (C: char number[16];).
        let mut number: heapless::String<16> = heapless::String::new();
        // Copy the fields the UI logic needs; `None` if the measurement failed.
        // `.as_ref().ok()` = Result -> Option, keeping only the Ok value.
        let values = measurement.as_ref().ok().map(|m| rating::Values {
            temperature_centi_celsius: m.temperature_centi_celsius,
            humidity_milli_percent: m.humidity_milli_percent,
            pressure_pa: m.pressure_pa,
            gas_resistance_ohm: m.gas_resistance_ohm,
            air_quality,
        });
        let rating = match &values {
            Some(v) => rating::rate(screen, v),
            None => Rating::Off,
        };
        match measurement {
            Ok(m) => {
                // write_fixed(out, value, digits hidden in value, digits to show)
                match screen {
                    // 2345 = 23.45 degC
                    Screen::Temperature => {
                        write_fixed(&mut number, m.temperature_centi_celsius.into(), 2, 2)
                    }
                    // 54_575 = 54.575 % -> "54.6"
                    Screen::Humidity => {
                        write_fixed(&mut number, m.humidity_milli_percent.into(), 3, 1)
                    }
                    // 99_693 Pa = 996.93 hPa -> "996.9"
                    Screen::Pressure => write_fixed(&mut number, m.pressure_pa.into(), 2, 1),
                    // Ohm -> whole kOhm (fits portrait); `None` = heater not stable yet
                    Screen::Gas => match m.gas_resistance_ohm {
                        Some(ohm) => write_fixed(&mut number, ohm.into(), 3, 0),
                        None => number.push_str("--").map_err(|_| core::fmt::Error),
                    },
                    // Implements: FR-11
                    Screen::AirQuality => air_quality::write_text(&mut number, air_quality),
                    Screen::About => number.push_str("Rust!").map_err(|_| core::fmt::Error),
                }
                .unwrap();
            }
            Err(e) => {
                // I2C problem or timeout: show it instead of crashing
                defmt::warn!("measurement failed: {}", e);
                number.push_str("error").unwrap();
            }
        }

        // Page indicator like "1/5"
        let mut page: heapless::String<8> = heapless::String::new();
        write!(&mut page, "{}/{}", screen.number(), Screen::COUNT).unwrap();

        // ===== 2. Draw it =====
        // Implements: FR-6 (layout depends on orientation)
        // Wipe the RAM framebuffer, otherwise the old screen stays underneath.
        display.clear_buffer();

        // The size depends on the rotation: 128x64 (landscape) or 64x128 (portrait).
        // `as i32` = type cast (C: (int32_t)x), because Point uses signed coordinates.
        let size = display.bounding_box().size;
        let cx = size.width as i32 / 2; // horizontal center
        let h = size.height as i32;

        display
            .bounding_box()
            .into_styled(border_stroke)
            .draw(&mut display)
            .unwrap();

        // Small helper closure so each text line is one short call. It uses `display`
        // from the surrounding code (C: a helper that gets the display pointer passed in).
        let mut draw_text = |text: &str, y: i32, style| {
            Text::with_alignment(text, Point::new(cx, y), style, Alignment::Center)
                .draw(&mut display)
                .unwrap();
        };

        // y values are text baselines (bottom of the letters).
        if orientation.is_portrait() {
            // ----- Portrait 64 x 128: short title, number, unit on its own line -----
            draw_text(screen.title_short(), 20, small_style);
            draw_text(&number, 60, big_style);
            draw_text(screen.unit(), 78, small_style);
            draw_text(&page, h - 8, small_style);
        } else {
            // ----- Landscape 128 x 64: number and unit on one line, e.g. "23.45 C" -----
            let mut value: heapless::String<24> = heapless::String::new();
            write!(&mut value, "{} {}", number, screen.unit()).unwrap();

            draw_text(screen.title_long(), 16, small_style);
            draw_text(&value, 40, big_style);
            draw_text(&page, 57, small_style);
        }

        // Send the framebuffer to the screen.
        display.flush().unwrap();

        // ===== 2b. RGB LED shows how good the shown value is =====
        // Implements: FR-10
        // Brightness in percent = PWM compare value (top is 99).
        let (r, g, b) = rating.rgb_percent();
        red_cfg.compare_b = r.into();
        led_red.set_config(&red_cfg);
        green_blue_cfg.compare_a = g.into();
        green_blue_cfg.compare_b = b.into();
        led_green_blue.set_config(&green_blue_cfg);

        // ===== 2c. LED strip: dimmed binary screen number, gap, level bar =====
        // Implements: FR-12, FR-13
        let lit = bar::level_for(screen, values.as_ref());
        let leds = bar::pattern(screen, lit, orientation);

        // LEDs 1-3 via PWM: lit = dimmed brightness, off = 0 % (compare is in percent)
        let dim: u16 = bar::SCREEN_LED_BRIGHTNESS_PERCENT.into();
        let duty = |on: bool| if on { dim } else { 0 };
        red_cfg.compare_a = duty(leds[0]); // LED 1 = GPIO20 (slice 2 A; B is the red LED)
        led_red.set_config(&red_cfg);
        bits_cfg.compare_b = duty(leds[1]); // LED 2 = GPIO19 (slice 1 B)
        bits_cfg.compare_a = duty(leds[2]); // LED 3 = GPIO18 (slice 1 A)
        led_bits.set_config(&bits_cfg);

        // LEDs 4-10 (gap + bar) as plain outputs. `&leds[bar::GAP_LED..]` = the last 7.
        // `zip` walks two lists side by side (C: for (i = 0; i < 7; i++) with strip[i], on[i])
        for (led, &on) in strip.iter_mut().zip(&leds[bar::GAP_LED..]) {
            // Active LOW: Low = LED on
            led.set_level(if on { Level::Low } else { Level::High });
        }

        // ===== 3. Wait until a button is DOWN, or the refresh time passes =====
        // Implements: FR-8, NFR-2 (CPU sleeps until an interrupt or timer)
        // `wait_for_low` (level) instead of `wait_for_falling_edge`: if the button is
        // STILL held from before, it returns immediately -> that gives us hold-to-repeat.
        // C equivalent: sleep until a GPIO or timer interrupt, then read the pin levels.
        let pressed = match select3(
            btn_left.wait_for_low(),
            btn_right.wait_for_low(),
            Timer::after_millis(REFRESH_MS),
        )
        .await
        {
            Either3::Third(_) => false, // timeout: just redraw (fresh temperature)
            _ => true,
        };
        if !pressed {
            continue; // C: continue; -> back to the top of the loop
        }

        // ===== 4. Decide what the press means =====
        // Implements: FR-9 (one vs. both, debouncing)
        // On a fresh press, give a second finger time to land; while repeating, just debounce.
        let settle = if repeat_count == 0 {
            BOTH_WINDOW_MS
        } else {
            DEBOUNCE_MS
        };
        Timer::after_millis(settle).await;
        let action = buttons::decode(btn_left.is_low(), btn_right.is_low(), orientation);

        match action {
            Action::Both => {
                // ----- Both held: rotate after ROTATE_HOLD_MS -----
                // Implements: FR-5, FR-9
                repeat_count = 0;
                match select3(
                    btn_left.wait_for_high(),
                    btn_right.wait_for_high(),
                    Timer::after_millis(ROTATE_HOLD_MS),
                )
                .await
                {
                    Either3::Third(_) => {
                        // Held long enough: rotate 90°. If still held, the next loop
                        // comes back here and rotates again after another ROTATE_HOLD_MS.
                        orientation = orientation.rotate_cw();
                        display
                            .set_rotation(to_display_rotation(orientation))
                            .unwrap();
                        info!("BOTH held -> rotation {} deg", orientation.degrees());
                    }
                    _ => {
                        // One finger lifted early: no rotation. Wait until BOTH are up,
                        // so the last finger isn't counted as a normal press.
                        btn_left.wait_for_high().await;
                        btn_right.wait_for_high().await;
                        Timer::after_millis(DEBOUNCE_MS).await;
                    }
                }
            }
            Action::Next | Action::Back => {
                // ----- One button: step and handle hold-to-repeat -----
                // Implements: FR-2, FR-3, FR-4
                if action == Action::Next {
                    screen = screen.next();
                    info!("NEXT -> screen {}", screen.number());
                } else {
                    screen = screen.prev();
                    info!("BACK -> screen {}", screen.number());
                }

                let delay = repeat_delay_ms(repeat_count);
                // saturating_add = +1 but stops at the max value instead of overflowing
                repeat_count = repeat_count.saturating_add(1);

                // Wait until released OR the repeat delay passes. Whichever physical
                // button is down is the one we watch (C: button_t *btn = ...).
                let btn = if btn_left.is_low() {
                    &mut btn_left
                } else {
                    &mut btn_right
                };
                if let Either::First(_) =
                    select(btn.wait_for_high(), Timer::after_millis(delay)).await
                {
                    // Released: let the release bounce settle, start fresh next time.
                    Timer::after_millis(DEBOUNCE_MS).await;
                    repeat_count = 0;
                }
                // Otherwise still held: the loop redraws, `wait_for_low` returns at once,
                // and we step again.
            }
            Action::None => {
                // Was just a short glitch/bounce, nothing is pressed anymore.
                repeat_count = 0;
            }
        }
    }
}
