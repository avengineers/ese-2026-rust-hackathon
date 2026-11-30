//! Hardware-independent UI logic for the ESE 2026 board.
//!
//! Everything in here is plain logic: no pins, no I2C, no timers. That has two benefits:
//! - the firmware (`src/bin/display.rs`) stays short and only does the hardware parts
//! - the logic can be unit-tested on a laptop:
//!   `cargo test` (run in this `ui/` folder)
//!
//! C comparison: like putting your state machine and helper functions in a separate
//! `ui.c` that doesn't include any HAL header, so you can compile it with GCC on the PC
//! and test it there.
//!
//! See `firmware/docs/display-ui.md` for the design and architecture.

// No standard library on the microcontroller. In tests (on the laptop) we have `std`,
// which gives us `String`, `format!` etc. for convenient checks.
// Implements: NFR-1, NFR-3
#![cfg_attr(not(test), no_std)]

pub mod air_quality;
pub mod bar;
pub mod buttons;
pub mod format;
pub mod orientation;
pub mod rating;
pub mod screen;
