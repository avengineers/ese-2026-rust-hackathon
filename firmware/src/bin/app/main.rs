//! Air quality app: shows the sensor values on 6 screens, steps through them with the
//! buttons, rates the shown value on the RGB LED, shows the screen number and a level bar on
//! the LED strip, and turns the screen by 180 degrees when both buttons are held for 1 s. Spec: docs/app.md. Run with `cargo run --release --bin app`.
//!
//! Data flow, each arrow is a queue (diagram in docs/app.md):
//!   sensor task  --MEASUREMENTS--> main logic
//!   buttons task --PRESSES-->      main logic
//!   main logic   --VIEWS-->        display task
//!   main logic   --LEDS-->         led task (RGB LED + LED strip)
//!
//! In C terms this file is `main.c`: it sets up the hardware, creates the queues, starts the
//! tasks and then runs the main logic in its own loop.

// No standard library (no heap, no OS), and no normal `main()`: the reset handler of
// cortex-m-rt starts the program, like the startup code of a C bare-metal project.
#![no_std]
#![no_main]

// `mod x;` pulls in the file `x.rs` next to this one. Like adding `x.c` to the build and
// including `x.h`, in one line.
mod buttons;
mod display;
mod led;
mod sensor;

// `use` makes names from other modules or crates (libraries) usable without the full path.
use defmt::info;
use embassy_executor::Spawner;
use embassy_futures::select::{Either, select};
use embassy_rp::{
    bind_interrupts,
    gpio::{self, Input, Level, Output, Pull},
    i2c,
    peripherals::{I2C0, I2C1, PIN_8, PIN_9},
    pwm::Pwm,
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};
use embassy_time::Instant;
use ese_ui::{
    air_quality::{AirQuality, AirQualityIndex},
    bar,
    buttons::{Action, decode},
    orientation::Orientation,
    rating::{self, Rating},
    screen::Screen,
};

use ese_2026_firmware::bme690::{BME690, Measurement};

// `as _` links a crate in only for its side effect: defmt_rtt sends the log over the debug
// probe, panic_probe prints a panic (like a failed assert) and stops the core.
use defmt_rtt as _;
use panic_probe as _;

use buttons::Press;
use display::View;
use led::Leds;

// The queues between the tasks, like FreeRTOS queues, 4 entries each. Each queue has exactly
// one task that sends and one that receives. They are statics (global variables) because
// they must live as long as the program and be shared by tasks.
// CriticalSectionRawMutex: each access is protected by disabling interrupts for a moment.
static MEASUREMENTS: Channel<CriticalSectionRawMutex, Option<Measurement>, 4> = Channel::new();
static PRESSES: Channel<CriticalSectionRawMutex, Press, 4> = Channel::new();
static VIEWS: Channel<CriticalSectionRawMutex, View, 4> = Channel::new();
static LEDS: Channel<CriticalSectionRawMutex, Leds, 4> = Channel::new();

// Fills the vector table: the I2C interrupts go to the Embassy I2C driver, the GPIO
// interrupt to the GPIO driver. Each driver then wakes up the task that waits for it.
bind_interrupts!(struct Irqs {
    I2C0_IRQ => i2c::InterruptHandler<I2C0>;
    I2C1_IRQ => i2c::InterruptHandler<I2C1>;
    IO_IRQ_BANK0 => gpio::InterruptHandler<PIN_8>, gpio::InterruptHandler<PIN_9>;
});

