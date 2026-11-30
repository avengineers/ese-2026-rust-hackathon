//! Sensor task: owns the BME690 and sends one full measurement (temperature, humidity,
//! pressure and gas) to the main logic once per second.
//!
//! The up-and-down gesture that used the pressure is switched off: it was not reliable
//! (see docs/app.md). Its code is in git history, commit 0a20094 (`pressure.rs`,
//! `orientation.rs`).

use embassy_rp::{i2c::I2c, mode::Async};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Sender};
use embassy_time::{Duration, Ticker};
use ese_ui::buttons::REFRESH_MS;

use defmt::{info, warn};
use ese_2026_firmware::bme690::{BME690, Heater, Measurement};

/// Sends one measurement per second into the MEASUREMENTS queue (`None` if it failed).
// `#[embassy_executor::task]` turns this function into a task that main can start. The task
// owns the BME690 driver (no other code can reach it) and the sending end of the queue.
// `'static` means the value lives for the whole program, which a task needs because it
// never ends.
#[embassy_executor::task]
pub async fn task(
    mut sensor: BME690<I2c<'static, Async>>,
    measurements: Sender<'static, CriticalSectionRawMutex, Option<Measurement>, 4>,
) {
    sensor.init().await.unwrap();
    // A Ticker wakes up at fixed times, so the period does not drift by the time the code
    // takes (unlike a delay at the end of the loop). REFRESH_MS (1 s) is the screen refresh
    // time from the ese-ui crate.
    let mut ticker = Ticker::every(Duration::from_millis(REFRESH_MS));
    loop {
        ticker.next().await;
        // One forced-mode measurement with the gas heater on gives all values, about 150 ms.
        // measure() returns Ok(measurement) or Err(error), like a C function that returns a
        // status code plus an output parameter. `.ok()` turns that into Some / None.
        let measurement = sensor.measure(Some(Heater::DEFAULT)).await.ok();
        // `if let Some(m) = x` runs the block only when there is a value (C: if (x != NULL)).
        if let Some(m) = measurement {
            // For the live plot: `cargo run --release --bin app | uv run ../tools/plot_pressure.py`
            info!("P {}", m.pressure_pa);
        } else {
            warn!("measurement failed");
        }
        // Waits only if the MEASUREMENTS queue is full (main logic is behind).
        measurements.send(measurement).await;
    }
}
