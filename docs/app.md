# App: air quality screens with 180 degree turn

## Current state (version 3)

- 6 screens (temperature, humidity, pressure, gas, air quality, about), stepped with the two buttons; the RGB LED rates the shown value. All values, gas included, are measured once per second.
- LED strip: LEDs 1-3 show the screen number in binary (dimmed, 1 = 001 ... 6 = 110), LED 4 stays dark as a gap, LEDs 5-10 are a level bar of the shown value (FR-12, FR-13 in `firmware/docs/display-ui.md`).
- Holding both buttons for 1 s turns the screen by 180 degrees. Holding longer does nothing more: release both buttons, then hold again for the next turn. After a turn, "next" is again the right button.
- The up-and-down gesture is switched off, because it was not reliable on the board: it missed real moves and reacted to small ones. Its code (`pressure.rs`, `orientation.rs`) is in git history at commit 0a20094. The sections below describe how it worked (versions 1 and 2).
- Modules in `firmware/src/bin/app/`: `main.rs` (main logic), `sensor.rs`, `buttons.rs`, `display.rs`, `led.rs`.

## What the app does

- The display shows the text "Hello ESE".
- When the user moves the board up and then down again (or down and then up), the text turns upside down (rotated 180 degrees).
- The next up-and-down (or down-and-up) turns it back.
- A single move alone (only up, only down) changes nothing.

## How a move is detected

Air pressure drops about 12 Pa per metre of height. The pressure chain uses the same method as `tools/plot_pressure.py`, which we already checked on the laptop:

- Read the BME690 pressure every 50 ms (20 values per second).
- Average the last 0.5 s (10 values) to remove sensor noise.
- Compare the average now with the average 1 s ago.
- A move starts when the change is above 3 Pa (about 25 cm) and ends when it falls below 1 Pa (hysteresis, like a Schmitt trigger).
- Pressure falls: the board went UP. Pressure rises: the board went DOWN.

A move is reported when it ends. My call: the second move must end within 5 s after the first one. Otherwise the first move is forgotten. Without this, lifting the board now and putting it down an hour later would flip the text.

## Modules and data flow

```mermaid
flowchart LR
    subgraph input[Input processing]
        P[pressure task] -- "MOVES queue: Move" --> O[orientation task]
    end
    O -- "ORIENTATIONS queue: Orientation" --> M[main: main logic]
    subgraph output[Output processing]
        D[display task]
    end
    M -- "SCREENS queue: Screen" --> D
```

Each arrow is a channel (a fixed-size queue between two tasks, like a FreeRTOS queue). Each module is one async task (like one FreeRTOS task with its own endless loop).

- `app/main.rs`: the `main` function. Sets up the hardware, creates the channels, starts the tasks. Its own loop is the main logic: it turns an orientation into a `Screen` (text plus orientation) for the display.
- `app/pressure.rs`: pressure signal chain. Owns the BME690 on I2C0, reads, averages, detects moves, sends `Move::Up` or `Move::Down`.
- `app/orientation.rs`: receives moves, finds the pairs (up then down, down then up), sends the new `Orientation::Normal` or `Orientation::UpsideDown`.
- `app/display.rs`: owns the SSD1306 on I2C1, receives a `Screen` and draws it with the given rotation.

All files are under `firmware/src/bin/`. In C terms: `app/main.rs` is `main.c`, and each `app/<name>.rs` is one `.c` file with its `.h` built in.

## When does what run

There is no RTOS and no preemption. Embassy has an executor, and it is a superloop:

```c
while (1) {
    for (each task) {
        if (task.ready) {
            task.ready = false;
            task.run();     // runs until the task has to wait, then returns
        }
    }
    if (no task is ready) {
        __WFE();            // sleep until an interrupt
    }
}
```

- **A task is a state machine.** The compiler turns each `async fn` into a struct that holds the local variables, plus a `run()` function with a `switch` on the current state. You write a normal loop; the compiler cuts it into states at each `.await`.
- **`.await` is the place where the task may stop.** If the thing it waits for is already there (a queue has an entry, a queue has space), the task just goes on. If not, `run()` returns to the superloop and the task stays not ready.
- **Something sets `ready` again.** An interrupt does it: the timer alarm (for `Ticker` and `Timer`) or the I2C interrupt (transfer done). Or another task does it: `send()` on a queue makes the task that waits in `receive()` on that queue ready.
- **A task runs until its next `.await` that has to wait.** No other task can interrupt it. Long work without an `.await` blocks all other tasks, like a long function in a superloop.

What this means for the app:

- `pressure`: the only periodic task. The timer interrupt makes it ready every 50 ms. It reads the sensor (and waits for I2C in between), computes the average and goes back to sleep. Only when a move ends does it `send()` a `Move`.
- `orientation`: runs only when a `Move` arrives, so a few times per gesture.
- `main` (main logic): runs once at start-up to show the first screen. After that it runs only when an `Orientation` arrives, so once per flip.
- `display`: runs only when a `Screen` arrives, so once at start-up and once per flip.

So the chain is: timer interrupt, `pressure`, then (only on a finished move) `orientation`, then (only on a pair) `main`, then `display`. In C you would call the same chain as functions from the 50 ms task; here each step is its own task, and the queues decide when the next one runs.

One up-then-down gesture, in time order:

```mermaid
sequenceDiagram
    autonumber
    participant ISR as Interrupts (timer, I2C)
    participant E as Executor (superloop)
    participant M as main
    participant P as pressure::task
    participant O as orientation::task
    participant D as display::task

    Note over ISR,D: Start-up
    E->>M: run main
    M->>M: embassy_rp::init(), i2c::I2c::new() for sensor and display
    M->>E: spawner.spawn(pressure::task(...)), only marks it ready
    M->>E: spawner.spawn(orientation::task(...)), only marks it ready
    M->>E: spawner.spawn(display::task(...)), only marks it ready
    M->>D: SCREENS.send(Screen: Hello ESE, Normal), queue has space, no wait
    M-->>E: ORIENTATIONS.receive().await, queue empty, return
    E->>P: run pressure
    P->>P: sensor.init().await
    P-->>E: ticker.next().await, return
    E->>O: run orientation
    O-->>E: moves.receive().await, queue empty, return
    E->>D: run display
    D->>D: display.init().await
    D->>D: screens.receive() gets the Screen, set_rotation(Rotate0), draw text, flush().await
    D-->>E: screens.receive().await, queue empty, return
    E->>E: no task ready, sleep (WFE)

    Note over ISR,D: Every 50 ms while the board is still
    ISR->>E: timer alarm, mark pressure ready
    E->>P: run pressure
    P->>P: sensor.read_pressure().await, starts I2C
    P-->>E: I2C busy, return
    ISR->>E: I2C done, mark pressure ready
    E->>P: run pressure
    P->>P: average, change below 3 Pa, no move
    P-->>E: ticker.next().await, return
    E->>E: sleep (WFE)

    Note over ISR,D: The board was lifted, the up move ends
    ISR->>E: timer alarm, mark pressure ready
    E->>P: run pressure (sensor read as above)
    P->>O: moves.send(Move::Up), marks orientation ready
    P-->>E: ticker.next().await, return
    E->>O: run orientation
    O->>O: first_move = Up and the time now
    O-->>E: moves.receive().await, return

    Note over ISR,D: Less than 5 s later, the board was lowered, the down move ends
    ISR->>E: timer alarm, mark pressure ready
    E->>P: run pressure (sensor read as above)
    P->>O: moves.send(Move::Down), marks orientation ready
    P-->>E: ticker.next().await, return
    E->>O: run orientation
    O->>O: Up then Down within 5 s, so a pair: orientation = UpsideDown
    O->>M: orientations.send(UpsideDown), marks main ready
    O-->>E: moves.receive().await, return
    E->>M: run main
    M->>D: SCREENS.send(Screen: Hello ESE, UpsideDown), marks display ready
    M-->>E: ORIENTATIONS.receive().await, return
    E->>D: run display
    D->>D: set_rotation(Rotate180), clear_buffer(), draw text
    D-->>E: flush().await, I2C busy, return
    ISR->>E: I2C done, mark display ready
    E->>D: run display
    D-->>E: screens.receive().await, return
```

Solid arrows are calls and queue sends. Dashed arrows are a task giving the CPU back to the executor at an `.await` that has to wait. A send on a queue does not run the receiving task at once: it only marks it ready, and the executor runs it after the current task has returned.

## Run it

```bash
cd firmware
cargo run --release --bin app
```

The log shows each detected move and each orientation change.

## Not in this first version

- Gas, humidity and temperature.
- Buttons and LEDs.

## Proposal: version 2, with the display UI from main

Status: built (commits 500ab1e, 88600c9, 479d23b). Your colleagues' work on `main` (`firmware/src/bin/display.rs`, design in `firmware/docs/display-ui.md`) shows 5 screens (temperature, humidity, pressure, gas, about), steps through them with the two buttons, rotates by 90 degrees when both buttons are held for 1 s, and shows on the RGB LED how good the shown value is (green, yellow, red; blue for pressure and About). Version 2 brings that into this app and adds the pressure gesture. Holding both buttons does not turn the screen in this app: only the gesture does.

