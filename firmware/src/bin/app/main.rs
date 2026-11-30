//! Hello ESE app: the text turns upside down when the board moves up and down.
//! Spec: docs/app.md. Run with `cargo run --release --bin app`.
//!
//! Data flow, each arrow is a channel:
//! pressure --Move--> orientation --Orientation--> main logic --Screen--> display
//!
//! In C terms this file is `main.c`: it sets up the hardware, creates the queues, starts the
//! tasks and then runs the main logic in its own loop.

// No standard library (no heap, no OS), and no normal `main()`: the reset handler of
// cortex-m-rt starts the program, like the startup code of a C bare-metal project.
#![no_std]
#![no_main]

// `mod x;` pulls in the file `x.rs` next to this one. Like adding `x.c` to the build and
// including `x.h`, in one line.
mod display;
mod orientation;
mod pressure;

// `use` makes names from other modules or crates (libraries) usable without the full path.
use embassy_executor::Spawner;
use embassy_rp::{
    bind_interrupts, i2c,
    peripherals::{I2C0, I2C1},
};
use embassy_sync::{blocking_mutex::raw::CriticalSectionRawMutex, channel::Channel};

use ese_2026_firmware::bme690::BME690;

// `as _` links a crate in only for its side effect: defmt_rtt sends the log over the debug
// probe, panic_probe prints a panic (like a failed assert) and stops the core.
use defmt_rtt as _;
use panic_probe as _;

use display::Screen;
use orientation::Orientation;
use pressure::Move;

// The queues between the tasks, like FreeRTOS queues, 4 entries each. They are statics
// (global variables) because they must live as long as the program and be shared by tasks.
// CriticalSectionRawMutex: each access is protected by disabling interrupts for a moment,
// so the queues are also safe to use from an interrupt.
static MOVES: Channel<CriticalSectionRawMutex, Move, 4> = Channel::new();
static ORIENTATIONS: Channel<CriticalSectionRawMutex, Orientation, 4> = Channel::new();
static SCREENS: Channel<CriticalSectionRawMutex, Screen, 4> = Channel::new();

// Fills the vector table: the I2C interrupts go to the Embassy I2C driver, which wakes up the
// task that waits for the transfer to finish.
bind_interrupts!(struct Irqs {
    I2C0_IRQ => i2c::InterruptHandler<I2C0>;
    I2C1_IRQ => i2c::InterruptHandler<I2C1>;
});

// `async fn` is a function that can pause at each `.await` and let other tasks run, like a
// cooperative task that yields while it waits. The attribute creates the executor (the
// scheduler) and runs `main` as the first task.
#[embassy_executor::main(
    executor = "embassy_rp::executor::Executor",
    entry = "cortex_m_rt::entry"
)]
async fn main(spawner: Spawner) {
    // Clocks and peripherals. `peripherals` holds each one exactly once, so two drivers can not
    // use the same pin or I2C block by mistake: the compiler refuses it.
    let peripherals = embassy_rp::init(Default::default());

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

    // Start the tasks, like xTaskCreate. Each task gets the hardware it owns and the queue
    // ends it uses: a Sender can only put into a queue, a Receiver can only take out.
    // `.unwrap()` stops with a panic if the task could not be created (an assert).
    // Input processing
    spawner.spawn(pressure::task(BME690::new(i2c_sensor), MOVES.sender()).unwrap());
    spawner.spawn(orientation::task(MOVES.receiver(), ORIENTATIONS.sender()).unwrap());
    // Output processing
    spawner.spawn(display::task(i2c_display, SCREENS.receiver()).unwrap());

    // Main logic: show the text in the current orientation, then wait for the next change.
    // Sending first means the text appears at start-up, before any move.
    let mut orientation = Orientation::Normal;
    loop {
        // Waits only if the queue is full.
        SCREENS
            .send(Screen {
                text: "Hello ESE",
                orientation,
            })
            .await;
        // Sleeps here until the orientation task sends a change; no polling.
        orientation = ORIENTATIONS.receive().await;
    }
}
