//! The 10 blue LEDs of the LED strip: screen number in binary, a gap, a 6-LED level bar.
//!
//! ```text
//!  LED:   1  2  3   4   5  6  7  8  9  10      (GPIO20 ... GPIO11, left to right)
//!        [0  0  1]  ·  [▮  ▮  ▮  ▯  ▯  ▯]
//!         └──┬──┘   │   └── level bar: how high the shown value is (6 LEDs = 100 %)
//!            │      └────── always off: gap so the two parts don't run together
//!            └───────────── screen number in binary, most significant bit first, DIMMED:
//!                           1 = 001, 2 = 010, 3 = 011, 4 = 100, 5 = 101, 6 = 110
//! ```
//!
//! So even without the display you can see which screen is active and roughly how high
//! its value is.
//!
//! The binary LEDs always stay at the left end of the strip (so the bit order never
//! changes). The bar fills from the viewer's left (landscape) or bottom (portrait).
//!
//! Implements: FR-12, FR-13

use crate::air_quality::AirQuality;
use crate::orientation::Orientation;
use crate::rating::Values;
use crate::screen::Screen;

/// Number of LEDs on the strip.
pub const LED_COUNT: usize = 10;
/// LEDs used for the screen number in binary (3 bits = numbers 1..=7).
pub const SCREEN_LEDS: usize = 3;
/// Strip index of the LED that is always off, between the binary code and the bar.
pub const GAP_LED: usize = SCREEN_LEDS;
/// First strip index of the level bar.
pub const BAR_START: usize = GAP_LED + 1;
/// Number of LEDs in the level bar.
pub const BAR_LEDS: usize = LED_COUNT - BAR_START;

/// Brightness of the binary screen LEDs in percent (100 = as bright as the bar).
/// Dimmed so the eye sees them as "labels" and the bar as the actual value.
/// The firmware drives these 3 LEDs with PWM to dim them.
pub const SCREEN_LED_BRIGHTNESS_PERCENT: u8 = 15;

/// Value ranges that map to 0..=6 bar LEDs, in the driver's fixed-point units.
/// Below the minimum = 0 LEDs, at or above the maximum = all 6.
///
/// Temperature 10–35 °C (in 1/100 °C)
pub const TEMP_RANGE: (i64, i64) = (1_000, 3_500);
/// Humidity 0–100 % (in 1/1000 %)
pub const HUM_RANGE: (i64, i64) = (0, 100_000);
/// Pressure 950–1050 hPa (in Pa): typical weather range at low altitude
pub const PRESSURE_RANGE: (i64, i64) = (95_000, 105_000);
/// Gas resistance 0–200 kOhm (in Ohm): more LEDs = higher resistance = cleaner air
pub const GAS_RANGE: (i64, i64) = (0, 200_000);
/// Air-quality index 0–100 % (100 % = cleanest air since power-on)
pub const AIR_QUALITY_RANGE: (i64, i64) = (0, 100);

/// How many bar LEDs to light for `value` in `range`: 0..=BAR_LEDS, rounded to the
/// nearest LED.
///
/// C comparison: `(value - min) * 6 / (max - min)` with clamping, done in 64 bit so it
/// can't overflow. `i64` everywhere so all sensor types fit without casts going wrong.
pub fn level(value: i64, range: (i64, i64)) -> usize {
    let (min, max) = range;
    if value <= min {
        return 0;
    }
    if value >= max {
        return BAR_LEDS;
    }
    let span = max - min;
    let n = BAR_LEDS as i64;
    // + span / 2 = round to nearest instead of always rounding down
    (((value - min) * n + span / 2) / span) as usize
}

