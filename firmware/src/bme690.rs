//! A minimal driver skeleton for the Bosch BME690 gas sensor.
//!
//! Refer to the datasheet for more info
//! <https://www.bosch-sensortec.com/media/boschsensortec/downloads/datasheets/bst-bme690-ds001.pdf>
//!
//! There are also drivers around for the BME680, which is quite similar.
//! You might get some inspiration from there
//! e.g. <https://github.com/embedded-drivers/embedded-drivers/blob/main/bme680/src/lib.rs>

use defmt::info;
use embassy_time::{Duration, Timer};

/// 7-bit I2C address, SDO is HIGH
pub const ADDRESS: u8 = 0x77;

/// Expected chip ID register (`0xD0`) value
pub const CHIP_ID: u8 = 0x61;

/// Expected Variant ID for the BME690 (reg `0xF0`)
pub const VARIANT_ID: u8 = 0x02;

pub mod regs {
    /// `Chip_Id`
    pub const CHIP_ID: u8 = 0xD0;

    /// `Variant_Id`
    pub const VARIANT_ID: u8 = 0xF0;

    /// `Reset` - write [`super::SOFT_RESET_CMD`] to trigger a soft reset (datasheet 5.3.1.5)
    pub const RESET: u8 = 0xE0;

    /// `Ctrl_hum` - `osrs_h<2:0>` (datasheet 5.3.3.1)
    pub const CTRL_HUM: u8 = 0x72;

    /// `Ctrl_meas` - `osrs_t<7:5>`, `osrs_p<4:2>`, `mode<1:0>` (datasheet 5.3.3.2, 5.3.1.3)
    pub const CTRL_MEAS: u8 = 0x74;

    /// `meas_status [0]` - `new_data<7>`, `gas_measuring<6>`, `measuring<5>` (datasheet 5.3.6)
    pub const MEAS_STATUS_0: u8 = 0x1D;

    /// `temp_msb [0]`, followed by `temp_lsb [0]` (0x23) and `temp_xlsb [0]` (0x24)
    pub const TEMP_MSB_0: u8 = 0x22;

    /// Calibration parameter `par_t1` (LSB at 0xE9, MSB at 0xEA), datasheet Table 13
    pub const PAR_T1_LSB: u8 = 0xE9;

    /// Calibration parameter `par_t2` (LSB at 0x8A, MSB at 0x8B), datasheet Table 13
    pub const PAR_T2_LSB: u8 = 0x8A;

    /// Calibration parameter `par_t3` (0x8C), datasheet Table 13
    pub const PAR_T3: u8 = 0x8C;

    /// `press_msb [0]`, followed by `press_lsb [0]` (0x20), `press_xlsb [0]` (0x21) and then
    /// the temperature registers from 0x22, so one 6-byte read gets both (datasheet 5.3.5.1)
    pub const PRESS_MSB_0: u8 = 0x1F;

    /// First pressure calibration register: `par_p5` LSB. All of `par_p1`..`par_p11` sit in
    /// 0x8E..=0x9F (18 bytes), datasheet Table 14
    pub const PAR_P_START: u8 = 0x8E;
}

/// Value to write to [`regs::RESET`] to trigger a soft reset
pub const SOFT_RESET_CMD: u8 = 0xB6;

/// `new_data` bit in `meas_status`
const NEW_DATA: u8 = 1 << 7;

/// Oversampling setting for temperature / pressure / humidity (`osrs_x<2:0>`)
#[derive(Clone, Copy, Debug, defmt::Format)]
#[repr(u8)]
pub enum Oversampling {
    Skipped = 0b000,
    X1 = 0b001,
    X2 = 0b010,
    X4 = 0b011,
    X8 = 0b100,
    X16 = 0b101,
}

/// Power mode (`mode<1:0>` in `ctrl_meas`)
#[derive(Clone, Copy, Debug, defmt::Format)]
#[repr(u8)]
pub enum Mode {
    Sleep = 0b00,
    Forced = 0b01,
    Parallel = 0b10,
}

