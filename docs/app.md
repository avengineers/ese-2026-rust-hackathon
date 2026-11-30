# App: Hello ESE with flip on up and down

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

```text
input processing                   main logic         output processing
pressure ──Move──> orientation ──Orientation──> app ──Screen──> display
```

Each arrow is a channel (a fixed-size queue between two tasks, like a FreeRTOS queue). Each module is one async task (like one FreeRTOS task with its own endless loop).

- `app/main.rs`: the `main` function. Sets up the hardware, creates the channels, starts the tasks. Its own loop is the main logic: it turns an orientation into a `Screen` (text plus orientation) for the display.
- `app/pressure.rs`: pressure signal chain. Owns the BME690 on I2C0, reads, averages, detects moves, sends `Move::Up` or `Move::Down`.
- `app/orientation.rs`: receives moves, finds the pairs (up then down, down then up), sends the new `Orientation::Normal` or `Orientation::UpsideDown`.
- `app/display.rs`: owns the SSD1306 on I2C1, receives a `Screen` and draws it with the given rotation.

All files are under `firmware/src/bin/`. In C terms: `app/main.rs` is `main.c`, and each `app/<name>.rs` is one `.c` file with its `.h` built in.

## Run it

```bash
cd firmware
cargo run --release --bin app
```

The log shows each detected move and each orientation change.

## Not in this first version

- Gas, humidity and temperature.
- Buttons and LEDs.
