//! Calibration parsing, integer compensation and the forced-mode register sequence for the
//! Bosch BME690: pure functions without I/O, so they run in host tests.
//!
//! The formulas follow the datasheet (BST-BME690-DS001-04, chapter 3.6) and Bosch's
//! integer implementation in <https://github.com/boschsensortec/BME690_SensorAPI> (v1.1.0).
//! Deliberate differences from that C code, each following the datasheet's intent:
//! - Every intermediate is signed. Bosch mixes in unsigned literals (`/ 1000U`, `* 1048576UL`,
//!   `/ 1024UL`), which turns negative calibration values or intermediates into huge numbers.
//! - `pressure_adc * pressure_adc` is computed wide; Bosch multiplies two `uint32_t`, which
//!   wraps. The datasheet squares an `int64_t`.
//! - Pressure is computed in `i128`: `adc * partial_data4` exceeds `i64` near the top of the
//!   ADC range.
//! - Humidity is returned in 1/1000 %. Bosch returns 1/1024 % (the datasheet's Q22.10), though
//!   its struct comment says "x1000".

#![cfg_attr(not(test), no_std)]

/// Control registers written for a forced-mode measurement (datasheet 5.2)
pub mod regs {
    /// `Ctrl_hum` - `osrs_h<2:0>`
    pub const CTRL_HUM: u8 = 0x72;
    /// `Ctrl_meas` - `osrs_t<7:5>`, `osrs_p<4:2>`, `mode<1:0>`
    pub const CTRL_MEAS: u8 = 0x74;
    /// `Ctrl_gas_1` - `run_gas<5>`, `nb_conv<3:0>`
    pub const CTRL_GAS_1: u8 = 0x71;
    /// `res_heat_0` - target heater resistance of heater step 0
    pub const RES_HEAT_0: u8 = 0x5A;
    /// `gas_wait_0` - heater-on time of heater step 0
    pub const GAS_WAIT_0: u8 = 0x64;
}

/// `run_gas` bit in `ctrl_gas_1` (datasheet 5.3.4.7; Bosch `BME69X_RUN_GAS_POS` = 5)
const RUN_GAS: u8 = 1 << 5;

/// `mode<1:0>` value for forced mode
const MODE_FORCED: u8 = 0b01;

/// Oversampling setting for temperature / pressure / humidity (`osrs_x<2:0>`)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
#[repr(u8)]
pub enum Oversampling {
    Skipped = 0b000,
    X1 = 0b001,
    X2 = 0b010,
    X4 = 0b011,
    X8 = 0b100,
    X16 = 0b101,
}

impl Oversampling {
    /// Number of conversions the setting takes
    fn cycles(self) -> u32 {
        match self {
            Oversampling::Skipped => 0,
            Oversampling::X1 => 1,
            Oversampling::X2 => 2,
            Oversampling::X4 => 4,
            Oversampling::X8 => 8,
            Oversampling::X16 => 16,
        }
    }
}

/// Oversampling of the three measurements
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Settings {
    pub temperature: Oversampling,
    pub pressure: Oversampling,
    pub humidity: Oversampling,
}

impl Settings {
    /// 2x temperature, 16x pressure, 1x humidity, as in the datasheet's quick start (3.5)
    pub const DEFAULT: Self = Self {
        temperature: Oversampling::X2,
        pressure: Oversampling::X16,
        humidity: Oversampling::X1,
    };

    /// How long one forced-mode T/P/H measurement takes, without the heater, in µs
    /// (Bosch `bme69x_get_meas_dur`)
    pub fn measurement_duration_us(&self) -> u32 {
        let cycles = self.temperature.cycles() + self.pressure.cycles() + self.humidity.cycles();
        cycles * 1963 + 477 * 4 + 477 * 5 + 1000
    }
}

/// Hot plate setting for the gas measurement in forced mode
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Heater {
    /// Target temperature of the hot plate in °C, typically 200 to 400 (capped at 400)
    pub temperature_celsius: u16,
    /// Heater-on time in ms before the gas resistance is measured, up to 4032;
    /// the plate needs about 20 to 30 ms to reach its target
    pub duration_ms: u16,
}

impl Heater {
    /// 300 °C for 100 ms, as in the datasheet's quick start (3.5)
    pub const DEFAULT: Self = Self {
        temperature_celsius: 300,
        duration_ms: 100,
    };
}

/// Register writes for one forced-mode measurement, in the order they must go out
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Writes {
    writes: [(u8, u8); 5],
    len: usize,
}