/// Temperature calibration parameters read from the sensor's NVM
#[derive(Clone, Copy, Debug, Default, defmt::Format)]
pub struct TempCalibration {
    pub par_t1: u16,
    pub par_t2: i16,
    pub par_t3: i8,
}

impl TempCalibration {
    /// Compensate a raw 20 bit temperature ADC value.
    ///
    /// Returns the temperature in 1/100 °C, e.g. `2345` = 23.45 °C.
    /// Integer formula from the datasheet, section "Temperature measurement".
    pub fn compensate(&self, temp_adc: u32) -> i32 {
        let temp_adc = (temp_adc as i64) << 4;
        let partial_data1 = temp_adc - 256 * self.par_t1 as i64;
        let partial_data2 = partial_data1 * self.par_t2 as i64;
        let partial_data3 = partial_data1 * partial_data1;
        let partial_data4 = partial_data3 * self.par_t3 as i64;
        let partial_data5 = partial_data2 * 262_144 + partial_data4;
        let partial_data6 = partial_data5 / 4_294_967_296;
        ((partial_data6 * 25) / 16_384) as i32
    }

    /// Floating point formula from the datasheet, section "Temperature measurement".
    ///
    /// Returns the temperature in °C. The pressure formula needs it as `t_lin`.
    pub fn t_lin(&self, temp_adc: u32) -> f64 {
        let temp_adc = temp_adc as f64 * 16.0;
        let partial_data1 = temp_adc - self.par_t1 as f64 * 256.0;
        let partial_data2 = partial_data1 * self.par_t2 as f64 / 1_073_741_824.0; // 2^30
        partial_data2 + partial_data1 * partial_data1 * (self.par_t3 as f64 / 281_474_976_710_656.0) // 2^48
    }
}

/// Pressure calibration parameters read from the sensor's NVM.
///
/// Types as in Bosch's BME690 sensor API (`struct bme69x_calib_data`); the datasheet does not
/// say which ones are signed.
#[derive(Clone, Copy, Debug, Default, defmt::Format)]
pub struct PressCalibration {
    pub par_p1: u16,
    pub par_p2: u16,
    pub par_p3: i8,
    pub par_p4: i8,
    pub par_p5: i16,
    pub par_p6: i16,
    pub par_p7: i8,
    pub par_p8: i8,
    pub par_p9: i16,
    pub par_p10: i8,
    pub par_p11: i8,
}

impl PressCalibration {
    /// Compensate a raw 20 bit pressure ADC value, using the temperature `t_lin` in °C.
    ///
    /// Returns the pressure in Pa. Floating point formula from the datasheet, section
    /// "Pressure measurement". The datasheet's integer version has unclear operator
    /// precedence in two lines, so this one uses `f64`.
    pub fn compensate(&self, press_adc: u32, t_lin: f64) -> f64 {
        let press_adc = press_adc as f64 * 16.0;
        let t2 = t_lin * t_lin;
        let t3 = t2 * t_lin;

        let partial_out1 = self.par_p1 as f64 * 8.0
            + self.par_p2 as f64 / 64.0 * t_lin
            + self.par_p3 as f64 / 256.0 * t2
            + self.par_p4 as f64 / 32_768.0 * t3;

        let partial_out2 = press_adc
            * ((self.par_p5 as f64 - 16_384.0) / 1_048_576.0 // 2^14, 2^20
                + (self.par_p6 as f64 - 16_384.0) / 536_870_912.0 * t_lin // 2^29
                + self.par_p7 as f64 / 4_294_967_296.0 * t2 // 2^32
                + self.par_p8 as f64 / 137_438_953_472.0 * t3); // 2^37

        let press_adc2 = press_adc * press_adc;
        let partial_data2 = self.par_p9 as f64 / 281_474_976_710_656.0 // 2^48
            + self.par_p10 as f64 / 281_474_976_710_656.0 * t_lin;
        let partial_data4 = press_adc2 * partial_data2
            + press_adc2 * press_adc * self.par_p11 as f64 / 36_893_488_147_419_103_232.0; // 2^65

        partial_out1 + partial_out2 + partial_data4
    }
}

