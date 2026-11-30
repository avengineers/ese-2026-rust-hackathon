//! Rate the value on the current screen as good / borderline / bad, for the RGB LED.
//!
//! The limits are rough indoor-comfort values, not a certified assessment:
//! - The sensor reads a bit warmer than the room (board and hot plate warm it up),
//!   so the temperature limits may need to move up a little.
//! - Gas resistance depends strongly on the individual sensor; a proper air-quality
//!   index needs Bosch's BSEC library. Higher resistance = cleaner air.
//! - Pressure depends on weather and altitude, not on the room air, so it is not rated.
//!
//! Implements: FR-10

use crate::{air_quality::AirQuality, screen::Screen};

/// How good a value is, shown as a color on the RGB LED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rating {
    /// Green
    Good,
    /// Yellow (red + green)
    Warning,
    /// Red
    Bad,
    /// Blue: info only, not rated (pressure, gas heater not stable yet, About screen)
    Neutral,
    /// LED off: measurement failed
    Off,
}

/// Green brightness in % for yellow. Green looks much brighter than red to the eye, so
/// at full green the mix looks green, not yellow. Lower = more orange, higher = greener.
pub const YELLOW_GREEN_PERCENT: u8 = 25;

impl Rating {
    /// Brightness of each LED color in percent (0 = off, 100 = full): `(red, green, blue)`.
    /// The firmware turns this into a PWM duty cycle.
    /// Implements: FR-10
    pub fn rgb_percent(self) -> (u8, u8, u8) {
        match self {
            Rating::Good => (0, 100, 0),
            Rating::Warning => (100, YELLOW_GREEN_PERCENT, 0),
            Rating::Bad => (100, 0, 0),
            Rating::Neutral => (0, 0, 100),
            Rating::Off => (0, 0, 0),
        }
    }
}

/// Temperature limits in 1/100 °C: good 19–24 °C, warning 17–19 and 24–26 °C, else bad.
pub const TEMP_GOOD: (i16, i16) = (1900, 2400);
pub const TEMP_WARN: (i16, i16) = (1700, 2600);

/// Humidity limits in 1/1000 %: good 40–60 %, warning 30–40 and 60–70 %, else bad.
pub const HUM_GOOD: (u32, u32) = (40_000, 60_000);
pub const HUM_WARN: (u32, u32) = (30_000, 70_000);

/// Gas resistance in Ohm: good above 50 kOhm, warning 10–50 kOhm, bad below 10 kOhm.
pub const GAS_GOOD_MIN_OHM: u32 = 50_000;
pub const GAS_WARN_MIN_OHM: u32 = 10_000;

/// Good inside `good`, warning inside `warn`, bad outside. Limits are inclusive.
fn rate_range<T: PartialOrd>(value: T, good: (T, T), warn: (T, T)) -> Rating {
    if value >= good.0 && value <= good.1 {
        Rating::Good
    } else if value >= warn.0 && value <= warn.1 {
        Rating::Warning
    } else {
        Rating::Bad
    }
}

/// Rate a temperature in 1/100 °C, e.g. `2345` = 23.45 °C.
/// Implements: FR-10
pub fn rate_temperature(centi_celsius: i16) -> Rating {
    rate_range(centi_celsius, TEMP_GOOD, TEMP_WARN)
}

/// Rate a relative humidity in 1/1000 %, e.g. `54_575` = 54.575 %.
/// Implements: FR-10
pub fn rate_humidity(milli_percent: u32) -> Rating {
    rate_range(milli_percent, HUM_GOOD, HUM_WARN)
}

/// Rate a gas resistance in Ohm; `None` (heater not stable yet) is not rated.
/// Implements: FR-10
pub fn rate_gas(ohm: Option<u32>) -> Rating {
    match ohm {
        None => Rating::Neutral,
        Some(r) if r > GAS_GOOD_MIN_OHM => Rating::Good,
        Some(r) if r >= GAS_WARN_MIN_OHM => Rating::Warning,
        Some(_) => Rating::Bad,
    }
}

/// Air quality index: good from 80 %, warning from 50 %, bad below 50 %.
pub const AIR_GOOD_MIN_PERCENT: u8 = 80;
pub const AIR_WARN_MIN_PERCENT: u8 = 50;

/// Rate the air-quality index; warm-up and unknown are not rated.
/// Implements: FR-10, FR-11
pub fn rate_air_quality(quality: AirQuality) -> Rating {
    match quality {
        AirQuality::Percent(p) if p >= AIR_GOOD_MIN_PERCENT => Rating::Good,
        AirQuality::Percent(p) if p >= AIR_WARN_MIN_PERCENT => Rating::Warning,
        AirQuality::Percent(_) => Rating::Bad,
        AirQuality::WarmingUp | AirQuality::Unknown => Rating::Neutral,
    }
}

/// The values of one measurement, in the driver's fixed-point units.
///
/// Its own struct so this crate stays free of dependencies (the firmware copies the
/// fields over from `bme690::Measurement`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Values {
    pub temperature_centi_celsius: i16,
    pub humidity_milli_percent: u32,
    /// Pressure in Pa, e.g. `99_693` = 996.93 hPa (not rated, used by the LED bar)
    pub pressure_pa: u32,
    pub gas_resistance_ohm: Option<u32>,
    /// From [`crate::air_quality::AirQualityIndex`], fed with the gas values
    pub air_quality: AirQuality,
}

