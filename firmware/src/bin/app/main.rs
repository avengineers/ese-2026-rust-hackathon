//! Air quality app: shows the sensor values on 5 screens, steps through them with the
//! buttons, rates the shown value on the RGB LED, and turns the screen by 180 degrees when
//! the board is moved up and down. Spec: docs/app.md. Run with `cargo run --release --bin app`.
//!
//! Data flow, each arrow is a queue (diagram in docs/app.md):
//!   sensor task  --MOVES-->        orientation task --FLIPS--> main logic
//!   sensor task  --MEASUREMENTS--> main logic
//!   buttons task --PRESSES-->      main logic
//!   main logic   --VIEWS-->        display task
//!   main logic   --RATINGS-->      led task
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
mod orientation;
mod pressure;

// `use` makes names from other modules or crates (libraries) usable without the full path.
use defmt::info;
use embassy_executor::Spawner;
use embassy_futures::select::{Either3, select3};
use embassy_rp::{
    bind_interrupts,
    gpio::{self, Input, Pull},
    i2c,
    peripherals::{I2C0, I2C1, PIN_8, PIN_9},
    pwm::Pwm,
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};
use embassy_time::Instant;
use ese_ui::{
    air_quality::{AirQuality, AirQualityIndex},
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
use orientation::Flip;
use pressure::Move;

// The queues between the tasks, like FreeRTOS queues, 4 entries each. Each queue has exactly
// one task that sends and one that receives. They are statics (global variables) because
// they must live as long as the program and be shared by tasks.
// CriticalSectionRawMutex: each access is protected by disabling interrupts for a moment.
static MOVES: Channel<CriticalSectionRawMutex, Move, 4> = Channel::new();
static FLIPS: Channel<CriticalSectionRawMutex, Flip, 4> = Channel::new();
static MEASUREMENTS: Channel<CriticalSectionRawMutex, Option<Measurement>, 4> = Channel::new();
static PRESSES: Channel<CriticalSectionRawMutex, Press, 4> = Channel::new();
static VIEWS: Channel<CriticalSectionRawMutex, View, 4> = Channel::new();
static RATINGS: Channel<CriticalSectionRawMutex, Rating, 4> = Channel::new();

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
    // RGB LED: red on PWM slice 2, green and blue on slice 3, all off at start.
    let led_red = Pwm::new_output_b(peripherals.PWM_SLICE2, peripherals.PIN_21, led::config());
    let led_green_blue = Pwm::new_output_ab(
        peripherals.PWM_SLICE3,
        peripherals.PIN_22,
        peripherals.PIN_23,
        led::config(),
    );

    // ---------- Start the tasks ----------
    // spawn() only creates the task and marks it ready, like xTaskCreate before the
    // scheduler starts. Nothing runs until main waits below. Each task gets the hardware it
    // owns and the queue ends it uses: a sender can only put in, a receiver only take out.
    // `.unwrap()` stops with a panic if the task could not be created (an assert).
    // Input processing
    spawner.spawn(
        pressure::task(
            BME690::new(i2c_sensor),
            MOVES.sender(),
            MEASUREMENTS.sender(),
        )
        .unwrap(),
    );
    spawner.spawn(orientation::task(MOVES.receiver(), FLIPS.sender()).unwrap());
    spawner.spawn(buttons::task(left, right, PRESSES.sender()).unwrap());
    // Output processing
    spawner.spawn(display::task(i2c_display, VIEWS.receiver()).unwrap());
    spawner.spawn(led::task(led_red, led_green_blue, RATINGS.receiver()).unwrap());

    // ---------- Main logic ----------
    // The state of the app. Only main changes it; the other tasks only get copies.
    let mut screen = Screen::Temperature;
    let mut orientation = Orientation::Deg0;
    let mut measurement: Option<Measurement> = None;
    // Relative air quality from the gas values (ese-ui, FR-11)
    let mut air_quality_index = AirQualityIndex::new();
    let mut air_quality = AirQuality::WarmingUp;
    loop {
        // Sleep until one of the three input queues has an entry. `select3` waits for
        // whichever comes first, like waiting on three event flags at once, and tells which
        // one it was (`Either3::First`, `Second` or `Third`).
        match select3(PRESSES.receive(), FLIPS.receive(), MEASUREMENTS.receive()).await {
            // One button: which one is "next" depends on the orientation. decode() from the
            // ese-ui crate knows that, so after every turn "next" is again the right button
            // (landscape) or the bottom button (portrait).
            Either3::First(press) => {
                match decode(press == Press::Left, press == Press::Right, orientation) {
                    Action::Next => screen = screen.next(),
                    Action::Back => screen = screen.prev(),
                    // Both and None can not come from a single press.
                    Action::Both | Action::None => {}
                }
                info!("buttons: screen {}", screen.number());
            }
            // Up-and-down gesture: turn by 180 degrees, from any orientation.
            Either3::Second(Flip) => {
                orientation = orientation.rotate_cw().rotate_cw();
                info!("gesture: rotation {} deg", orientation.degrees());
            }
            // New values from the sensor, once per second.
            // Implements: FR-11
            Either3::Third(new_measurement) => {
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
        // The rating of the shown value; Off when there is no value.
        let led_rating = match measurement {
            Some(m) => rating::rate(
                screen,
                &rating::Values {
                    temperature_centi_celsius: m.temperature_centi_celsius,
                    humidity_milli_percent: m.humidity_milli_percent,
                    gas_resistance_ohm: m.gas_resistance_ohm,
                    air_quality,
                },
            ),
            None => Rating::Off,
        };
        RATINGS.send(led_rating).await;
    }
}