/// BME690 driver
pub struct BME690<I2C: embedded_hal_async::i2c::I2c> {
    i2c: I2C,
    temp_calib: TempCalibration,
    press_calib: PressCalibration,
}

impl<I2C: embedded_hal_async::i2c::I2c> BME690<I2C> {
    /// Create a driver for the BME690 sensor
    ///
    /// This does not configure anything on the sensor. Call [`Self::init`] before measuring.
    pub fn new(i2c: I2C) -> Self {
        Self {
            i2c,
            temp_calib: TempCalibration::default(),
            press_calib: PressCalibration::default(),
        }
    }

    /// Check the chip identity, soft-reset the sensor and read the calibration data.
    pub async fn init(&mut self) {
        info!("Read CHIP_ID");
        // To read a register, we need to do a write_read, i.e., first write
        // the address of the register we want to read and then read from the bus.
        // There is a conveniece method for this in embedded-hal
        let chip_id = self.read_reg(regs::CHIP_ID).await.unwrap();
        defmt::assert_eq!(chip_id, CHIP_ID, "Chip ID should match");

        info!("Read VARIANT_ID");
        let variant_id = self.read_reg(regs::VARIANT_ID).await.unwrap();
        defmt::assert_eq!(variant_id, VARIANT_ID, "Variant ID should match");

        info!("CHIP_ID and VARIANT_ID match!");

        info!("Soft reset");
        self.write_reg(regs::RESET, SOFT_RESET_CMD).await.unwrap();
        // Start-up time (t_startup) is 2 ms, give it a bit more
        Timer::after(Duration::from_millis(5)).await;

        self.temp_calib = self.read_temp_calibration().await.unwrap();
        info!("Temperature calibration: {}", self.temp_calib);

        self.press_calib = self.read_press_calibration().await.unwrap();
        info!("Pressure calibration: {}", self.press_calib);
    }

    /// Temperature calibration parameters read during [`Self::init`]
    pub fn temp_calibration(&self) -> TempCalibration {
        self.temp_calib
    }

    /// Trigger a single forced-mode measurement and return the temperature in 1/100 °C
    /// (e.g. `2345` = 23.45 °C).
    ///
    /// Only temperature is measured (pressure and humidity are skipped, gas is not enabled).
    pub async fn read_temperature(&mut self) -> Result<i32, I2C::Error> {
        // Humidity skipped. Datasheet recommends writing ctrl_hum before ctrl_meas.
        self.write_reg(regs::CTRL_HUM, Oversampling::Skipped as u8)
            .await?;

        // osrs_t = 2x, osrs_p = skipped, mode = forced -> starts the measurement
        let ctrl_meas = ((Oversampling::X2 as u8) << 5)
            | ((Oversampling::Skipped as u8) << 2)
            | Mode::Forced as u8;
        self.write_reg(regs::CTRL_MEAS, ctrl_meas).await?;

        // Wait until the new data flag is set
        loop {
            Timer::after(Duration::from_millis(2)).await;
            let status = self.read_reg(regs::MEAS_STATUS_0).await?;
            if status & NEW_DATA != 0 {
                break;
            }
        }

        let temp_adc = self.read_raw_temperature().await?;
        Ok(self.temp_calib.compensate(temp_adc))
    }

