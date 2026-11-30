//! Pressure signal chain: reads the BME690, averages, and reports slow up and down moves.
//! Same method as `tools/plot_pressure.py`, see docs/app.md.
//!
//! Why pressure: air pressure drops about 12 Pa per metre of height, so lifting the board by
//! 30 cm changes it by about 4 Pa. That is visible once the sensor noise is averaged out.

use defmt::{info, warn};
use embassy_rp::{i2c::I2c, mode::Async};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Sender};
use embassy_time::{Duration, Ticker};

use ese_2026_firmware::bme690::BME690;

// `const` is like `#define`, but with a type.
// One reading every 50 ms = 20 readings per second. Fast enough for a hand move of about
// one second, slow enough to keep the I2C bus mostly free.
const PERIOD: Duration = Duration::from_millis(50);
// Moving average over 0.5 s (10 readings) to remove sensor noise, compared with the average
// 1 s ago (20 readings back). A hand move lasts about a second, so 1 s sees most of it.
const AVERAGE_N: usize = 10;
const LAG_N: usize = 20;
// 3 Pa is about 25 cm. A move starts above START_PA and ends below END_PA. The gap between
// the two (hysteresis, like a Schmitt trigger) stops noise near the limit from starting and
// ending the same move many times.
const START_PA: f64 = 3.0;
const END_PA: f64 = 1.0;

// `enum` like in C, but the compiler forces every `match` to handle every value.
// `derive` generates code for the type: Clone/Copy = it can be copied like a plain C struct,
// PartialEq = `==` works, defmt::Format = it can be printed in the log.
// `pub` = visible to other modules, like a declaration in the header.
#[derive(Clone, Copy, PartialEq, defmt::Format)]
pub enum Move {
    Up,
    Down,
}

/// Sends one `Move` when a move has ended.
// `#[embassy_executor::task]` turns this function into a task that main can start. The task
// owns the BME690 driver (no other code can reach it) and the sending end of the queue.
// `'static` means the value lives for the whole program, which a task needs because it
// never ends.
#[embassy_executor::task]
pub async fn task(
    mut sensor: BME690<I2c<'static, Async>>,
    moves: Sender<'static, CriticalSectionRawMutex, Move, 4>,
) {
    sensor.init().await.unwrap();
    // Two ring buffers: the last raw readings for the average, and the last averages to look
    // 1 s back. `[0.0f64; N]` is `double raw[N] = {0}`. Index = readings modulo size.
    // `averages` has one extra slot so that "now" and "1 s ago" never share a slot.
    let mut raw = [0.0f64; AVERAGE_N];
    let mut averages = [0.0f64; LAG_N + 1];
    let mut readings = 0usize;
    // State of the move detector. `Option` is "a value or nothing", like a pointer that may
    // be NULL, but the compiler makes you check: None = still, Some(Up/Down) = moving.
    let mut moving: Option<Move> = None;
    // A Ticker wakes up at fixed times, so the period does not drift by the time the code
    // takes (unlike a delay at the end of the loop).
    let mut ticker = Ticker::every(PERIOD);
    loop {
        ticker.next().await;
        // read_pressure() returns Ok(value) or Err(error). `let Ok(x) = ... else` takes the
        // value, or runs the else block on an error. One bad reading is skipped, not fatal.
        let Ok(measurement) = sensor.measure(None).await else {
            warn!("pressure read failed");
            continue;
        };
        raw[readings % AVERAGE_N] = measurement.pressure_pa as f64;
        readings += 1;
        // In the first 0.5 s the buffer is not full yet, so average only what is there.
        let filled = readings.min(AVERAGE_N);
        let average = raw[..filled].iter().sum::<f64>() / filled as f64;
        averages[readings % (LAG_N + 1)] = average;
        if readings <= LAG_N {
            continue; // less than 1 s of history, nothing to compare with yet
        }
        // Change over the last second. Comparing two averages, not two raw readings, removes
        // the noise; comparing over 1 s ignores the slow drift of the weather.
        let change = average - averages[(readings - LAG_N) % (LAG_N + 1)];
        // `match` is a switch that can also test conditions (`if ...` after a case).
        // `_ => {}` is `default: break;`.
        match moving {
            // Still, and a big change: a move starts. Pressure falls when the board goes up.
            None if change.abs() > START_PA => {
                moving = Some(if change < 0.0 { Move::Up } else { Move::Down });
            }
            // Moving, and the change is small again: the move has ended. Report it now and
            // not at the start, so the orientation task gets one event per finished move.
            Some(current_move) if change.abs() < END_PA => {
                info!("move {}", current_move);
                moves.send(current_move).await;
                moving = None;
            }
            _ => {}
        }
    }
}
