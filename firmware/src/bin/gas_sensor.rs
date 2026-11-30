//! Reads all values of the BME690 gas sensor once per second and logs them

#![no_std]
#![no_main]

use embassy_executor::Spawner;
use embassy_rp::{bind_interrupts, i2c, peripherals::I2C0};
use embassy_time::Timer;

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

    let sda = p.PIN_4;
    let scl = p.PIN_5;

    info!("set up i2c");
    let i2c = i2c::I2c::new(p.I2C0, scl, sda, Irqs, i2c::Config::default());

    let mut bme = bme690::BME690::new(i2c);
    bme.init().await.unwrap();

    loop {
        let m = bme.measure(Some(bme690::Heater::DEFAULT)).await.unwrap();
        let t = m.temperature_centi_celsius;
        info!(
            "Temperature: {}.{:02} degC, pressure: {}.{:02} hPa, humidity: {}.{:03} %",
            t / 100,
            (t % 100).abs(),
            m.pressure_pa / 100,
            m.pressure_pa % 100,
            m.humidity_milli_percent / 1000,
            m.humidity_milli_percent % 1000,
        );
        match m.gas_resistance_ohm {
            Some(r) => info!("Gas resistance: {} Ohm", r),
            None => warn!("No valid gas measurement (heater not stable?)"),
        }
        Timer::after_secs(1).await;
    }
}
