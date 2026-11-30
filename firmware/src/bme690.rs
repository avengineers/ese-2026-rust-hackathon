//! A minimal driver for the Bosch BME690 gas sensor.
//!
//! Refer to the datasheet for more info
//! <https://www.bosch-sensortec.com/media/boschsensortec/downloads/datasheets/bst-bme690-ds001.pdf>
//!
//! There are also drivers around for the BME680, which is quite similar.
//! You might get some inspiration from there
//! e.g. <https://github.com/embedded-drivers/embedded-drivers/blob/main/bme680/src/lib.rs>
//!
//! The register I/O lives here. Calibration parsing, the compensation formulas and the
//! register sequence of a measurement live in the crate `bme690-compensation`, whose tests
//! run on the host (see its entry in this crate's `Cargo.toml`).

use bme690_compensation::{COEFF1_ADDR, COEFF2_ADDR, COEFF3_ADDR, FIELD_LEN, RawData};
pub use bme690_compensation::{Calibration, Heater, Measurement, Oversampling, Settings};
use defmt::info;
use embassy_time::{Duration, Instant, Timer};

/// 7-bit I2C address, SDO is HIGH
pub const ADDRESS: u8 = 0x77;

/// Expected chip ID register (`0xD0`) value
pub const CHIP_ID: u8 = 0x61;

/// Expected Variant ID for the BME690 (reg `0xF0`)
pub const VARIANT_ID: u8 = 0x02;

pub mod regs {
    pub use bme690_compensation::regs::*;

    /// `Chip_Id`
    pub const CHIP_ID: u8 = 0xD0;

    /// `Variant_Id`
    pub const VARIANT_ID: u8 = 0xF0;

    /// `Reset` - write [`super::SOFT_RESET_CMD`] to trigger a soft reset (datasheet 5.3.1.5)
    pub const RESET: u8 = 0xE0;

    /// `meas_status [0]` - `new_data<7>`, `gas_measuring<6>`, `measuring<5>` (datasheet 5.3.6).
    /// Field 0 runs from here to `gas_r_lsb [0]` (0x2D); forced mode only uses field 0.
    pub const MEAS_STATUS_0: u8 = 0x1D;
}

/// Value to write to [`regs::RESET`] to trigger a soft reset
pub const SOFT_RESET_CMD: u8 = 0xB6;

/// How long to keep polling once the expected measurement time has passed
const MEASUREMENT_TIMEOUT: Duration = Duration::from_millis(500);

/// Poll interval once the expected measurement time has passed
const POLL_INTERVAL: Duration = Duration::from_millis(5);

/// What can go wrong talking to the sensor
#[derive(Debug, defmt::Format)]
pub enum Error<E> {
    /// The I2C bus reported an error
    I2c(E),
    /// The sensor did not finish a measurement in time
    Timeout,
}

impl<E> From<E> for Error<E> {
    fn from(e: E) -> Self {
        Error::I2c(e)
    }
}

/// BME690 driver
pub struct BME690<I2C: embedded_hal_async::i2c::I2c> {
    i2c: I2C,
    calibration: Calibration,
    settings: Settings,
    /// Ambient temperature for the heater calculation: the last measured one, 25 °C before
    ambient_celsius: i8,
}

impl<I2C: embedded_hal_async::i2c::I2c> BME690<I2C> {
    /// Create a driver for the BME690 sensor, with the oversampling of
    /// [`Settings::DEFAULT`]
    ///
    /// This does not configure anything on the sensor. Call [`Self::init`] before measuring.
    pub fn new(i2c: I2C) -> Self {
        Self {
            i2c,
            calibration: Calibration::default(),
            settings: Settings::DEFAULT,
            ambient_celsius: 25,
        }
    }

