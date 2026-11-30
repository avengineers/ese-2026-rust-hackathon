//! Sensor task: owns the BME690. Runs the pressure signal chain (slow up and down moves) and
//! sends the values for the screens to the main logic once per second.
//! The move detection uses the same method as `tools/plot_pressure.py`, see docs/app.md.
//!
//! Why pressure: air pressure drops about 12 Pa per metre of height, so lifting the board by
//! 30 cm changes it by about 4 Pa. That is visible once the sensor noise is averaged out.
//!
//! Why one task for both jobs: there is one sensor on one I2C bus, so exactly one task may
//! talk to it. In C you would also have one driver module that serves both users.

use defmt::{info, warn};
use embassy_rp::{i2c::I2c, mode::Async};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Sender};
use embassy_time::{Duration, Ticker};
use ese_ui::buttons::REFRESH_MS;

use ese_2026_firmware::bme690::{BME690, Heater, Measurement};

// `const` is like `#define`, but with a type.
// One reading every 50 ms = 20 readings per second. Fast enough for a hand move of about
// one second. One reading without the gas heater takes about 45 ms, so 50 ms is close to
// the fastest the sensor can do.
const PERIOD_MS: u64 = 50;
// Every 20th reading (once per second, the screen refresh time from the display UI) goes to
// the main logic for the screens.
const REFRESH_EVERY: usize = (REFRESH_MS / PERIOD_MS) as usize;
// Every 60th reading (every 3 s) is one with the gas heater on (300 degC for 100 ms). Why not
// more often: the heater warms the sensor by about 1 degC, and for about 0.7 s after that the
// pressure is off by up to 30 Pa, which looks like a move. Bosch's own BSEC library also reads
// gas every 3 s in its low-power mode.
const GAS_EVERY: usize = 3 * REFRESH_EVERY;
// How many readings the move detection ignores after a gas reading: 0.8 s, a bit longer than
// the disturbance seen on the board. The detector is frozen, not reset: a real move that goes
// on after the pause still shows up against the average from before.
const FREEZE_N: usize = 16;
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

/// Sends one `Move` into the MOVES queue when a move has ended, and one measurement per
/// second into the MEASUREMENTS queue (`None` if that measurement failed). The gas value in
/// it is the one from the last gas reading.
// `#[embassy_executor::task]` turns this function into a task that main can start. The task
// owns the BME690 driver (no other code can reach it) and the sending ends of two queues.
// `'static` means the value lives for the whole program, which a task needs because it
// never ends.
#[embassy_executor::task]
pub async fn task(
    mut sensor: BME690<I2c<'static, Async>>,
    moves: Sender<'static, CriticalSectionRawMutex, Move, 4>,
    measurements: Sender<'static, CriticalSectionRawMutex, Option<Measurement>, 4>,
) {
    sensor.init().await.unwrap();
    // Two ring buffers: the last raw readings for the average, and the last averages to look
    // 1 s back. `[0.0f64; N]` is `double raw[N] = {0}`. Index = readings modulo size.
    // `averages` has one extra slot so that "now" and "1 s ago" never share a slot.
    let mut raw = [0.0f64; AVERAGE_N];
    let mut averages = [0.0f64; LAG_N + 1];
    let mut readings = 0usize;
    // Readings since start, for the timing of screen values and gas readings.
    let mut tick = 0usize;
    // How many more readings the move detection ignores (after a gas reading).
    let mut frozen = 0usize;
    // Gas resistance from the last gas reading, shown until the next one.
    let mut last_gas: Option<u32> = None;
    // State of the move detector. `Option` is "a value or nothing", like a pointer that may
    // be NULL, but the compiler makes you check: None = still, Some(Up/Down) = moving.
    let mut moving: Option<Move> = None;
    // A Ticker wakes up at fixed times, so the period does not drift by the time the code
    // takes (unlike a delay at the end of the loop).
    let mut ticker = Ticker::every(Duration::from_millis(PERIOD_MS));
    loop {
        ticker.next().await;
        // The first reading (tick = 0) has gas and goes to the screen, so the screen has
        // values at once.
        let gas_now = tick % GAS_EVERY == 0;
        let refresh_now = tick % REFRESH_EVERY == 0;
        tick += 1;
        // `if` is an expression in Rust: it gives a value, like `a ? b : c` in C.
        let heater = if gas_now { Some(Heater::DEFAULT) } else { None };
        // measure() returns Ok(measurement) or Err(error), like a C function that returns a
        // status code plus an output parameter. `.ok()` turns that into Some / None.
        let mut measurement = sensor.measure(heater).await.ok();
        // `if let Some(m) = &mut x` runs the block only when there is a value, and `m` is a
        // pointer to it (C: if (x != NULL) { ... }).
        if let Some(m) = &mut measurement {
            if gas_now {
                last_gas = m.gas_resistance_ohm;
            } else {
                m.gas_resistance_ohm = last_gas;
            }
        }
        if refresh_now {
            // Waits only if the MEASUREMENTS queue is full (main logic is behind).
            measurements.send(measurement).await;
        }
        // `let Some(x) = ... else` takes the value, or runs the else block when it is None.
        // One failed reading is skipped, not fatal.
        let Some(measurement) = measurement else {
            warn!("measurement failed");
            continue;
        };
        // After a gas reading, pause the move detection while the heat disturbs the pressure.
        if gas_now {
            frozen = FREEZE_N;
            continue;
        }
        if frozen > 0 {
            frozen -= 1;
            continue;
        }
        // One log line per reading that goes into the move detection, for the live plot:
        // `cargo run --release --bin app | uv run ../tools/plot_pressure.py`
        info!("P {}", measurement.pressure_pa);
        // `as f64` is a type cast, like `(double)x` in C. The sensor gives whole pascals;
        // the average gives the fractions back.
        raw[readings % AVERAGE_N] = measurement.pressure_pa as f64;
        readings += 1;
        // In the first 0.5 s the buffer is not full yet, so average only what is there.
        let filled = readings.min(AVERAGE_N);
        let average = raw[..filled].iter().sum::<f64>() / filled as f64;
        averages[readings % (LAG_N + 1)] = average;
        if readings <= LAG_N + AVERAGE_N {
            // The average from 1 s ago must be a full one (10 readings), else the first
            // averages, built from only a few readings, look like a move.
            continue;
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
