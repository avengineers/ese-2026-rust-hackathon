//! Test vectors for the BME690 compensation.
//!
//! The calibration dump is a real sensor's, published in the tests of
//! <https://github.com/pimoroni/bme690-python> (`tests/conftest.py`), encoded back into the
//! three register blocks. Temperature and pressure match Pimoroni's expected values; humidity
//! follows the datasheet formula (Pimoroni uses `par_h1` where the datasheet uses `par_h3`).
//!
//! Every test has three sections: Arrange, Act, Assert.

use bme690_compensation::{Calibration, Heater, RawData, Settings, gas_resistance, gas_wait};

/// Registers 0x8A..=0xA0
const COEFF1: [u8; 23] = [
    0x9D, 0x56, 0xF9, 0x00, 0x35, 0x17, 0xFA, 0x0F, 0x06, 0x01, 0x35, 0x4E, 0xAD, 0x63, 0x03, 0xFA,
    0x00, 0x00, 0x17, 0x12, 0x06, 0xF5, 0x00,
];
/// Registers 0xE1..=0xEE
const COEFF2: [u8; 14] = [
    0x18, 0xFE, 0x0E, 0x32, 0x1E, 0x00, 0x4B, 0x00, 0x10, 0x57, 0xFA, 0xE6, 0xDA, 0x12,
];
/// Registers 0x00..=0x04
const COEFF3: [u8; 5] = [0x38, 0x00, 0x10, 0x00, 0x00];

/// Raw temperature of the Pimoroni vectors: 26.69 °C with this calibration
const TEMPERATURE_ADC: u32 = 7_000_500;

/// `ctrl_meas` for 2x temperature, 16x pressure, forced mode
const CTRL_MEAS_DEFAULT_FORCED: u8 = 0b010 << 5 | 0b101 << 2 | 0b01;

fn calibration() -> Calibration {
    Calibration::from_registers(&COEFF1, &COEFF2, &COEFF3)
}

/// A data field with `new_data` set and the given `gas_r_lsb` byte
fn field_with_gas_lsb(gas_r_lsb: u8) -> [u8; 17] {
    let mut field = [0u8; 17];
    field[0] = 0x80;
    field[16] = gas_r_lsb;
    field
}

#[test]
fn parses_a_real_calibration_dump() {
    // Arrange
    let (c1, c2, c3) = (COEFF1, COEFF2, COEFF3);

    // Act
    let c = Calibration::from_registers(&c1, &c2, &c3);

    // Assert
    assert_eq!((c.par_t1, c.par_t2, c.par_t3), (22288, 22173, -7));
    assert_eq!(
        (c.par_p1, c.par_p2, c.par_p3, c.par_p4),
        (20021, 25517, 3, -6)
    );
    assert_eq!((c.par_p5, c.par_p6, c.par_p7, c.par_p8), (5941, 4090, 6, 1));
    assert_eq!((c.par_p9, c.par_p10, c.par_p11), (4631, 6, -11));
    assert_eq!((c.par_h1, c.par_h2, c.par_h3), (238, 50, 0));
    assert_eq!((c.par_h4, c.par_h5, c.par_h6), (30, 399, 75));
    assert_eq!((c.par_g1, c.par_g2, c.par_g3), (-38, -6406, 18));
    assert_eq!((c.res_heat_range, c.res_heat_val), (1, 56));
}

#[test]
fn parses_signs_like_bosch_api() {
    // Arrange: every signed field set to a negative value, par_t2 above i16::MAX
    let c1 = [
        0xC3, 0xA9, 0xF6, 0x00, 0x80, 0x3E, 0xC0, 0xBF, 0x80, 0x7F, 0xFF, 0x00, 0xFF, 0xFF, 0x81,
        0x7F, 0x00, 0x00, 0x01, 0x80, 0xFF, 0x80, 0x00,
    ];
    let c2 = [
        0xC8, 0x9F, 0xF0, 0xF0, 0x81, 0xFF, 0xFF, 0x00, 0x01, 0x80, 0x00, 0x80, 0x80, 0x80,
    ];
    let c3 = [0x80, 0x00, 0x30, 0x00, 0x00];

    // Act
    let c = Calibration::from_registers(&c1, &c2, &c3);

    // Assert
    assert_eq!((c.par_t1, c.par_t2, c.par_t3), (32769, 43459, -10));
    assert_eq!(
        (c.par_p1, c.par_p2, c.par_p3, c.par_p4),
        (255, 65535, -127, 127)
    );
    assert_eq!(
        (c.par_p5, c.par_p6, c.par_p7, c.par_p8),
        (16000, -16448, -128, 127)
    );
    assert_eq!((c.par_p9, c.par_p10, c.par_p11), (-32767, -1, -128));
    assert_eq!((c.par_h1, c.par_h2, c.par_h3), (-241, -16, 255));
    assert_eq!((c.par_h4, c.par_h5, c.par_h6), (-127, -887, 255));
    assert_eq!((c.par_g1, c.par_g2, c.par_g3), (-128, -32768, -128));
    assert_eq!((c.res_heat_range, c.res_heat_val), (3, -128));
}

