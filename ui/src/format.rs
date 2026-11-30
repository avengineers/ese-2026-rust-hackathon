//! Number formatting without floating point.
//!
//! Sensor drivers return fixed-point integers, e.g. temperature `2345` = 23.45 °C,
//! humidity `54_575` = 54.575 %. This avoids floats on the microcontroller
//! (C: same trick, `int32_t` in 1/100 or 1/1000 units).

use core::fmt::{self, Write};

/// Write a fixed-point value as a decimal number, rounded to `decimals` digits.
///
/// - `value`: the integer from the driver
/// - `scale_digits`: how many decimal digits are hidden in `value`
///   (2 for 1/100 units, 3 for 1/1000 units)
/// - `decimals`: how many digits to show after the point (at most `scale_digits`)
///
/// Examples: `(2345, 2, 2) -> "23.45"`, `(54_575, 3, 1) -> "54.6"`,
/// `(-5, 2, 2) -> "-0.05"`, `(123_456, 3, 1) -> "123.5"` (Ohm shown as kOhm).
///
/// `out` can be anything you can write text into (C: like passing a buffer to
/// `snprintf`). On the board that's a `heapless::String`, in tests a normal `String`.
/// Returns an error if the text doesn't fit into `out`.
///
/// Implements: NFR-1
pub fn write_fixed(
    out: &mut impl Write,
    value: i64,
    scale_digits: u32,
    decimals: u32,
) -> fmt::Result {
    // Never show more digits than the value has.
    let decimals = decimals.min(scale_digits);

    // Round half away from zero: add half of the part we drop, then cut it off.
    // `unsigned_abs` gives a u64, so even i64::MIN works (plain abs() would overflow).
    let drop = 10u64.pow(scale_digits - decimals);
    let rounded = (value.unsigned_abs() + drop / 2) / drop;

    // Print the sign ourselves: for -5, the integer part is 0, which has no sign.
    let sign = if value < 0 && rounded != 0 { "-" } else { "" };

    if decimals == 0 {
        write!(out, "{}{}", sign, rounded)
    } else {
        let unit = 10u64.pow(decimals);
        // `{:0width$}` = pad with zeros to `width` digits (C: "%0*llu")
        write!(
            out,
            "{}{}.{:0width$}",
            sign,
            rounded / unit,
            rounded % unit,
            width = decimals as usize
        )
    }
}

/// Write a value given in hundredths with 2 decimals: `2345 -> "23.45"`.
///
/// Implements: NFR-1
pub fn write_hundredths(out: &mut impl Write, value: i32) -> fmt::Result {
    write_fixed(out, value.into(), 2, 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Helpers: format into a normal String (available in tests because we have std).
    fn fixed(value: i64, scale: u32, decimals: u32) -> String {
        let mut s = String::new();
        write_fixed(&mut s, value, scale, decimals).unwrap();
        s
    }
    fn fmt(value: i32) -> String {
        let mut s = String::new();
        write_hundredths(&mut s, value).unwrap();
        s
    }

    /// Verifies: NFR-1
    #[test]
    fn positive_values() {
        assert_eq!(fmt(2345), "23.45");
        assert_eq!(fmt(700), "7.00");
        assert_eq!(fmt(5), "0.05");
        assert_eq!(fmt(0), "0.00");
    }

    /// Verifies: NFR-1
    #[test]
    fn negative_values_keep_their_sign() {
        assert_eq!(fmt(-5), "-0.05");
        assert_eq!(fmt(-123), "-1.23");
        assert_eq!(fmt(-2000), "-20.00");
    }

    /// Verifies: NFR-1
    #[test]
    fn extreme_values_do_not_panic() {
        assert_eq!(fmt(i32::MAX), "21474836.47");
        assert_eq!(fmt(i32::MIN), "-21474836.48");
        assert_eq!(fixed(i64::MIN, 3, 1), "-9223372036854775.8");
    }

    /// Verifies: NFR-1
    #[test]
    fn rounds_half_away_from_zero() {
        assert_eq!(fixed(54_575, 3, 1), "54.6"); // humidity 54.575 %
        assert_eq!(fixed(54_549, 3, 1), "54.5");
        assert_eq!(fixed(99_950, 3, 1), "100.0"); // carry into the integer part
        assert_eq!(fixed(-1_250, 3, 1), "-1.3");
    }

    /// Verifies: NFR-1
    #[test]
    fn tiny_negative_values_round_to_plain_zero() {
        // -0.04 with 1 decimal is "0.0", not "-0.0"
        assert_eq!(fixed(-40, 3, 1), "0.0");
    }

    /// Verifies: NFR-1
    #[test]
    fn zero_decimals_and_too_many_decimals() {
        assert_eq!(fixed(99_693, 2, 0), "997"); // 996.93 rounded to a whole number
        assert_eq!(fixed(123, 1, 5), "12.3"); // decimals capped at scale_digits
    }

    /// Verifies: FR-6
    #[test]
    fn typical_values_fit_portrait_width() {
        // Portrait: 58 px usable, big font is 9 px wide -> max 6 characters.
        let samples = [
            fixed(-4000, 2, 2),     // temperature -40.00
            fixed(8500, 2, 2),      // temperature 85.00
            fixed(110_000, 2, 1),   // pressure 1100.0 hPa
            fixed(100_000, 3, 1),   // humidity 100.0 %
            fixed(9_999_999, 3, 0), // gas 10000 kOhm (whole kOhm)
        ];
        for s in samples {
            assert!(s.len() * 9 <= 58, "{} too wide", s);
        }
    }
}