impl Writes {
    /// `(register, value)` pairs; the last one starts the measurement
    pub fn as_slice(&self) -> &[(u8, u8)] {
        &self.writes[..self.len]
    }
}

/// First register of the first calibration block (`0x8A..=0xA0`)
pub const COEFF1_ADDR: u8 = 0x8A;
/// First register of the second calibration block (`0xE1..=0xEE`)
pub const COEFF2_ADDR: u8 = 0xE1;
/// First register of the third calibration block (`0x00..=0x04`)
pub const COEFF3_ADDR: u8 = 0x00;

/// Length of one data field (`meas_status` .. `gas_r_lsb`), e.g. field 0 at `0x1D..=0x2D`
pub const FIELD_LEN: usize = 17;

/// Factory calibration of one sensor, read once from its registers.
///
/// Types and signs as in Bosch's `struct bme69x_calib_data`; the datasheet does not state them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Calibration {
    pub par_t1: u16,
    pub par_t2: u16,
    pub par_t3: i8,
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
    pub par_h1: i16,
    pub par_h2: i8,
    pub par_h3: u8,
    pub par_h4: i8,
    pub par_h5: i16,
    pub par_h6: u8,
    pub par_g1: i8,
    pub par_g2: i16,
    pub par_g3: i8,
    pub res_heat_range: u8,
    pub res_heat_val: i8,
}

/// Raw content of one data field
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct RawData {
    /// `new_data`: the field holds a measurement not read before
    pub new_data: bool,
    /// `gas_valid_r`: a real gas conversion, not a dummy one
    pub gas_valid: bool,
    /// `heat_stab_r`: the heater reached its target temperature
    pub heat_stable: bool,
    /// `msb << 16 | lsb << 8 | xlsb`: the 20 bit value shifted left by 4, as Bosch reads it
    pub pressure_adc: u32,
    /// `msb << 16 | lsb << 8 | xlsb`: the 20 bit value shifted left by 4, as Bosch reads it
    pub temperature_adc: u32,
    pub humidity_adc: u16,
    /// 10 bit gas ADC value
    pub gas_adc: u16,
    /// 4 bit gas ADC range
    pub gas_range: u8,
}

/// Compensated values of one measurement
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "defmt", derive(defmt::Format))]
pub struct Measurement {
    /// Sensor temperature in 1/100 °C, e.g. `2345` = 23.45 °C. It runs above the room
    /// temperature: board and self-heating warm the sensor.
    pub temperature_centi_celsius: i16,
    /// Pressure in Pa, e.g. `99_693` = 996.93 hPa
    pub pressure_pa: u32,
    /// Relative humidity in 1/1000 %, e.g. `54_575` = 54.575 %
    pub humidity_milli_percent: u32,
    /// Resistance of the gas sensitive layer in Ohm; `None` when no valid gas conversion
    /// with a stable heater took place
    pub gas_resistance_ohm: Option<u32>,
}

impl Calibration {
    /// Parse the three calibration blocks, read from [`COEFF1_ADDR`], [`COEFF2_ADDR`] and
    /// [`COEFF3_ADDR`].
    pub fn from_registers(c1: &[u8; 23], c2: &[u8; 14], c3: &[u8; 5]) -> Self {
        let u16_le = |lsb: u8, msb: u8| u16::from_le_bytes([lsb, msb]);
        let i16_le = |lsb: u8, msb: u8| i16::from_le_bytes([lsb, msb]);
        // 12 bit two's complement, as Bosch sign-extends par_h1 and par_h5
        let i12 = |v: u16| if v > 2047 { v as i16 - 4096 } else { v as i16 };
        Self {
            par_t1: u16_le(c2[8], c2[9]),
            par_t2: u16_le(c1[0], c1[1]),
            par_t3: c1[2] as i8,
            par_p1: u16_le(c1[10], c1[11]),
            par_p2: u16_le(c1[12], c1[13]),
            par_p3: c1[14] as i8,
            par_p4: c1[15] as i8,
            par_p5: i16_le(c1[4], c1[5]),
            par_p6: i16_le(c1[6], c1[7]),
            par_p7: c1[8] as i8,
            par_p8: c1[9] as i8,
            par_p9: i16_le(c1[18], c1[19]),
            par_p10: c1[20] as i8,
            par_p11: c1[21] as i8,
            // 0xE2 is shared: <3:0> belongs to par_h1, <7:4> to par_h5
            par_h1: i12(((c2[2] as u16) << 4) | (c2[1] as u16 & 0x0F)),
            par_h2: c2[3] as i8,
            par_h3: c2[5],
            par_h4: c2[4] as i8,
            par_h5: i12(((c2[0] as u16) << 4) | (c2[1] as u16 >> 4)),
            par_h6: c2[6],
            par_g1: c2[12] as i8,
            par_g2: i16_le(c2[10], c2[11]),
            par_g3: c2[13] as i8,
            res_heat_range: (c3[2] & 0x30) >> 4,
            res_heat_val: c3[0] as i8,
        }
    }

