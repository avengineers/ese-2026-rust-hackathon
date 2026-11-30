//! Buttons task: owns the two user buttons and reports what the fingers did.
//!
//! This is the button part of the main loop in `src/bin/display.rs` (design in
//! `docs/display-ui.md`, section 5.2), moved into its own task. The timing values come from
//! the `ese-ui` crate (`ui/src/buttons.rs`), where they are tested.
//!
//! It reports the PHYSICAL button (left or right), not "next" or "back". Which one is "next"
//! depends on the orientation, and only the main logic knows the orientation.

use embassy_futures::select::{Either, Either3, select, select3};
use embassy_rp::{gpio::Input, mode::Async};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Sender};
use embassy_time::Timer;
use ese_ui::buttons::{BOTH_WINDOW_MS, DEBOUNCE_MS, ROTATE_HOLD_MS, repeat_delay_ms};

/// What the fingers did. `Left` / `Right` come again and again, faster and faster, while the
/// button is held (hold to repeat).
#[derive(Clone, Copy, PartialEq, defmt::Format)]
pub enum Press {
    /// USER1, GPIO 8
    Left,
    /// USER2, GPIO 9
    Right,
    /// Both buttons held for 1 s; comes again every second while they stay held
    BothHeld,
}

/// Waits for the buttons and sends each `Press` into the PRESSES queue.
// `Input<Async>` is a GPIO input pin that can wake a task through its interrupt. `mut`
// because waiting on it changes its interrupt setup.
#[embassy_executor::task]
pub async fn task(
    mut left: Input<'static, Async>,
    mut right: Input<'static, Async>,
    presses: Sender<'static, CriticalSectionRawMutex, Press, 4>,
) {
    // How many steps the currently held button has already done (0 = fresh press).
    let mut repeat_count: u32 = 0;
    loop {
        // Sleep until a button is DOWN (pressed = low level, the pins have pull-ups).
        // `select` waits for whichever of two things happens first, like waiting on two
        // interrupt flags at once. Waiting for the level (not the edge) returns at once
        // if the button is still held, and that gives hold to repeat.
        select(left.wait_for_low(), right.wait_for_low()).await;
        // On a fresh press, give a second finger time to land; while repeating, just debounce.
        let settle = if repeat_count == 0 {
            BOTH_WINDOW_MS
        } else {
            DEBOUNCE_MS
        };
        Timer::after_millis(settle).await;
        // `match` on a tuple checks both pins at once (C: nested if/else).
        match (left.is_low(), right.is_low()) {
            (true, true) => {
                // Both held: report after ROTATE_HOLD_MS, unless a finger is lifted first.
                repeat_count = 0;
                match select3(
                    left.wait_for_high(),
                    right.wait_for_high(),
                    Timer::after_millis(ROTATE_HOLD_MS),
                )
                .await
                {
                    // The timer won: held long enough. If still held, the next loop pass
                    // comes back here and reports again after another ROTATE_HOLD_MS.
                    Either3::Third(_) => presses.send(Press::BothHeld).await,
                    // A finger was lifted early: nothing to report. Wait until BOTH are up,
                    // so the last finger is not counted as a normal press.
                    _ => {
                        left.wait_for_high().await;
                        right.wait_for_high().await;
                        Timer::after_millis(DEBOUNCE_MS).await;
                    }
                }
            }
            // Nothing pressed any more: it was only a bounce.
            (false, false) => repeat_count = 0,
            // Exactly one button: report it, then handle hold to repeat.
            (left_down, _) => {
                let press = if left_down { Press::Left } else { Press::Right };
                presses.send(press).await;
                let delay = repeat_delay_ms(repeat_count);
                // saturating_add = +1, but stops at the maximum instead of overflowing.
                repeat_count = repeat_count.saturating_add(1);
                // `&mut` is a pointer through which we may change the pin (C: Input *button).
                let button = if left_down { &mut left } else { &mut right };
                // Wait until released, or until the repeat delay has passed.
                if let Either::First(_) =
                    select(button.wait_for_high(), Timer::after_millis(delay)).await
                {
                    // Released: let the release bounce settle, start fresh next time.
                    Timer::after_millis(DEBOUNCE_MS).await;
                    repeat_count = 0;
                }
                // Otherwise still held: the next loop pass reports it again.
            }
        }
    }
}