#[test]
fn compensates_temperature() {
    // Arrange
    let c = calibration();

    // Act
    let (t, t_lin) = c.temperature(TEMPERATURE_ADC);

    // Assert
    assert_eq!(t, 2669); // 26.69 degC
    assert_eq!(t_lin, 1_749_524);
}

#[test]
fn compensates_pressure() {
    // Arrange
    let c = calibration();
    let (_, t_lin) = c.temperature(TEMPERATURE_ADC);

    // Act
    let pressure = c.pressure(6_794_608, t_lin);

    // Assert
    assert_eq!(pressure, 99_693); // Pa
}

#[test]
fn clamps_pressure_at_the_adc_limit_without_overflow() {
    // Arrange: the exact sum is negative here (-3125 Pa)
    let c = calibration();
    let (_, t_lin) = c.temperature(TEMPERATURE_ADC);

    // Act
    let pressure = c.pressure(0x00FF_FFF0, t_lin);

    // Assert: clamped, not wrapped to ~4.29e9 Pa
    assert_eq!(pressure, 0);
}

#[test]
fn compensates_humidity_in_milli_percent() {
    // Arrange
    let c = calibration();
    let (t, _) = c.temperature(TEMPERATURE_ADC);

    // Act
    let humidity = c.humidity(24_214, t);

    // Assert
    assert_eq!(humidity, 54_575); // 54.575 %RH
}

#[test]
fn compensates_humidity_with_negative_par_h1_and_nonzero_par_h3() {
    // Arrange: the real dump with par_h1 = -10 (0xE2<3:0> = 0x6, 0xE3 = 0xFF) and
    // par_h3 = 30 (0xE6). With par_h3 = 0 the result would be 77.007 %, with par_h1 = +10
    // 69.223 %, so both the sign and the par_h3 term are pinned.
    let mut c2 = COEFF2;
    c2[1] = 0xF6;
    c2[2] = 0xFF;
    c2[5] = 30;
    let c = Calibration::from_registers(&COEFF1, &c2, &COEFF3);
    let (t, _) = c.temperature(TEMPERATURE_ADC);

    // Act
    let humidity = c.humidity(12_000, t);

    // Assert
    assert_eq!((c.par_h1, c.par_h3, c.par_h5), (-10, 30, 399));
    assert_eq!(humidity, 77_061); // 77.061 %RH
}

#[test]
fn clamps_humidity_to_0_percent() {
    // Arrange
    let c = calibration();
    let (t, _) = c.temperature(TEMPERATURE_ADC);

    // Act
    let humidity = c.humidity(0, t);

    // Assert
    assert_eq!(humidity, 0);
}

#[test]
fn clamps_humidity_to_100_percent() {
    // Arrange
    let c = calibration();
    let (t, _) = c.temperature(TEMPERATURE_ADC);

    // Act
    let humidity = c.humidity(u16::MAX, t);

    // Assert
    assert_eq!(humidity, 100_000);
}

#[test]
fn computes_gas_resistance() {
    // Arrange: (adc, range, Ohm)
    let cases = [(0, 0, 102_400_000), (512, 4, 4_000_000), (1023, 15, 1_400)];

    // Act
    let resistances = cases.map(|(adc, range, _)| gas_resistance(adc, range));

    // Assert
    assert_eq!(resistances, cases.map(|(_, _, ohm)| ohm));
}

#[test]
fn encodes_heater_temperature() {
    // Arrange
    let c = calibration();

    // Act
    let code = c.res_heat(300, 25);

    // Assert
    assert_eq!(code, 106);
}

#[test]
fn caps_heater_temperature_at_400_degrees() {
    // Arrange
    let c = calibration();
    let code_at_400 = c.res_heat(400, 25);

    // Act
    let code_at_450 = c.res_heat(450, 25);

    // Assert
    assert_eq!(code_at_450, code_at_400);
}