/// Bar LEDs to light for the value on `screen`. `None` = measurement failed.
///
/// The About screen, a gas value without a stable heater and an air-quality index that is
/// still warming up show an empty bar.
/// Implements: FR-12
pub fn level_for(screen: Screen, values: Option<&Values>) -> usize {
    // `let ... else` = "if this pattern doesn't match, do the else block" (C: early return)
    let Some(v) = values else {
        return 0;
    };
    match screen {
        Screen::Temperature => level(v.temperature_centi_celsius.into(), TEMP_RANGE),
        Screen::Humidity => level(v.humidity_milli_percent.into(), HUM_RANGE),
        Screen::Pressure => level(v.pressure_pa.into(), PRESSURE_RANGE),
        Screen::Gas => match v.gas_resistance_ohm {
            Some(ohm) => level(ohm.into(), GAS_RANGE),
            None => 0,
        },
        Screen::AirQuality => match v.air_quality {
            AirQuality::Percent(p) => level(p.into(), AIR_QUALITY_RANGE),
            AirQuality::WarmingUp | AirQuality::Unknown => 0,
        },
        Screen::About => 0,
    }
}

/// The screen number (1-based) as 3 bits, most significant bit first: `3 -> [0, 1, 1]`.
///
/// C comparison: `(n >> 2) & 1, (n >> 1) & 1, n & 1`.
/// Implements: FR-13
pub fn screen_bits(number: usize) -> [bool; SCREEN_LEDS] {
    let mut bits = [false; SCREEN_LEDS];
    for (i, bit) in bits.iter_mut().enumerate() {
        // LED 0 = highest bit (2^2), LED 2 = lowest bit (2^0)
        let shift = SCREEN_LEDS - 1 - i;
        *bit = (number >> shift) & 1 == 1;
    }
    bits
}

/// Which LEDs are on: index 0 = leftmost LED (GPIO20), index 9 = rightmost (GPIO11).
///
/// - `screen`: shown in binary on the first 3 LEDs
/// - `lit`: bar LEDs to light (from [`level_for`]), capped at [`BAR_LEDS`]
///
/// In orientations where the strip is upside down for the viewer, the bar fills from
/// the other end of its 6 LEDs, so it always grows from the viewer's left / bottom.
/// The portrait choice assumes the same rotation direction as the button mapping
/// (see `Orientation::left_button_is_next`); if the bar grows from the top in portrait,
/// flip the Deg90 / Deg270 rows in `fills_from_right`.
/// Implements: FR-12, FR-13
pub fn pattern(screen: Screen, lit: usize, orientation: Orientation) -> [bool; LED_COUNT] {
    let lit = lit.min(BAR_LEDS); // never more than we have
    let mut on = [false; LED_COUNT];

    // Screen number in binary on LEDs 1..3.
    // `copy_from_slice` = copy one array into part of another (C: memcpy, but length-checked).
    on[..SCREEN_LEDS].copy_from_slice(&screen_bits(screen.number()));

    // on[GAP_LED] stays false: the gap is always dark.

    // Level bar. `&mut on[BAR_START..]` = a writable view of the last 6 LEDs
    // (C: `bool *bar = &on[4];` plus the length 6, checked by the compiler).
    let bar = &mut on[BAR_START..];
    for (i, led) in bar.iter_mut().enumerate() {
        *led = if fills_from_right(orientation) {
            i >= BAR_LEDS - lit
        } else {
            i < lit
        };
    }
    on
}

