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

use crate::screen::Screen;

/// How good a value is, shown as a color on the RGB LED.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rating {
    /// Green
    Good,
    /// Yellow (red + green)
    Warning,
    /// Red
    Bad,
    /// Blue: value is shown but not rated (pressure, gas heater not stable yet)
    Neutral,
    /// LED off: nothing to rate (About screen, measurement failed)
    Off,
}

impl Rating {
    /// Which LED colors to switch on: `(red, green, blue)`.
    /// Implements: FR-10
    pub fn rgb(self) -> (bool, bool, bool) {
        match self {
            Rating::Good => (false, true, false),
            Rating::Warning => (true, true, false),
            Rating::Bad => (true, false, false),
            Rating::Neutral => (false, false, true),
            Rating::Off => (false, false, false),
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

/// The values of one measurement, in the driver's fixed-point units.
///
/// Its own struct so this crate stays free of dependencies (the firmware copies the
/// fields over from `bme690::Measurement`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Values {
    pub temperature_centi_celsius: i16,
    pub humidity_milli_percent: u32,
    pub gas_resistance_ohm: Option<u32>,
}

/// Rating for the value shown on `screen`.
/// Implements: FR-10
pub fn rate(screen: Screen, v: &Values) -> Rating {
    match screen {
        Screen::Temperature => rate_temperature(v.temperature_centi_celsius),
        Screen::Humidity => rate_humidity(v.humidity_milli_percent),
        Screen::Pressure => Rating::Neutral,
        Screen::Gas => rate_gas(v.gas_resistance_ohm),
        Screen::About => Rating::Off,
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

    /// Verifies: FR-10
    #[test]
    fn every_screen_has_a_rating() {
        let v = Values {
            temperature_centi_celsius: 2150,
            humidity_milli_percent: 20_000,
            gas_resistance_ohm: Some(5_000),
        };
        assert_eq!(rate(Screen::Temperature, &v), Rating::Good);
        assert_eq!(rate(Screen::Humidity, &v), Rating::Bad);
        assert_eq!(rate(Screen::Pressure, &v), Rating::Neutral);
        assert_eq!(rate(Screen::Gas, &v), Rating::Bad);
        assert_eq!(rate(Screen::About, &v), Rating::Off);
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
                assert_ne!(a.rgb(), b.rgb(), "{:?} and {:?} look the same", a, b);
            }
        }
        assert_eq!(Rating::Off.rgb(), (false, false, false));
    }
}