#[test]
fn encodes_heater_duration() {
    // Arrange: (ms, register code)
    let cases = [
        (63, 63),         // factor 1
        (64, 0x40 | 16),  // factor 4
        (100, 89),        // datasheet quick start
        (4032, 0xFF),     // longest possible
        (u16::MAX, 0xFF), // capped
    ];

    // Act
    let codes = cases.map(|(ms, _)| gas_wait(ms));

    // Assert
    assert_eq!(codes, cases.map(|(_, code)| code));
}

#[test]
fn writes_a_forced_measurement_with_heater_in_order() {
    // Arrange
    let c = calibration();

    // Act
    let writes = c.forced_mode_writes(&Settings::DEFAULT, Some(Heater::DEFAULT), 25);

    // Assert
    assert_eq!(
        writes.as_slice(),
        &[
            (0x72, 0b001),                    // ctrl_hum: osrs_h 1x, first
            (0x5A, 106),                      // res_heat_0: 300 degC
            (0x64, 89),                       // gas_wait_0: 100 ms
            (0x71, 0b0010_0000),              // ctrl_gas_1: run_gas, nb_conv 0
            (0x74, CTRL_MEAS_DEFAULT_FORCED), // ctrl_meas: 2x, 16x, forced, last
        ]
    );
}

#[test]
fn writes_a_forced_measurement_without_heater() {
    // Arrange
    let c = calibration();

    // Act
    let writes = c.forced_mode_writes(&Settings::DEFAULT, None, 25);

    // Assert
    assert_eq!(
        writes.as_slice(),
        &[(0x72, 0b001), (0x71, 0), (0x74, CTRL_MEAS_DEFAULT_FORCED)]
    );
}

#[test]
fn estimates_the_measurement_duration_like_bosch() {
    // Arrange
    let settings = Settings::DEFAULT;

    // Act
    let duration = settings.measurement_duration_us();

    // Assert: (2 + 16 + 1) cycles * 1963 us + switching 4 * 477 + gas 5 * 477 + wake-up 1000
    assert_eq!(duration, 42_590);
}

#[test]
fn splits_a_data_field() {
    // Arrange: meas_status, sub_meas_index, press(3), temp(3), hum(2), 5 unused,
    // gas_r_msb, gas_r_lsb
    let field = [
        0x80, 0x07, 0x67, 0xAD, 0x70, 0x6A, 0xD1, 0xB4, 0x5E, 0x96, 0, 0, 0, 0, 0, 0x80, 0xF4,
    ];

    // Act
    let raw = RawData::from_field(&field);

    // Assert
    assert!(raw.new_data);
    assert_eq!(raw.pressure_adc, 0x67AD70);
    assert_eq!(raw.temperature_adc, 0x6AD1B4);
    assert_eq!(raw.humidity_adc, 0x5E96);
    assert_eq!(raw.gas_adc, 0x80 << 2 | 0b11);
    assert_eq!(raw.gas_range, 4);
    assert!(raw.gas_valid);
    assert!(raw.heat_stable);
}

#[test]
fn compensates_a_whole_field() {
    // Arrange: the raw values of the single-value tests: temperature 7000500 (0x6AD1B4),
    // pressure 6794608 (0x67AD70), humidity 24214 (0x5E96); gas 512 in range 4
    let c = calibration();
    let raw = RawData::from_field(&[
        0x80, 0x00, 0x67, 0xAD, 0x70, 0x6A, 0xD1, 0xB4, 0x5E, 0x96, 0, 0, 0, 0, 0, 0x80, 0x34,
    ]);

    // Act
    let m = c.compensate(&raw);

    // Assert
    assert_eq!(m.temperature_centi_celsius, 2669);
    assert_eq!(m.pressure_pa, 99_693);
    assert_eq!(m.humidity_milli_percent, 54_575);
    assert_eq!(m.gas_resistance_ohm, Some(4_000_000));
}

#[test]
fn reports_no_gas_resistance_when_the_gas_conversion_is_not_valid() {
    // Arrange: heater stable, gas not valid
    let c = calibration();
    let raw = RawData::from_field(&field_with_gas_lsb(0x10));

    // Act
    let m = c.compensate(&raw);

    // Assert
    assert_eq!(m.gas_resistance_ohm, None);
}

#[test]
fn reports_no_gas_resistance_when_the_heater_is_not_stable() {
    // Arrange: gas valid, heater not stable
    let c = calibration();
    let raw = RawData::from_field(&field_with_gas_lsb(0x20));

    // Act
    let m = c.compensate(&raw);

    // Assert
    assert_eq!(m.gas_resistance_ohm, None);
}
