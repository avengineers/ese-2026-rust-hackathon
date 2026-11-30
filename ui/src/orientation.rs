//! Screen orientation: which way the text is drawn on the display.
//!
//! The board has no orientation sensor, so the user changes it with a gesture
//! (hold both buttons). This module only knows the 4 orientations and how they
//! relate to each other and to the buttons.

/// How the screen content is turned, clockwise.
///
/// The firmware maps this to the display driver's `DisplayRotation`. Keeping our
/// own enum means this crate doesn't depend on the display driver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Orientation {
    Deg0,
    Deg90,
    Deg180,
    Deg270,
}

impl Orientation {
    /// Turn by 90° clockwise: 0 -> 90 -> 180 -> 270 -> 0.
    /// Implements: FR-5
    pub fn rotate_cw(self) -> Orientation {
        match self {
            Orientation::Deg0 => Orientation::Deg90,
            Orientation::Deg90 => Orientation::Deg180,
            Orientation::Deg180 => Orientation::Deg270,
            Orientation::Deg270 => Orientation::Deg0,
        }
    }

    /// Angle in degrees, e.g. for log messages.
    pub fn degrees(self) -> u16 {
        match self {
            Orientation::Deg0 => 0,
            Orientation::Deg90 => 90,
            Orientation::Deg180 => 180,
            Orientation::Deg270 => 270,
        }
    }

    /// Portrait = taller than wide (64 x 128 px instead of 128 x 64 px).
    /// Implements: FR-6
    pub fn is_portrait(self) -> bool {
        // `matches!` = "does this value fit one of these patterns?" -> bool
        matches!(self, Orientation::Deg90 | Orientation::Deg270)
    }

    /// Does the physical LEFT button (USER1) mean "next" in this orientation?
    ///
    /// Rule: "next" is the button that ends up on the RIGHT (landscape) or at the
    /// BOTTOM (portrait) when you look at the upright text.
    ///
    /// The portrait rows assume the display driver turns the image clockwise.
    /// If it feels reversed on the board, swap `true`/`false` for Deg90 and Deg270.
    /// Implements: FR-7
    pub fn left_button_is_next(self) -> bool {
        match self {
            Orientation::Deg0 => false,   // normal: LEFT = back, RIGHT = next
            Orientation::Deg90 => true,   // portrait: USER1 is at the bottom
            Orientation::Deg180 => true,  // upside down: buttons swapped
            Orientation::Deg270 => false, // portrait: USER2 is at the bottom
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [Orientation; 4] = [
        Orientation::Deg0,
        Orientation::Deg90,
        Orientation::Deg180,
        Orientation::Deg270,
    ];

    /// Verifies: FR-5
    #[test]
    fn four_turns_return_to_start() {
        for o in ALL {
            assert_eq!(o.rotate_cw().rotate_cw().rotate_cw().rotate_cw(), o);
        }
    }

    /// Verifies: FR-5
    #[test]
    fn each_turn_adds_90_degrees() {
        for o in ALL {
            assert_eq!(o.rotate_cw().degrees(), (o.degrees() + 90) % 360);
        }
    }

    /// Verifies: FR-6
    #[test]
    fn portrait_only_at_90_and_270() {
        assert!(!Orientation::Deg0.is_portrait());
        assert!(Orientation::Deg90.is_portrait());
        assert!(!Orientation::Deg180.is_portrait());
        assert!(Orientation::Deg270.is_portrait());
    }

    /// Verifies: FR-7
    #[test]
    fn opposite_orientations_have_opposite_button_mapping() {
        // Turning the board by 180° must always swap left and right.
        for o in ALL {
            let opposite = o.rotate_cw().rotate_cw();
            assert_ne!(o.left_button_is_next(), opposite.left_button_is_next());
        }
    }

    /// Verifies: FR-7
    #[test]
    fn normal_orientation_has_right_button_as_next() {
        assert!(!Orientation::Deg0.left_button_is_next());
    }
}