    /// Trigger a single forced-mode measurement and return the pressure in Pa.
    ///
    /// Pressure uses the highest oversampling (lowest noise, about 1.3 Pa RMS per the
    /// datasheet); temperature is measured once because the pressure formula needs it.
    /// Humidity and gas are skipped.
    pub async fn read_pressure(&mut self) -> Result<f64, I2C::Error> {
        self.write_reg(regs::CTRL_HUM, Oversampling::Skipped as u8)
            .await?;

        // osrs_t = 1x, osrs_p = 16x, mode = forced -> starts the measurement
        let ctrl_meas =
            ((Oversampling::X1 as u8) << 5) | ((Oversampling::X16 as u8) << 2) | Mode::Forced as u8;
        self.write_reg(regs::CTRL_MEAS, ctrl_meas).await?;

        // Wait until the new data flag is set
        loop {
            Timer::after(Duration::from_millis(2)).await;
            let status = self.read_reg(regs::MEAS_STATUS_0).await?;
            if status & NEW_DATA != 0 {
                break;
            }
        }

        // press_msb, press_lsb, press_xlsb, temp_msb, temp_lsb, temp_xlsb
        let mut buf = [0u8; 6];
        self.i2c
            .write_read(ADDRESS, &[regs::PRESS_MSB_0], &mut buf)
            .await?;
        let press_adc = ((buf[0] as u32) << 12) | ((buf[1] as u32) << 4) | ((buf[2] as u32) >> 4);
        let temp_adc = ((buf[3] as u32) << 12) | ((buf[4] as u32) << 4) | ((buf[5] as u32) >> 4);

        let t_lin = self.temp_calib.t_lin(temp_adc);
        Ok(self.press_calib.compensate(press_adc, t_lin))
    }

    /// Read the raw 20 bit temperature ADC value of field 0
    pub async fn read_raw_temperature(&mut self) -> Result<u32, I2C::Error> {
        let mut buf = [0u8; 3];
        self.i2c
            .write_read(ADDRESS, &[regs::TEMP_MSB_0], &mut buf)
            .await?;
        // msb<19:12>, lsb<11:4>, xlsb<7:4> -> <3:0>
        Ok(((buf[0] as u32) << 12) | ((buf[1] as u32) << 4) | ((buf[2] as u32) >> 4))
    }

    async fn read_temp_calibration(&mut self) -> Result<TempCalibration, I2C::Error> {
        let mut t1 = [0u8; 2];
        self.i2c
            .write_read(ADDRESS, &[regs::PAR_T1_LSB], &mut t1)
            .await?;

        // par_t2 (0x8A/0x8B) and par_t3 (0x8C) are consecutive
        let mut t2_t3 = [0u8; 3];
        self.i2c
            .write_read(ADDRESS, &[regs::PAR_T2_LSB], &mut t2_t3)
            .await?;

        Ok(TempCalibration {
            par_t1: u16::from_le_bytes(t1),
            par_t2: i16::from_le_bytes([t2_t3[0], t2_t3[1]]),
            par_t3: t2_t3[2] as i8,
        })
    }

    async fn read_press_calibration(&mut self) -> Result<PressCalibration, I2C::Error> {
        // 0x8E..=0x9F in one read; index = register address - 0x8E
        let mut c = [0u8; 18];
        self.i2c
            .write_read(ADDRESS, &[regs::PAR_P_START], &mut c)
            .await?;

        Ok(PressCalibration {
            par_p5: i16::from_le_bytes([c[0], c[1]]),   // 0x8E/0x8F
            par_p6: i16::from_le_bytes([c[2], c[3]]),   // 0x90/0x91
            par_p7: c[4] as i8,                         // 0x92
            par_p8: c[5] as i8,                         // 0x93
            par_p1: u16::from_le_bytes([c[6], c[7]]),   // 0x94/0x95
            par_p2: u16::from_le_bytes([c[8], c[9]]),   // 0x96/0x97
            par_p3: c[10] as i8,                        // 0x98
            par_p4: c[11] as i8,                        // 0x99
            par_p9: i16::from_le_bytes([c[14], c[15]]), // 0x9C/0x9D
            par_p10: c[16] as i8,                       // 0x9E
            par_p11: c[17] as i8,                       // 0x9F
        })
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