/// Rating for the value shown on `screen`.
/// Implements: FR-10
pub fn rate(screen: Screen, v: &Values) -> Rating {
    match screen {
        Screen::Temperature => rate_temperature(v.temperature_centi_celsius),
        Screen::Humidity => rate_humidity(v.humidity_milli_percent),
        Screen::Pressure => Rating::Neutral,
        Screen::Gas => rate_gas(v.gas_resistance_ohm),
        Screen::AirQuality => rate_air_quality(v.air_quality),
        Screen::About => Rating::Neutral,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies: FR-10
    #[test]
    fn temperature_bands_and_limits() {
        assert_eq!(rate_temperature(2150), Rating::Good);
        assert_eq!(rate_temperature(1900), Rating::Good);
        assert_eq!(rate_temperature(2400), Rating::Good);
        assert_eq!(rate_temperature(1899), Rating::Warning);
        assert_eq!(rate_temperature(2401), Rating::Warning);
        assert_eq!(rate_temperature(1700), Rating::Warning);
        assert_eq!(rate_temperature(2600), Rating::Warning);
        assert_eq!(rate_temperature(1699), Rating::Bad);
        assert_eq!(rate_temperature(2601), Rating::Bad);
        assert_eq!(rate_temperature(-500), Rating::Bad);
    }

    /// Verifies: FR-10
    #[test]
    fn humidity_bands_and_limits() {
        assert_eq!(rate_humidity(50_000), Rating::Good);
        assert_eq!(rate_humidity(40_000), Rating::Good);
        assert_eq!(rate_humidity(60_000), Rating::Good);
        assert_eq!(rate_humidity(35_000), Rating::Warning);
        assert_eq!(rate_humidity(65_000), Rating::Warning);
        assert_eq!(rate_humidity(29_999), Rating::Bad);
        assert_eq!(rate_humidity(70_001), Rating::Bad);
        assert_eq!(rate_humidity(0), Rating::Bad);
    }

    /// Verifies: FR-10
    #[test]
    fn gas_higher_resistance_is_better() {
        assert_eq!(rate_gas(Some(120_000)), Rating::Good);
        assert_eq!(rate_gas(Some(50_001)), Rating::Good);
        assert_eq!(rate_gas(Some(50_000)), Rating::Warning);
        assert_eq!(rate_gas(Some(10_000)), Rating::Warning);
        assert_eq!(rate_gas(Some(9_999)), Rating::Bad);
        assert_eq!(rate_gas(None), Rating::Neutral);
    }

    /// Verifies: FR-10, FR-11
    #[test]
    fn air_quality_bands_and_limits() {
        // Arrange
        let cases = [
            (AirQuality::Percent(100), Rating::Good),
            (AirQuality::Percent(80), Rating::Good),
            (AirQuality::Percent(79), Rating::Warning),
            (AirQuality::Percent(50), Rating::Warning),
            (AirQuality::Percent(49), Rating::Bad),
            (AirQuality::Percent(0), Rating::Bad),
            (AirQuality::WarmingUp, Rating::Neutral),
            (AirQuality::Unknown, Rating::Neutral),
        ];

        // Act
        let ratings = cases.map(|(quality, _)| rate_air_quality(quality));

        // Assert
        assert_eq!(ratings, cases.map(|(_, rating)| rating));
    }

    /// Verifies: FR-10, FR-11
    #[test]
    fn every_screen_has_a_rating() {
        // Arrange
        let v = Values {
            temperature_centi_celsius: 2150,
            humidity_milli_percent: 20_000,
            pressure_pa: 100_000,
            gas_resistance_ohm: Some(5_000),
            air_quality: AirQuality::Percent(60),
        };

        // Act
        let ratings = Screen::ALL.map(|screen| rate(screen, &v));

        // Assert
        assert_eq!(
            ratings,
            [
                Rating::Good,    // Temperature
                Rating::Bad,     // Humidity
                Rating::Neutral, // Pressure
                Rating::Bad,     // Gas
                Rating::Warning, // AirQuality
                Rating::Neutral, // About
            ]
        );
    }

    /// Verifies: FR-10
    #[test]
    fn colors_are_distinct_and_off_is_dark() {
        let all = [
            Rating::Good,
            Rating::Warning,
            Rating::Bad,
            Rating::Neutral,
            Rating::Off,
        ];
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert_ne!(
                    a.rgb_percent(),
                    b.rgb_percent(),
                    "{:?} and {:?} look the same",
                    a,
                    b
                );
            }
            let (r, g, bl) = a.rgb_percent();
            assert!(r <= 100 && g <= 100 && bl <= 100, "{:?} above 100 %", a);
        }
        assert_eq!(Rating::Off.rgb_percent(), (0, 0, 0));
    }

    /// Verifies: FR-10
    #[test]
    fn yellow_has_dimmed_green() {
        let (r, g, b) = Rating::Warning.rgb_percent();
        assert_eq!((r, b), (100, 0));
        assert!(g > 0 && g < 100, "green must be dimmed, not off or full");
    }
}
