//! The screens the user can cycle through, and how to move between them.

/// One page on the display.
///
/// C comparison: `typedef enum { SCREEN_TEMPERATURE, ... } screen_t;`
/// `#[derive(...)]` asks the compiler to generate common helpers:
/// copy by value, compare with `==`, and print in test failures.
/// Implements: FR-1
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Temperature,
    Humidity,
    Pressure,
    Gas,
    /// Implements: FR-11
    AirQuality,
    About,
}

impl Screen {
    /// All screens in display order. The order here defines the order on the board.
    pub const ALL: [Screen; 6] = [
        Screen::Temperature,
        Screen::Humidity,
        Screen::Pressure,
        Screen::Gas,
        Screen::AirQuality,
        Screen::About,
    ];

    /// Number of screens (C: `#define NUM_SCREENS 6`)
    pub const COUNT: usize = Self::ALL.len();

    /// Position in [`Screen::ALL`], starting at 0.
    pub fn index(self) -> usize {
        // `as usize` turns the enum into its position (C: the enum's integer value).
        self as usize
    }

    /// Position shown to the user, starting at 1 (for "1/5").
    pub fn number(self) -> usize {
        self.index() + 1
    }

    /// The next screen, wrapping from the last back to the first.
    /// Implements: FR-2
    pub fn next(self) -> Screen {
        Self::ALL[(self.index() + 1) % Self::COUNT]
    }

    /// The previous screen, wrapping from the first to the last.
    ///
    /// Note: `index - 1` would panic at 0 (unsigned underflow), so add COUNT first.
    /// Implements: FR-3
    pub fn prev(self) -> Screen {
        Self::ALL[(self.index() + Self::COUNT - 1) % Self::COUNT]
    }

    /// Title for the wide landscape layout (max ~19 characters at 6 px).
    /// Implements: FR-6
    pub fn title_long(self) -> &'static str {
        match self {
            Screen::Temperature => "Temperature",
            Screen::Humidity => "Humidity",
            Screen::Pressure => "Pressure",
            Screen::Gas => "Gas",
            Screen::AirQuality => "Air quality",
            Screen::About => "ESE 2026",
        }
    }

    /// Title for the narrow portrait layout (max 9 characters at 6 px).
    /// Implements: FR-6
    pub fn title_short(self) -> &'static str {
        match self {
            Screen::Temperature => "Temp",
            Screen::AirQuality => "Air",
            other => other.title_long(),
        }
    }

    /// Unit shown after (landscape) or below (portrait) the value.
    pub fn unit(self) -> &'static str {
        match self {
            Screen::Temperature => "C",
            Screen::Humidity => "%",
            Screen::Pressure => "hPa",
            Screen::Gas => "kOhm",
            Screen::AirQuality => "%",
            Screen::About => "",
        }
    }
}

// Unit tests: only compiled for `cargo test`, never part of the firmware.
// C comparison: a separate test_ui.c with asserts, built only for the PC.
#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies: FR-2, FR-11
    #[test]
    fn next_walks_forward_and_wraps() {
        // Arrange
        let starts = [
            Screen::Temperature,
            Screen::Gas,
            Screen::AirQuality,
            Screen::About,
        ];

        // Act
        let nexts = starts.map(Screen::next);

        // Assert
        assert_eq!(
            nexts,
            [
                Screen::Humidity,
                Screen::AirQuality,
                Screen::About,
                Screen::Temperature
            ]
        );
    }

    /// Verifies: FR-3
    #[test]
    fn prev_walks_back_and_wraps_without_underflow() {
        assert_eq!(Screen::Humidity.prev(), Screen::Temperature);
        assert_eq!(Screen::Temperature.prev(), Screen::About);
    }

    /// Verifies: FR-2, FR-3
    #[test]
    fn next_then_prev_returns_to_start_for_every_screen() {
        for s in Screen::ALL {
            assert_eq!(s.next().prev(), s);
            assert_eq!(s.prev().next(), s);
        }
    }

    /// Verifies: FR-1, FR-2
    #[test]
    fn going_round_once_visits_every_screen() {
        let mut s = Screen::Temperature;
        for i in 0..Screen::COUNT {
            assert_eq!(s.index(), i);
            s = s.next();
        }
        assert_eq!(s, Screen::Temperature);
    }

    /// Verifies: FR-1
    #[test]
    fn numbers_are_one_based() {
        assert_eq!(Screen::Temperature.number(), 1);
        assert_eq!(Screen::About.number(), Screen::COUNT);
    }

    /// Verifies: FR-6
    #[test]
    fn short_titles_fit_portrait_width() {
        // Portrait: 64 px wide, 3 px border each side -> 58 px; font is 6 px wide.
        for s in Screen::ALL {
            assert!(s.title_short().len() * 6 <= 58, "{:?} title too long", s);
        }
    }

    /// Verifies: FR-6
    #[test]
    fn long_titles_fit_landscape_width() {
        // Landscape: 128 px wide -> 122 px inside the border.
        for s in Screen::ALL {
            assert!(s.title_long().len() * 6 <= 122, "{:?} title too long", s);
        }
    }
}