// `async fn` is a function that can pause at each `.await` and let other tasks run, like a
// cooperative task that yields while it waits. The attribute creates the executor (the
// scheduler, see docs/app.md "When does what run") and runs `main` as the first task.
#[embassy_executor::main(
    executor = "embassy_rp::executor::Executor",
    entry = "cortex_m_rt::entry"
)]
async fn main(spawner: Spawner) {
    // Clocks and peripherals. `peripherals` holds each one exactly once, so two drivers can
    // not use the same pin or I2C block by mistake: the compiler refuses it.
    let peripherals = embassy_rp::init(Default::default());

    // ---------- Hardware setup ----------
    // `let` declares a variable; the compiler finds the type. It is read-only unless `let mut`.
    // BME690 on I2C0: SDA = GPIO 4, SCL = GPIO 5
    let i2c_sensor = i2c::I2c::new(
        peripherals.I2C0,
        peripherals.PIN_5,
        peripherals.PIN_4,
        Irqs,
        i2c::Config::default(),
    );
    // SSD1306 on I2C1: SDA = GPIO 26, SCL = GPIO 27
    let i2c_display = i2c::I2c::new(
        peripherals.I2C1,
        peripherals.PIN_27,
        peripherals.PIN_26,
        Irqs,
        i2c::Config::default(),
    );
    // Buttons: pressed = low, so the internal pull-ups are on. `new_async` = the pin can wake
    // a task through its interrupt instead of being polled.
    let left = Input::new_async(peripherals.PIN_8, Irqs, Pull::Up);
    let right = Input::new_async(peripherals.PIN_9, Irqs, Pull::Up);
    // RGB LED + LED strip, all off at start. PWM where LEDs are dimmed or mixed:
    //   slice 1: GPIO 18 / 19 = strip LEDs 3 / 2 (binary screen number)
    //   slice 2: GPIO 20 = strip LED 1 (binary), GPIO 21 = red (one slice, both channels)
    //   slice 3: GPIO 22 / 23 = green / blue
    let strip_bits = Pwm::new_output_ab(
        peripherals.PWM_SLICE1,
        peripherals.PIN_18,
        peripherals.PIN_19,
        led::config(),
    );
    let led_red_and_strip_1 = Pwm::new_output_ab(
        peripherals.PWM_SLICE2,
        peripherals.PIN_20,
        peripherals.PIN_21,
        led::config(),
    );
    let led_green_blue = Pwm::new_output_ab(
        peripherals.PWM_SLICE3,
        peripherals.PIN_22,
        peripherals.PIN_23,
        led::config(),
    );
    // Strip LEDs 4-10 (GPIO 17 .. 11): gap + level bar. Active low: High = off.
    let strip_rest = [
        Output::new(peripherals.PIN_17, Level::High),
        Output::new(peripherals.PIN_16, Level::High),
        Output::new(peripherals.PIN_15, Level::High),
        Output::new(peripherals.PIN_14, Level::High),
        Output::new(peripherals.PIN_13, Level::High),
        Output::new(peripherals.PIN_12, Level::High),
        Output::new(peripherals.PIN_11, Level::High),
    ];

    // ---------- Start the tasks ----------
    // spawn() only creates the task and marks it ready, like xTaskCreate before the
    // scheduler starts. Nothing runs until main waits below. Each task gets the hardware it
    // owns and the queue ends it uses: a sender can only put in, a receiver only take out.
    // `.unwrap()` stops with a panic if the task could not be created (an assert).
    // Input processing
    spawner.spawn(sensor::task(BME690::new(i2c_sensor), MEASUREMENTS.sender()).unwrap());
    spawner.spawn(buttons::task(left, right, PRESSES.sender()).unwrap());
    // Output processing
    spawner.spawn(display::task(i2c_display, VIEWS.receiver()).unwrap());
    spawner.spawn(
        led::task(
            strip_bits,
            led_red_and_strip_1,
            led_green_blue,
            strip_rest,
            LEDS.receiver(),
        )
        .unwrap(),
    );

    // ---------- Main logic ----------
    // The state of the app. Only main changes it; the other tasks only get copies.
    let mut screen = Screen::Temperature;
    let mut orientation = Orientation::Deg0;
    let mut measurement: Option<Measurement> = None;
    // Relative air quality from the gas values (ese-ui, FR-11)
    let mut air_quality_index = AirQualityIndex::new();
    let mut air_quality = AirQuality::WarmingUp;
    loop {
        // Sleep until one of the two input queues has an entry. `select` waits for whichever
        // comes first, like waiting on two event flags at once, and tells which one it was
        // (`Either::First` or `Either::Second`).
        match select(PRESSES.receive(), MEASUREMENTS.receive()).await {
            // Both buttons held for 1 s: turn by 180 degrees, from any orientation.
            Either::First(Press::BothHeld) => {
                orientation = orientation.rotate_cw().rotate_cw();
                info!("buttons: rotation {} deg", orientation.degrees());
            }
            // One button: which one is "next" depends on the orientation. decode() from the
            // ese-ui crate knows that, so after every turn "next" is again the right button
            // (landscape) or the bottom button (portrait).
            Either::First(press) => {
                match decode(press == Press::Left, press == Press::Right, orientation) {
                    Action::Next => screen = screen.next(),
                    Action::Back => screen = screen.prev(),
                    // Both and None can not come from a single press.
                    Action::Both | Action::None => {}
                }
                info!("buttons: screen {}", screen.number());
            }
            // New values from the sensor, once per second.
            // Implements: FR-11
            Either::Second(new_measurement) => {
                measurement = new_measurement;
                air_quality = air_quality_index.update(
                    measurement.and_then(|m| m.gas_resistance_ohm),
                    Instant::now().as_millis(),
                );
            }
        }

        // After every change: tell the display what to draw and the LED what to show.
        // Waits only if a queue is full (that task is behind).
        VIEWS
            .send(View {
                screen,
                orientation,
                measurement,
                air_quality,
            })
            .await;
        // The values the UI logic needs; `None` when there is no measurement.
        let values = measurement.map(|m| rating::Values {
            temperature_centi_celsius: m.temperature_centi_celsius,
            humidity_milli_percent: m.humidity_milli_percent,
            pressure_pa: m.pressure_pa,
            gas_resistance_ohm: m.gas_resistance_ohm,
            air_quality,
        });
        // RGB LED: rating of the shown value; Off when there is no value (FR-10).
        let rating = match &values {
            Some(v) => rating::rate(screen, v),
            None => Rating::Off,
        };
        // LED strip: binary screen number + level bar (FR-12, FR-13).
        // Implements: FR-12, FR-13
        let lit = bar::level_for(screen, values.as_ref());
        let strip = bar::pattern(screen, lit, orientation);
        LEDS.send(Leds { rating, strip }).await;
    }
}