    /// Compensate a raw temperature ([`RawData::temperature_adc`]).
    ///
    /// Returns the temperature in 1/100 °C and `t_lin`, which pressure compensation needs.
    pub fn temperature(&self, adc: u32) -> (i16, i64) {
        let pd1 = adc as i64 - 256 * self.par_t1 as i64;
        let pd2 = pd1 * self.par_t2 as i64;
        let pd3 = pd1 * pd1;
        let pd4 = pd3 * self.par_t3 as i64;
        let pd5 = pd2 * 262_144 + pd4;
        let t_lin = pd5 / 4_294_967_296;
        ((t_lin * 25 / 16_384) as i16, t_lin)
    }

    /// Compensate a raw pressure ([`RawData::pressure_adc`]) in Pa.
    pub fn pressure(&self, adc: u32, t_lin: i64) -> u32 {
        let adc = adc as i128;
        let t = t_lin as i128;
        let (p1, p2) = (self.par_p1 as i128, self.par_p2 as i128);
        let (p3, p4) = (self.par_p3 as i128, self.par_p4 as i128);
        let (p5, p6) = (self.par_p5 as i128, self.par_p6 as i128);
        let (p7, p8) = (self.par_p7 as i128, self.par_p8 as i128);
        let (p9, p10, p11) = (
            self.par_p9 as i128,
            self.par_p10 as i128,
            self.par_p11 as i128,
        );

        let t2 = t * t;
        let t3 = t2 / 64 * t / 256;
        let offset = p1 * (1 << 47) + p4 * t3 / 32 + p3 * t2 * 16 + p2 * t * (1 << 22);
        let sensitivity =
            (p5 - 16384) * (1 << 46) + p8 * t3 / 32 + p7 * t2 * 4 + (p6 - 16384) * t * (1 << 21);
        let linear = sensitivity / (1 << 24) * adc;
        let quadratic_coeff = (p10 * t + p9 * (1 << 16)) * adc / (1 << 13);
        let quadratic = adc * quadratic_coeff / 10 / (1 << 9) * 10;
        let cubic = p11 * (adc * adc) / (1 << 16) * adc / (1 << 7);
        let sum = offset / 4 + linear + quadratic + cubic;
        // Clamp: at the edges of the ADC range the sum can go negative
        (sum / (1 << 40) * 25 / 100).clamp(0, u32::MAX as i128) as u32
    }

    /// Compensate a raw humidity with the compensated temperature in 1/100 °C.
    ///
    /// Returns the relative humidity in 1/1000 %, clamped to 0..=100 %.
    pub fn humidity(&self, adc: u16, temperature_centi_celsius: i16) -> u32 {
        let (h1, h2, h3) = (self.par_h1 as i64, self.par_h2 as i64, self.par_h3 as i64);
        let (h4, h5, h6) = (self.par_h4 as i64, self.par_h5 as i64, self.par_h6 as i64);
        let t_fine = (temperature_centi_celsius as i64 * 256 - 128) / 5;
        let v = t_fine - 76_800;

        let offset = (adc as i64 * 16_384 - h1 * 1_048_576 - h2 * v + 16_384) / 32_768;
        let scale = (((v * h4 / 1024) * (v * h3 / 2048 + 32_768)) / 1024 + 2_097_152) * h5;
        let mut var_h = offset * ((scale + 8192) / 16_384);
        var_h -= (var_h / 32_768) * (var_h / 32_768) / 128 * h6 / 16;
        let var_h = var_h.clamp(0, 419_430_400);

        // Bosch returns var_h / 4096: Q22.10 percent, i.e. 1/1024 %. Convert to 1/1000 % in
        // one division, so it truncates only once.
        (var_h * 1000 / 4_194_304) as u32
    }