### What changes for the user

- The app shows the 5 screens of the display UI instead of "Hello ESE". Buttons work as described in `display-ui.md`.
- Up then down (or down then up) turns the screen by 180 degrees, from any orientation (0 to 180, 90 to 270, and back).
- After every turn, gesture or buttons, "next" is again the right button (landscape) or the bottom button (portrait). This already works in their code: `ese_ui::buttons::decode()` looks at the orientation.

### Step 1: merge `main` into this branch

A merge (not a rebase), so their commits stay as they are. Five files conflict:

- `firmware/src/bme690.rs`, `firmware/src/bin/display.rs`, `firmware/src/bin/gas_sensor.rs`: take the version from `main`. Their driver replaces our `read_temperature()` / `read_pressure()` with one `measure()` call, and their display program replaces our "show temperature" version.
- `firmware/Cargo.toml`: keep both sides (their `heapless`, `bme690-compensation`, `embassy-futures`, `ese-ui`, and our `embassy-sync`). `Cargo.lock` is rebuilt by Cargo.
- `firmware/src/bin/pressure_plot.rs` (ours) then no longer builds: change it to `measure(None)` and print `pressure_pa`.

### Step 2: the app with six tasks

```mermaid
flowchart LR
    subgraph input[Input processing]
        S[sensor task] -- "MOVES: Move" --> O[orientation task]
        B[buttons task]
    end
    O -- "FLIPS: Flip" --> M[main: main logic]
    B -- "PRESSES: Press" --> M
    S -- "MEASUREMENTS: Measurement" --> M
    subgraph output[Output processing]
        D[display task]
        L[led task]
    end
    M -- "VIEWS: View" --> D
    M -- "LEDS: Leds (rating + strip)" --> L
```

- `app/pressure.rs` (sensor task): owns the BME690. Every 50 ms a fast measurement without the gas heater (`measure(None)`) feeds the move detection as today. Every 1 s one measurement with the heater (`measure(Some(Heater::DEFAULT))`, about 150 ms) goes to main for the screens. During those 150 ms the pressure chain misses about 3 readings; the averaging hides that.
- `app/orientation.rs`: same pair detection, but it sends a `Flip` request instead of its own orientation. Reason: the orientation can now change in two places (gesture and buttons), so only one place may own it, and that is main.
- `app/buttons.rs` (new): owns the two buttons. Takes over the button part of their loop (debounce, 100 ms window for "both", hold to repeat) and sends what the fingers did: `Press::Left` or `Press::Right`. Both buttons together do nothing. It does not know the orientation.
- `app/main.rs` (main logic): owns the state: current screen, orientation, last measurement. `Press::Left` / `Press::Right` go through `decode()` with the current orientation, which gives "next" or "back". `Flip` turns by 180 degrees. After each change it sends a `View` (screen, orientation, measurement) to the display.
- `app/display.rs`: owns the display. Takes over the drawing part of their loop (portrait and landscape layout) and draws each `View`.
- `app/led.rs` (new): owns the RGB LED (PWM on GPIO 21, 22, 23) and the LED strip (GPIO 20 .. 11). Takes over the LED part of their loop. For each `Leds` message it sets the RGB color from the `Rating` and the 10 strip LEDs from the pattern. Main computes both with `ese_ui::rating::rate()` and `ese_ui::bar::pattern()`, because it has the screen, the orientation and the measurement. The RGB LED and the strip are in one task because strip LED 1 (GPIO 20) and red (GPIO 21) share PWM slice 2.

Their `ui/` crate (`Screen`, `Orientation`, `decode()`, `repeat_delay_ms()`, `write_fixed()`, `rate()`) and its tests are used as they are. Their `display.rs` program stays as it is, so they can still run it.

### Step 3: test on the board

The manual tests M1 to M12 from `display-ui.md`, plus: up-and-down gesture in landscape and in portrait, and after each gesture "next" is the right or bottom button.

{==## Gas reading every 3 s

Found on the board after version 2: the screen turned by itself. The gas heater (300 °C for 100 ms) warms the sensor by about 1 °C, and for about 0.7 s after that the pressure is off by up to 30 Pa, which looks like a move. With a gas reading every second, this happened all the time.

Decision: gas every 3 s (as Bosch's BSEC library does in its low-power mode). After each gas reading the move detection is frozen for 0.8 s. It is frozen, not reset, so a real move that goes on after the pause still shows up against the average from before. Temperature, humidity and pressure on the screen still refresh every second; the Gas screen shows the last gas value until the next one. Constants: `GAS_EVERY` and `FREEZE_N` in `app/pressure.rs`.
