//! A relative air-quality index from the BME690 gas resistance.
//!
//! The metal-oxide layer of the sensor loses resistance when reducing gases (VOCs from
//! breath, cooking, solvents) reach it: lower resistance = worse air. The absolute value
//! differs a lot from sensor to sensor, so the index compares each reading with the
//! highest resistance this sensor has shown since it warmed up:
//! 100 % = the cleanest air seen since start, 50 % = half that resistance.
//!
//! This is no CO2 reading and no calibrated IAQ (that needs Bosch's BSEC library): it shows
//! whether the air got better or worse than the best moment since power-on. Humidity also
//! lowers the resistance; the index does not correct for it.
//!
//! Implements: FR-11

/// How long the hot plate needs after power-on before the resistance is meaningful: it
/// keeps rising for minutes while the sensitive layer settles.
pub const WARMUP_MS: u64 = 5 * 60 * 1000;

/// What the index says after one update.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AirQuality {
    /// Still in the warm-up after power-on; no index yet.
    WarmingUp,
    /// Warmed up, but this measurement had no valid gas value.
    Unknown,
    /// Current gas resistance in percent of the highest since warm-up, 0 to 100.
    Percent(u8),
}

/// Tracks the highest gas resistance since the warm-up. Call [`AirQualityIndex::update`]
/// with every measurement; how often does not matter, the warm-up is measured in time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AirQualityIndex {
    baseline_ohm: u32,
}

impl AirQualityIndex {
    pub const fn new() -> Self {
        Self { baseline_ohm: 0 }
    }

    /// Take one measurement's gas resistance (`None` = no valid gas value) at `uptime_ms`
    /// milliseconds since power-on, and return the air quality now.
    /// Implements: FR-11
    pub fn update(&mut self, gas_resistance_ohm: Option<u32>, uptime_ms: u64) -> AirQuality {
        if uptime_ms < WARMUP_MS {
            return AirQuality::WarmingUp;
        }
        let Some(ohm) = gas_resistance_ohm else {
            return AirQuality::Unknown;
        };
        self.baseline_ohm = self.baseline_ohm.max(ohm);
        // u64: ohm * 100 does not fit u32 for resistances above ~43 MOhm. The baseline is at
        // least `ohm` here, so it is not 0 and the result is at most 100.
        let percent = u64::from(ohm) * 100 / u64::from(self.baseline_ohm);
        AirQuality::Percent(percent as u8)
    }
}

/// The index as short text for the display: "87" (percent), "warm-up" in the warm-up, "--"
/// without a gas value. "warm-up" is too wide for the big font in portrait (6 characters);
/// the firmware draws it in the small font there.
/// Implements: FR-11
pub fn write_text(out: &mut impl core::fmt::Write, quality: AirQuality) -> core::fmt::Result {
    match quality {
        AirQuality::Percent(p) => write!(out, "{}", p),
        AirQuality::WarmingUp => out.write_str("warm-up"),
        AirQuality::Unknown => out.write_str("--"),
    }
}

/// Unit for the index: "%" only when there is a percent value, nothing during the
/// warm-up or without a gas value (so the display shows "warm-up", not "warm-up %").
/// Implements: FR-11
pub fn unit(quality: AirQuality) -> &'static str {
    match quality {
        AirQuality::Percent(_) => "%",
        AirQuality::WarmingUp | AirQuality::Unknown => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies: FR-11
    #[test]
    fn reports_warming_up_until_five_minutes_after_power_on() {
        // Arrange
        let mut index = AirQualityIndex::new();

        // Act
        let quality = index.update(Some(50_000), 5 * 60 * 1000 - 1);

        // Assert
        assert_eq!(quality, AirQuality::WarmingUp);
    }

    /// Verifies: FR-11
    #[test]
    fn first_reading_after_warm_up_is_100_percent() {
        // Arrange
        let mut index = AirQualityIndex::new();

        // Act
        let quality = index.update(Some(50_000), WARMUP_MS);

        // Assert
        assert_eq!(quality, AirQuality::Percent(100));
    }

    /// Verifies: FR-11
    #[test]
    fn shows_the_reading_relative_to_the_highest_since_warm_up() {
        // Arrange
        let mut index = AirQualityIndex::new();
        index.update(Some(50_000), WARMUP_MS);
        index.update(Some(100_000), WARMUP_MS + 1000);

        // Act
        let quality = index.update(Some(40_000), WARMUP_MS + 2000);

        // Assert
        assert_eq!(quality, AirQuality::Percent(40));
    }

    /// Verifies: FR-11
    #[test]
    fn a_new_highest_reading_is_100_percent() {
        // Arrange
        let mut index = AirQualityIndex::new();
        index.update(Some(50_000), WARMUP_MS);

        // Act
        let quality = index.update(Some(80_000), WARMUP_MS + 1000);

        // Assert
        assert_eq!(quality, AirQuality::Percent(100));
    }

    /// Verifies: FR-11
    #[test]
    fn readings_during_the_warm_up_do_not_set_the_baseline() {
        // Arrange: a high reading in the warm-up, then a lower one after it
        let mut index = AirQualityIndex::new();
        index.update(Some(500_000), 1000);

        // Act
        let quality = index.update(Some(100_000), WARMUP_MS);

        // Assert
        assert_eq!(quality, AirQuality::Percent(100));
    }

    /// Verifies: FR-11
    #[test]
    fn a_missing_gas_value_after_warm_up_is_unknown() {
        // Arrange
        let mut index = AirQualityIndex::new();
        index.update(Some(50_000), WARMUP_MS);

        // Act
        let quality = index.update(None, WARMUP_MS + 1000);

        // Assert
        assert_eq!(quality, AirQuality::Unknown);
    }

    /// Verifies: FR-11
    #[test]
    fn writes_percent_warm_up_and_unknown_as_short_text() {
        // Arrange
        let cases = [
            (AirQuality::Percent(100), "100"),
            (AirQuality::Percent(7), "7"),
            (AirQuality::WarmingUp, "warm-up"),
            (AirQuality::Unknown, "--"),
        ];

        // Act
        let texts = cases.map(|(quality, _)| {
            let mut text = String::new();
            write_text(&mut text, quality).unwrap();
            text
        });

        // Assert
        assert_eq!(texts, cases.map(|(_, text)| text.to_string()));
        // Percent values fit 6 big characters (portrait); "warm-up" fits 9 small ones
        assert!(texts[..2].iter().all(|t| t.len() <= 6));
        assert!(texts.iter().all(|t| t.len() <= 9));
    }

    /// Verifies: FR-11
    #[test]
    fn percent_sign_only_with_a_percent_value() {
        assert_eq!(unit(AirQuality::Percent(87)), "%");
        assert_eq!(unit(AirQuality::WarmingUp), "");
        assert_eq!(unit(AirQuality::Unknown), "");
    }

    /// Verifies: FR-11
    #[test]
    fn rounds_down_and_handles_the_largest_resistance() {
        // Arrange
        let mut index = AirQualityIndex::new();
        index.update(Some(u32::MAX), WARMUP_MS);

        // Act
        let quality = index.update(Some(u32::MAX - 1), WARMUP_MS + 1000);

        // Assert
        assert_eq!(quality, AirQuality::Percent(99));
    }
}