    /// Register code for `res_heat_x`: heat the hot plate to `target_celsius` (capped at
    /// 400 °C) at an ambient temperature of `ambient_celsius`.
    pub fn res_heat(&self, target_celsius: u16, ambient_celsius: i8) -> u8 {
        let target = target_celsius.min(400) as i32;
        let var1 = (ambient_celsius as i32 * self.par_g3 as i32) / 1000 * 256;
        let var2 = (self.par_g1 as i32 + 784)
            * (((self.par_g2 as i32 + 154_009) * target * 5 / 100 + 3_276_800) / 10);
        let var3 = var1 + (var2 >> 1);
        let var4 = var3 / (self.res_heat_range as i32 + 4);
        let var5 = 131 * self.res_heat_val as i32 + 65_536;
        let res_heat_x100 = (var4 / var5 - 250) * 34;
        ((res_heat_x100 + 50) / 100) as u8
    }

    /// Register writes for one forced-mode measurement (datasheet 3.5; Bosch `set_conf` for
    /// forced mode): `osrs_h` first, then the heater step 0 and `ctrl_gas_1`, and `ctrl_meas`
    /// with the mode last, because it starts the measurement.
    ///
    /// Without a `heater` the gas conversion is switched off.
    pub fn forced_mode_writes(
        &self,
        settings: &Settings,
        heater: Option<Heater>,
        ambient_celsius: i8,
    ) -> Writes {
        let ctrl_meas =
            ((settings.temperature as u8) << 5) | ((settings.pressure as u8) << 2) | MODE_FORCED;
        let ctrl_hum = (regs::CTRL_HUM, settings.humidity as u8);
        let start = (regs::CTRL_MEAS, ctrl_meas);
        match heater {
            Some(heater) => Writes {
                writes: [
                    ctrl_hum,
                    (
                        regs::RES_HEAT_0,
                        self.res_heat(heater.temperature_celsius, ambient_celsius),
                    ),
                    (regs::GAS_WAIT_0, gas_wait(heater.duration_ms)),
                    // nb_conv = 0: use heater step 0
                    (regs::CTRL_GAS_1, RUN_GAS),
                    start,
                ],
                len: 5,
            },
            None => Writes {
                writes: [ctrl_hum, (regs::CTRL_GAS_1, 0), start, (0, 0), (0, 0)],
                len: 3,
            },
        }
    }

    /// Compensate all values of one data field.
    pub fn compensate(&self, raw: &RawData) -> Measurement {
        let (temperature, t_lin) = self.temperature(raw.temperature_adc);
        Measurement {
            temperature_centi_celsius: temperature,
            pressure_pa: self.pressure(raw.pressure_adc, t_lin),
            humidity_milli_percent: self.humidity(raw.humidity_adc, temperature),
            gas_resistance_ohm: (raw.gas_valid && raw.heat_stable)
                .then(|| gas_resistance(raw.gas_adc, raw.gas_range)),
        }
    }
}

impl RawData {
    /// Split one data field, read as a block of [`FIELD_LEN`] bytes from its `meas_status`.
    pub fn from_field(f: &[u8; FIELD_LEN]) -> Self {
        let be24 = |i: usize| (f[i] as u32) << 16 | (f[i + 1] as u32) << 8 | f[i + 2] as u32;
        Self {
            new_data: f[0] & 0x80 != 0,
            gas_valid: f[16] & 0x20 != 0,
            heat_stable: f[16] & 0x10 != 0,
            pressure_adc: be24(2),
            temperature_adc: be24(5),
            humidity_adc: u16::from_be_bytes([f[8], f[9]]),
            gas_adc: (f[15] as u16) << 2 | (f[16] as u16) >> 6,
            gas_range: f[16] & 0x0F,
        }
    }
}

/// Gas resistance in Ohm from the 10 bit gas ADC value and its 4 bit range.
pub fn gas_resistance(adc: u16, range: u8) -> u32 {
    let var1 = 262_144u32 >> range;
    let var2 = (4096 + (adc as i32 - 512) * 3) as u32;
    10_000 * var1 / var2 * 100
}

/// Register code for `gas_wait_x`: heat for `duration_ms` (up to 4032 ms) in forced mode.
pub fn gas_wait(duration_ms: u16) -> u8 {
    if duration_ms >= 0xFC0 {
        return 0xFF;
    }
    let mut duration = duration_ms;
    let mut factor = 0;
    while duration > 0x3F {
        duration /= 4;
        factor += 1;
    }
    (duration + factor * 64) as u8
}