/// Does the bar start at the right end of the strip (GPIO11) in this orientation?
fn fills_from_right(o: Orientation) -> bool {
    match o {
        Orientation::Deg0 => false,  // normal: left -> right
        Orientation::Deg90 => false, // portrait: left end (GPIO20) is at the bottom
        Orientation::Deg180 => true, // upside down: the viewer's left is GPIO11
        Orientation::Deg270 => true, // portrait: right end (GPIO11) is at the bottom
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_ORIENTATIONS: [Orientation; 4] = [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ];

    fn values() -> Values {
        Values {
            temperature_centi_celsius: 2250,
            humidity_milli_percent: 50_000,
            pressure_pa: 100_000,
            gas_resistance_ohm: Some(100_000),
            air_quality: AirQuality::Percent(50),
        }
    }

    /// Only the bar part of a pattern.
    fn bar_of(p: &[bool; LED_COUNT]) -> &[bool] {
        &p[BAR_START..]
    }

    /// Verifies: FR-12, FR-13
    #[test]
    fn layout_is_three_binary_leds_a_gap_and_a_six_led_bar() {
        assert_eq!(SCREEN_LEDS, 3);
        assert_eq!(GAP_LED, 3);
        assert_eq!(BAR_START, 4);
        assert_eq!(BAR_LEDS, 6);
        assert_eq!(SCREEN_LEDS + 1 + BAR_LEDS, LED_COUNT);
    }

    /// Verifies: FR-12, FR-13
    #[test]
    fn gap_is_always_dark() {
        for o in ALL_ORIENTATIONS {
            for s in Screen::ALL {
                for lit in 0..=BAR_LEDS + 2 {
                    assert!(!pattern(s, lit, o)[GAP_LED], "{:?} {:?} {}", s, o, lit);
                }
            }
        }
    }

    /// Verifies: FR-13
    #[test]
    fn binary_leds_are_dimmed_but_visible() {
        assert!(SCREEN_LED_BRIGHTNESS_PERCENT > 0, "would be invisible");
        assert!(SCREEN_LED_BRIGHTNESS_PERCENT < 100, "would not be dimmed");
    }

    /// Verifies: FR-13
    #[test]
    fn screen_numbers_in_binary_msb_first() {
        assert_eq!(screen_bits(1), [false, false, true]); // 001
        assert_eq!(screen_bits(2), [false, true, false]); // 010
        assert_eq!(screen_bits(3), [false, true, true]); // 011
        assert_eq!(screen_bits(4), [true, false, false]); // 100
        assert_eq!(screen_bits(5), [true, false, true]); // 101
        assert_eq!(screen_bits(6), [true, true, false]); // 110
    }

    /// Verifies: FR-13
    #[test]
    fn every_screen_has_its_own_non_zero_code() {
        // 3 bits can show 1..=7; 0 (all off) is never used, so "all dark" = no program
        assert!(Screen::COUNT <= 7, "too many screens for 3 binary LEDs");
        for (i, a) in Screen::ALL.iter().enumerate() {
            let code = screen_bits(a.number());
            assert_ne!(code, [false; SCREEN_LEDS], "{:?} would look dark", a);
            for b in &Screen::ALL[i + 1..] {
                assert_ne!(code, screen_bits(b.number()), "{:?} and {:?}", a, b);
            }
        }
    }

    /// Verifies: FR-13
    #[test]
    fn pattern_starts_with_the_screen_code_in_every_orientation() {
        for o in ALL_ORIENTATIONS {
            for s in Screen::ALL {
                let p = pattern(s, 0, o);
                assert_eq!(p[..SCREEN_LEDS], screen_bits(s.number()), "{:?} {:?}", s, o);
            }
        }
    }

    /// Verifies: FR-12
    #[test]
    fn level_is_clamped_to_the_bar() {
        assert_eq!(level(-1_000_000, TEMP_RANGE), 0);
        assert_eq!(level(TEMP_RANGE.0, TEMP_RANGE), 0);
        assert_eq!(level(TEMP_RANGE.1, TEMP_RANGE), BAR_LEDS);
        assert_eq!(level(i64::MAX, TEMP_RANGE), BAR_LEDS);
    }

    /// Verifies: FR-12
    #[test]
    fn level_rounds_to_the_nearest_led() {
        // 0..60 -> one LED per 10
        assert_eq!(level(40, (0, 60)), 4);
        assert_eq!(level(34, (0, 60)), 3);
        assert_eq!(level(35, (0, 60)), 4);
        assert_eq!(level(4, (0, 60)), 0);
        assert_eq!(level(5, (0, 60)), 1);
    }

    /// Verifies: FR-12
    #[test]
    fn level_never_decreases_when_the_value_rises() {
        let mut previous = 0;
        for v in -500..4_000 {
            let l = level(v, TEMP_RANGE);
            assert!(l >= previous, "level dropped at {}", v);
            previous = l;
        }
    }

    /// Verifies: FR-12
    #[test]
    fn typical_values_give_about_half_a_bar() {
        let v = values();
        // 22.5 °C in 10–35 °C, 50 %, 1000 hPa in 950–1050, 100 kOhm in 0–200 -> all 50 %
        // 50 % of 6 LEDs = 3
        for screen in [
            Screen::Temperature,
            Screen::Humidity,
            Screen::Pressure,
            Screen::Gas,
            Screen::AirQuality,
        ] {
            assert_eq!(level_for(screen, Some(&v)), 3, "{:?}", screen);
        }
    }

    /// Verifies: FR-12
    #[test]
    fn empty_bar_for_about_errors_and_unstable_gas() {
        let mut v = values();
        assert_eq!(level_for(Screen::About, Some(&v)), 0);
        assert_eq!(level_for(Screen::Temperature, None), 0);
        v.gas_resistance_ohm = None;
        assert_eq!(level_for(Screen::Gas, Some(&v)), 0);
        v.air_quality = AirQuality::WarmingUp;
        assert_eq!(level_for(Screen::AirQuality, Some(&v)), 0);
        v.air_quality = AirQuality::Unknown;
        assert_eq!(level_for(Screen::AirQuality, Some(&v)), 0);
    }

    /// Verifies: FR-12
    #[test]
    fn bar_lights_exactly_the_requested_number() {
        for o in ALL_ORIENTATIONS {
            for lit in 0..=BAR_LEDS + 3 {
                let p = pattern(Screen::Temperature, lit, o);
                let count = bar_of(&p).iter().filter(|&&on| on).count();
                assert_eq!(count, lit.min(BAR_LEDS));
            }
        }
    }

    /// Verifies: FR-12
    #[test]
    fn bar_is_one_solid_block_from_one_end_of_the_bar() {
        for o in ALL_ORIENTATIONS {
            let p = pattern(Screen::Temperature, 3, o);
            let bar = bar_of(&p);
            let from_start = bar[..3].iter().all(|&on| on);
            let from_end = bar[BAR_LEDS - 3..].iter().all(|&on| on);
            assert!(
                from_start ^ from_end,
                "{:?}: not a solid block at one end",
                o
            );
        }
    }

    /// Verifies: FR-12
    #[test]
    fn upside_down_fills_the_bar_from_the_other_end() {
        let normal = pattern(Screen::Temperature, 3, Orientation::Deg0);
        let flipped = pattern(Screen::Temperature, 3, Orientation::Deg180);
        let mut flipped_bar = bar_of(&flipped).to_vec();
        flipped_bar.reverse();
        assert_eq!(bar_of(&normal), flipped_bar.as_slice());
        assert!(
            normal[BAR_START],
            "normal orientation starts right after the gap"
        );
    }

    /// Verifies: FR-12, FR-13
    #[test]
    fn screen_code_and_bar_never_affect_each_other() {
        for o in ALL_ORIENTATIONS {
            for s in Screen::ALL {
                // The bar never changes the code ...
                let empty = pattern(s, 0, o);
                let full = pattern(s, BAR_LEDS, o);
                assert_eq!(empty[..SCREEN_LEDS], full[..SCREEN_LEDS]);
            }
            // ... and the screen never changes the bar
            for lit in 0..=BAR_LEDS {
                let a = pattern(Screen::Temperature, lit, o);
                let b = pattern(Screen::About, lit, o);
                assert_eq!(bar_of(&a), bar_of(&b));
            }
        }
    }
}
