//! Button logic: what a press means, and the timing rules.
//!
//! The firmware reads the two pins and asks [`decode`] what to do. All timing
//! values live here so they are documented and tested in one place.

use crate::orientation::Orientation;

/// Time for a button's contacts to stop bouncing.
/// Implements: FR-9
pub const DEBOUNCE_MS: u64 = 30;

/// After the first button goes down, wait this long before deciding "one or both?".
/// Two fingers never land at exactly the same time.
/// Implements: FR-9
pub const BOTH_WINDOW_MS: u64 = 100;

/// How long both buttons must be held to rotate the screen by 90°.
/// Implements: FR-5
pub const ROTATE_HOLD_MS: u64 = 1000;

/// How often the screen is redrawn when nothing is pressed (fresh sensor values).
/// Implements: FR-8
pub const REFRESH_MS: u64 = 1000;

/// What the user wants, after looking at both buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Go to the next screen
    Next,
    /// Go to the previous screen
    Back,
    /// Both buttons are down: possible rotate gesture
    Both,
    /// Nothing pressed (e.g. just a bounce)
    None,
}

/// Turn the two pin states into an [`Action`], taking the orientation into account.
///
/// `left` / `right` are the PHYSICAL buttons USER1 / USER2, `true` = pressed.
/// Implements: FR-5, FR-7, FR-9
pub fn decode(left: bool, right: bool, orientation: Orientation) -> Action {
    // `match` on a tuple: checks both values at once (C: nested if/else).
    match (left, right) {
        (true, true) => Action::Both,
        (false, false) => Action::None,
        (true, false) => {
            if orientation.left_button_is_next() {
                Action::Next
            } else {
                Action::Back
            }
        }
        (false, true) => {
            if orientation.left_button_is_next() {
                Action::Back
            } else {
                Action::Next
            }
        }
    }
}

/// Hold-to-repeat with acceleration: the longer you hold, the faster it steps.
///
/// `count` = how many steps this hold has already done (0 = just pressed).
/// Returns how long to wait before the next step, in milliseconds.
/// `1..=3` is an inclusive range: 1, 2 or 3 (C: `case 1: case 2: case 3:`).
/// Implements: FR-4
pub fn repeat_delay_ms(count: u32) -> u64 {
    match count {
        0 => 1000,     // first step: stay long enough to read the screen
        1..=3 => 800,  // slow
        4..=8 => 500,  // medium
        9..=15 => 200, // fast
        _ => 100,      // very fast after holding a while
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies: FR-7
    #[test]
    fn decode_normal_orientation() {
        let o = Orientation::Deg0;
        assert_eq!(decode(true, false, o), Action::Back);
        assert_eq!(decode(false, true, o), Action::Next);
        assert_eq!(decode(true, true, o), Action::Both);
        assert_eq!(decode(false, false, o), Action::None);
    }

    /// Verifies: FR-7
    #[test]
    fn decode_upside_down_swaps_buttons() {
        let o = Orientation::Deg180;
        assert_eq!(decode(true, false, o), Action::Next);
        assert_eq!(decode(false, true, o), Action::Back);
    }

    /// Verifies: FR-5, FR-9
    #[test]
    fn both_and_none_ignore_orientation() {
        let mut o = Orientation::Deg0;
        for _ in 0..4 {
            assert_eq!(decode(true, true, o), Action::Both);
            assert_eq!(decode(false, false, o), Action::None);
            o = o.rotate_cw();
        }
    }

    /// Verifies: FR-7
    #[test]
    fn each_button_does_the_opposite_of_the_other() {
        let mut o = Orientation::Deg0;
        for _ in 0..4 {
            let l = decode(true, false, o);
            let r = decode(false, true, o);
            assert_ne!(l, r);
            assert!(matches!(l, Action::Next | Action::Back));
            assert!(matches!(r, Action::Next | Action::Back));
            o = o.rotate_cw();
        }
    }

    /// Verifies: FR-4
    #[test]
    fn repeat_gets_faster_and_never_slower() {
        let mut previous = repeat_delay_ms(0);
        for count in 1..100 {
            let d = repeat_delay_ms(count);
            assert!(d <= previous, "delay grew at count {}", count);
            previous = d;
        }
    }

    /// Verifies: FR-4
    #[test]
    fn repeat_has_readable_start_and_a_minimum() {
        assert!(repeat_delay_ms(0) >= 1000, "first step too fast to read");
        // Top speed is reached and stays constant, and it is never 0 (that would spin).
        assert_eq!(repeat_delay_ms(u32::MAX), repeat_delay_ms(1000));
        assert!(repeat_delay_ms(u32::MAX) > 0);
    }

    /// Verifies: FR-5, FR-9
    #[test]
    fn timing_values_are_sane() {
        assert!(DEBOUNCE_MS < BOTH_WINDOW_MS);
        assert!(BOTH_WINDOW_MS < ROTATE_HOLD_MS);
    }

    /// Verifies: FR-8
    #[test]
    fn values_refresh_at_least_every_second() {
        assert!(REFRESH_MS <= 1000);
    }
}
