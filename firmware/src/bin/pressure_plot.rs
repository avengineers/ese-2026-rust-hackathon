//! Streams the BME690 pressure as fast as the sensor allows, one log line per value.
//!
//! Plot it live on the laptop with
//! `cargo run --release --bin pressure_plot | uv run ../tools/plot_pressure.py`.
//! The plot script looks for lines like `P 101325.42` in the log.

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_rp::{bind_interrupts, i2c, peripherals::I2C0};

use ese_2026_firmware::bme690;

use defmt::*;
use defmt_rtt as _;
use panic_probe as _;

bind_interrupts!(struct Irqs {
    I2C0_IRQ => i2c::InterruptHandler<I2C0>;
});

#[embassy_executor::main(
    executor = "embassy_rp::executor::Executor",
    entry = "cortex_m_rt::entry"
)]
async fn main(_spawner: Spawner) {
    let p = embassy_rp::init(Default::default());

    // Same wiring as gas_sensor.rs: BME690 on I2C0, SDA = GPIO 4, SCL = GPIO 5
    let i2c = i2c::I2c::new(p.I2C0, p.PIN_5, p.PIN_4, Irqs, i2c::Config::default());

    let mut bme = bme690::BME690::new(i2c);
    bme.init().await.unwrap();

    // No delay: each read_pressure() waits for the sensor to finish one measurement, so the
    // loop runs as fast as the sensor measures.
    loop {
        let pressure = bme.measure(None).await.unwrap().pressure_pa;
        info!("P {}", pressure);
    }
}