    /// Check the chip identity, soft-reset the sensor and read the calibration data.
    pub async fn init(&mut self) -> Result<(), I2C::Error> {
        info!("Read CHIP_ID");
        // To read a register, we need to do a write_read, i.e., first write
        // the address of the register we want to read and then read from the bus.
        // There is a conveniece method for this in embedded-hal
        let chip_id = self.read_reg(regs::CHIP_ID).await?;
        defmt::assert_eq!(chip_id, CHIP_ID, "Chip ID should match");

        info!("Read VARIANT_ID");
        let variant_id = self.read_reg(regs::VARIANT_ID).await?;
        defmt::assert_eq!(variant_id, VARIANT_ID, "Variant ID should match");

        info!("CHIP_ID and VARIANT_ID match!");

        info!("Soft reset");
        self.write_reg(regs::RESET, SOFT_RESET_CMD).await?;
        // Start-up time (t_startup) is 2 ms, give it a bit more
        Timer::after(Duration::from_millis(5)).await;

        self.calibration = self.read_calibration().await?;
        info!("Calibration: {}", self.calibration);
        Ok(())
    }

    /// Calibration parameters read during [`Self::init`]
    pub fn calibration(&self) -> Calibration {
        self.calibration
    }

    /// Change the oversampling used by the next measurements
    pub fn set_settings(&mut self, settings: Settings) {
        self.settings = settings;
    }

    /// Trigger a single forced-mode measurement and return all compensated values.
    ///
    /// Temperature, pressure and humidity are always measured. With a `heater`, the hot
    /// plate is heated as given and the gas resistance is measured too; without one,
    /// [`Measurement::gas_resistance_ohm`] is `None`.
    pub async fn measure(
        &mut self,
        heater: Option<Heater>,
    ) -> Result<Measurement, Error<I2C::Error>> {
        let writes =
            self.calibration
                .forced_mode_writes(&self.settings, heater, self.ambient_celsius);
        for &(reg, value) in writes.as_slice() {
            self.write_reg(reg, value).await?;
        }

        // Wait as long as the measurement takes, then poll for the result
        let heating_ms = heater.map_or(0, |h| h.duration_ms);
        let expected = Duration::from_micros(self.settings.measurement_duration_us().into())
            + Duration::from_millis(heating_ms.into());
        Timer::after(expected).await;

        let raw = self.wait_for_field_0(MEASUREMENT_TIMEOUT).await?;
        let measurement = self.calibration.compensate(&raw);
        self.ambient_celsius = (measurement.temperature_centi_celsius / 100).clamp(-128, 127) as i8;
        Ok(measurement)
    }

    /// Read field 0 until it holds new data, then return it.
    ///
    /// The whole field is read in one burst: the sensor shadows its data registers, so a
    /// burst read never mixes two measurements.
    async fn wait_for_field_0(&mut self, timeout: Duration) -> Result<RawData, Error<I2C::Error>> {
        let deadline = Instant::now() + timeout;
        loop {
            let mut field = [0u8; FIELD_LEN];
            self.i2c
                .write_read(ADDRESS, &[regs::MEAS_STATUS_0], &mut field)
                .await?;
            let raw = RawData::from_field(&field);
            if raw.new_data {
                return Ok(raw);
            }
            if Instant::now() > deadline {
                return Err(Error::Timeout);
            }
            Timer::after(POLL_INTERVAL).await;
        }
    }

    /// Read the three calibration blocks (datasheet tables 13 to 16; block boundaries as in
    /// Bosch's BME69x API).
    async fn read_calibration(&mut self) -> Result<Calibration, I2C::Error> {
        let mut c1 = [0u8; 23];
        self.i2c
            .write_read(ADDRESS, &[COEFF1_ADDR], &mut c1)
            .await?;
        let mut c2 = [0u8; 14];
        self.i2c
            .write_read(ADDRESS, &[COEFF2_ADDR], &mut c2)
            .await?;
        let mut c3 = [0u8; 5];
        self.i2c
            .write_read(ADDRESS, &[COEFF3_ADDR], &mut c3)
            .await?;
        Ok(Calibration::from_registers(&c1, &c2, &c3))
    }

    async fn read_reg(&mut self, reg: u8) -> Result<u8, I2C::Error> {
        let mut buf = [0u8; 1];
        self.i2c.write_read(ADDRESS, &[reg], &mut buf).await?;
        Ok(buf[0])
    }

    async fn write_reg(&mut self, reg: u8, value: u8) -> Result<(), I2C::Error> {
        self.i2c.write(ADDRESS, &[reg, value]).await
    }
}
