# Display UI: screens, buttons and rotation

Firmware program: `firmware/src/bin/display.rs` · UI logic crate: `ui/` (`ese-ui`, at the repo root)
Paths below: `src/...` is inside `firmware/`, `ui/...` and `bme690-compensation/...` are at the repo root.
Run on the board: `cargo run --bin display` (from `firmware/`)
Run the unit tests: `cd ui && cargo test` (and `cd bme690-compensation && cargo test` for the sensor math)

## 1. Overview

The display program shows the sensor readings of the ESE 2026 board on the
128 × 64 px OLED, one value per screen. The two user buttons switch between
screens, and the screen can be turned in all four directions so the board can be
used in any orientation.

## 2. Requirements

| ID | Requirement |
|---|---|
| FR-1 | Show 6 screens: Temperature, Humidity, Pressure, Gas, Air quality, About |
| FR-2 | The "next" button goes to the next screen; after the last comes the first |
| FR-3 | The "back" button goes to the previous screen; before the first comes the last |
| FR-4 | Holding a button keeps stepping. The first step stays long enough to read, then it speeds up the longer the button is held |
| FR-5 | Holding both buttons for 1 s turns the screen 90° clockwise; holding longer keeps turning |
| FR-6 | In every orientation the layout fits the screen (landscape 128 × 64, portrait 64 × 128) |
| FR-7 | In every orientation "next" is the button on the right (landscape) or at the bottom (portrait) |
| FR-8 | The shown value refreshes every second without a button press |
| FR-9 | Button bounce must not cause extra steps; pressing both buttons must not cause a step |
| FR-10 | The RGB LED rates the shown value: green = good, yellow = borderline, red = bad; blue = info, not rated (pressure, gas heater not stable, air quality warming up, About screen); off after a failed measurement |
| FR-11 | The Air quality screen shows the gas resistance in percent of the highest one since the warm-up (100 % = cleanest air since power-on); during the first 5 minutes after power-on it shows `warm-up` (the `app` program without `%`), without a gas value `--` |
| FR-12 | LEDs 5–10 of the LED strip show the shown value as a level bar: more LEDs = higher value within its range; empty on the About screen, while the gas heater isn't stable, while the air-quality index warms up and after a failed measurement; the bar fills from the viewer's left (landscape) or bottom (portrait); LED 4 stays dark as a gap |
| FR-13 | LEDs 1–3 of the LED strip show the current screen number in binary, most significant bit first (1 = 001 … 6 = 110), dimmed so they read as a label next to the bar |
| NFR-1 | No heap, no floating point (`no_std`, fixed-point integers) |
| NFR-2 | The CPU sleeps while waiting (interrupt-driven, no busy polling) |
| NFR-3 | UI logic is testable on a PC without hardware |

All values come from one BME690 forced-mode measurement (`bme.measure()`, from the
`bme690-compensation` work). Shown as: temperature 2 decimals (°C), humidity 1 decimal (%),
pressure 1 decimal (hPa), gas whole kOhm (`--` while the heater isn't stable yet), air
quality whole percent (`warm-up` in the first 5 minutes; the `app` program leaves out the `%` there).

## 3. User guide

| Action | Result |
|---|---|
| Tap "next" (normally RIGHT, USER2) | next screen |
| Tap "back" (normally LEFT, USER1) | previous screen |
| Hold one button | keeps stepping: 1 s, then 0.8 s, 0.5 s, 0.2 s, finally 0.1 s per screen |
| Hold both buttons 1 s | screen turns 90° clockwise |
| Keep holding both | turns again every second; release when upright |

The RGB LED shows how good the value on the screen is:

| Screen | Green | Yellow | Red | Blue / off |
|---|---|---|---|---|
| Temperature | 19–24 °C | 17–19 / 24–26 °C | otherwise | — |
| Humidity | 40–60 % | 30–40 / 60–70 % | otherwise | — |
| Pressure | — | — | — | blue (weather, not room air) |
| Gas | > 50 kOhm | 10–50 kOhm | < 10 kOhm | blue while `--` |
| Air quality | ≥ 80 % | 50–79 % | < 50 % | blue while `warm-up` or `--` |
| About | — | — | — | blue (info) |

The LED strip (10 single-color blue LEDs) works without the display (`ui/src/bar.rs`):

```text
 LED:   1  2  3   4   5  6  7  8  9  10      (GPIO20 ... GPIO11, left to right)
       [0  0  1]  ·  [▮  ▮  ▮  ▯  ▯  ▯]
        └──┬──┘   │   └── level bar: how high the shown value is (6 LEDs = 100 %)
           │      └────── always off: gap between the two parts
           └───────────── screen number in binary, MSB first, dimmed (15 % brightness)
```

| Screen | LEDs 1–3 | 0 bar LEDs at | all 6 bar LEDs at |
|---|---|---|---|
| 1 Temperature | `001` | 10 °C | 35 °C |
| 2 Humidity | `010` | 0 % | 100 % |
| 3 Pressure | `011` | 950 hPa | 1050 hPa |
| 4 Gas | `100` | 0 kOhm | 200 kOhm (more LEDs = cleaner air) |
| 5 Air quality | `101` | 0 % | 100 % (empty while warming up) |
| 6 About | `110` | — (empty) | — |

The binary LEDs always stay at the left end of the strip, so the bit order never
changes. They are dimmed with PWM (`SCREEN_LED_BRIGHTNESS_PERCENT` in `bar.rs`); GPIO20
shares PWM slice 2 with the RGB LED's red channel (GPIO21), so that slice drives both.
The bar fills from the viewer's left (landscape) or bottom (portrait).

The limits are rough indoor-comfort values in `ui/src/rating.rs`. The sensor reads a
bit warm (see section 7), and gas resistance differs from sensor to sensor; a real
air-quality index needs Bosch's BSEC library.

The Air quality screen is relative, not absolute: it compares each gas reading with the
highest resistance since the warm-up (`ui/src/air_quality.rs`). 100 % means as clean as the
cleanest moment since power-on; breath, cooking or a felt-tip pen near the sensor push it
down. It is no CO2 value, it starts again after every reset, and it does not correct for
humidity, which also lowers the resistance.

## 4. Architecture

The code is split into layers. Only the top layer knows about hardware timing and
pins; the decisions live in a separate, hardware-independent crate.

```mermaid
flowchart TB
    subgraph APP["Application: src/bin/display.rs"]
        LOOP["Main loop<br/>read → draw → wait → decide"]
    end

    subgraph UI["UI logic: ui/ at repo root (ese-ui crate, no dependencies, unit-tested)"]
        SCREEN["screen.rs<br/>Screen enum, next/prev, titles, units"]
        BUTTONS["buttons.rs<br/>decode(), repeat_delay_ms(), timing constants"]
        ORIENT["orientation.rs<br/>Orientation, rotate_cw(), button mapping"]
        FORMAT["format.rs<br/>write_hundredths()"]
        RATING["rating.rs<br/>rate(), Rating → LED color"]
        BAR["bar.rs<br/>screen_bits(), level_for(), pattern() → LED strip"]
        AIR["air_quality.rs<br/>AirQualityIndex, write_text()"]
    end

    subgraph DRV["Drivers"]
        BME["src/bme690.rs + bme690-compensation/<br/>BME690 driver (all values)"]
        SSD["ssd1306 + embedded-graphics<br/>display driver, fonts, shapes"]
        HAL["embassy-rp<br/>GPIO, I2C, interrupts"]
        TIME["embassy-time / embassy-futures<br/>Timer, select"]
    end

    subgraph HW["Hardware: RP2354 board"]
        B1["USER1 / GPIO8"]
        B2["USER2 / GPIO9"]
        SENS["BME690<br/>I2C0: GPIO4/5"]
        OLED["SSD1306 OLED<br/>I2C1: GPIO26/27"]
        RGB["RGB LED<br/>GPIO21/22/23"]
        STRIP["LED strip, 10 LEDs<br/>GPIO20..GPIO11"]
    end

    LOOP --> SCREEN & BUTTONS & ORIENT & FORMAT & RATING & AIR & BAR
    LOOP --> BME & SSD & HAL & TIME
    BME --> HAL
    SSD --> HAL
    HAL --> B1 & B2 & SENS & OLED & RGB & STRIP
```

### File map

| File | Responsibility |
|---|---|
| `src/bin/display.rs` | Hardware setup, main loop, drawing, waiting on buttons/timers |
| `src/bme690.rs` | BME690 sensor driver (shared library, used by several programs) |
| `ui/src/screen.rs` | Which screens exist, their order, titles and units |
| `ui/src/buttons.rs` | What a button combination means; all timing values |
| `ui/src/orientation.rs` | The 4 orientations and which button is "next" in each |
| `ui/src/format.rs` | Fixed-point number to text (`2345` → `"23.45"`) |
| `ui/src/rating.rs` | Good / borderline / bad limits per screen and the LED color for each |
| `ui/src/bar.rs` | Strip layout (3 dimmed binary screen LEDs + gap + 6-LED bar), screen number in binary, value ranges per screen, how many bar LEDs to light and from which end |
| `ui/src/air_quality.rs` | Relative air-quality index: warm-up, highest gas resistance since then, percent, text |
| `bme690-compensation/` | BME690 calibration + compensation math, host-tested (separate team work) |
| `ui/rust-toolchain.toml` | Same compiler as the firmware, but no RP2354 target: `cargo test` in `ui/` builds for the PC (same setup as `bme690-compensation/`) |

## 5. Design

### 5.1 Main loop

One async task runs everything. It sleeps in `select3`/`select` until a button
interrupt or a timer wakes it.

```mermaid
flowchart TD
    A["Measure all values<br/>(BME690 forced mode, ~150 ms)"] --> B["Draw: clear buffer, border,<br/>title, value, page '1/5'"]
    B --> C["flush() → display<br/>RGB LED = rate(screen, values)"]
    C --> D{"select3:<br/>left low / right low / 1 s"}
    D -- "1 s timeout" --> A
    D -- "button down" --> E["Wait 100 ms (fresh press)<br/>or 30 ms (repeating)"]
    E --> F["decode(left, right, orientation)"]
    F -- "None" --> A
    F -- "Next / Back" --> G["screen = next() / prev()"]
    G --> H{"select: released /<br/>repeat_delay_ms(count)"}
    H -- "released" --> I["debounce 30 ms, count = 0"] --> A
    H -- "still held" --> A
    F -- "Both" --> J{"select3: left up / right up / 1 s"}
    J -- "1 s held" --> K["orientation.rotate_cw()<br/>display.set_rotation()"] --> A
    J -- "lifted early" --> L["wait until both up, debounce"] --> A
```

### 5.2 Button behaviour as a state machine

```mermaid
stateDiagram-v2
    [*] --> Idle
    Idle --> Settling: a button goes low
    Idle --> Idle: 1 s timeout (redraw)
    Settling --> Idle: nothing pressed (bounce)
    Settling --> Stepping: one button
    Settling --> BothHeld: both buttons
    Stepping --> Stepping: still held after repeat delay (step again, faster)
    Stepping --> Idle: released
    BothHeld --> BothHeld: held 1 s (rotate 90°)
    BothHeld --> WaitRelease: one finger lifted
    WaitRelease --> Idle: both released
```

### 5.3 Timing

All values are in `ui/src/buttons.rs`.

| Constant | Value | Purpose |
|---|---|---|
| `DEBOUNCE_MS` | 30 ms | let contacts settle after press/release |
| `BOTH_WINDOW_MS` | 100 ms | time for the second finger to land before deciding "one or both" |
| `ROTATE_HOLD_MS` | 1000 ms | hold both this long to rotate |
| `REFRESH_MS` | 1000 ms | redraw interval without input |
| `repeat_delay_ms(n)` | 1000 → 800 → 500 → 200 → 100 ms | hold-to-repeat with acceleration (n = steps so far) |

### 5.4 Layouts

```
Landscape (0° / 180°), 128 × 64        Portrait (90° / 270°), 64 × 128
┌───────────────────┐                  ┌────────┐
│    Temperature    │ y=16 small       │  Temp  │ y=20 small (short title)
│     23.45 C       │ y=40 big         │ 23.45  │ y=60 big (number)
│        1/5        │ y=57 small       │   C    │ y=78 small (unit)
└───────────────────┘                  │  1/5   │ y=120 small
                                       └────────┘
```

Size limits (3 px border on each side): small font 6 px wide, big font 9 px wide.
Landscape fits 20 small / 13 big characters, portrait 9 small / 6 big characters.
Unit tests check that all titles and typical temperatures fit.

### 5.5 Orientation and button mapping

| Orientation | USER1 (GPIO8) | USER2 (GPIO9) | Layout |
|---|---|---|---|
| 0° | back | next | landscape |
| 90° | next | back | portrait |
| 180° | next | back | landscape |
| 270° | back | next | portrait |

The board has no orientation sensor, so the user picks the orientation with the
both-buttons gesture. The rotation itself is done by the SSD1306 driver
(`set_rotation`), which also swaps the reported width/height; the layout reads
the size from `display.bounding_box()`.

### 5.6 Design decisions

| Decision | Why |
|---|---|
| UI logic in a separate crate without dependencies | Can be compiled and unit-tested on the PC; firmware stays focused on hardware |
| Own `Orientation` enum instead of the driver's `DisplayRotation` | Keeps `ese-ui` independent of the display driver |
| `Screen` as an enum instead of an index | The compiler checks every screen is handled in every `match`; no invalid index |
| One task with `select` instead of several tasks | Only one thing happens at a time here; simpler, no shared state |
| Wait for button **level** (`wait_for_low`) instead of **edge** | A held button returns immediately, which gives hold-to-repeat for free |
| 100 ms window before deciding one vs. both | Prevents an accidental step when pressing both |
| Wait until both buttons are released after the gesture | Prevents the last finger from counting as a step |
| Fixed-point integers (1/100 °C) | No floating point needed on the MCU; exact and fast |
| `heapless::String` for text | Fixed size on the stack, no heap allocator in `no_std` |

## 6. Testing

### 6.1 Unit tests (PC, no hardware)

```bash
cd ui
cargo test
```

`ui/` lives outside `firmware/`, so it isn't affected by the firmware's RP2354 target and
builds for your PC (same convention as `bme690-compensation/`).
58 tests in the `ese-ui` crate:

| Module | What is tested | Requirements |
|---|---|---|
| `screen` | next/prev wrap around, next∘prev = identity, one full round visits all, 1-based numbers, titles fit both layouts | FR-1, FR-2, FR-3, FR-6, FR-11 |
| `buttons` | decode in normal and upside-down orientation, both/none independent of orientation, the two buttons always do opposite things, repeat delay never grows, readable first step, minimum delay, timing constants consistent, refresh interval | FR-4, FR-5, FR-7, FR-8, FR-9 |
| `orientation` | 4 turns return to start, each turn adds 90°, portrait only at 90°/270°, opposite orientations swap the buttons | FR-5, FR-6, FR-7 |
| `format` | positive, negative (`-0.05`), zero, extreme values (`i32::MIN/MAX`), typical temperatures fit portrait width | FR-6, NFR-1 |
| `rating` | temperature, humidity, gas and air-quality bands including the exact limits, every screen has a rating, all colors distinct and "off" is dark, yellow uses dimmed green | FR-10, FR-11 |
| `bar` | layout 3 + gap + 6 LEDs, gap always dark, binary LEDs dimmed but visible, screen numbers in binary MSB first, every screen has its own non-zero code, code is shown in every orientation, level clamped to 0..6, rounds to the nearest LED, never drops when the value rises, typical values give half a bar, empty bar for About/errors/unstable gas/air-quality warm-up, exact number of bar LEDs lit, one solid block from one end, upside down fills from the other end, code and bar never affect each other | FR-12, FR-13 |
| `air_quality` | warm-up until 5 min, first reading after it is 100 %, percent of the highest since warm-up, a new highest is 100 %, warm-up readings don't count, missing gas is unknown, rounding at the largest resistance, short text fits portrait, `%` only with a percent value | FR-11 |

### 6.2 Manual tests on the board

These need the real hardware (buttons, display, timing). Run `cargo run --bin display`
and watch the RTT log in the terminal.

| # | Steps | Expected | Verifies |
|---|---|---|---|
| M1 | Power up | Screen "Temperature", plausible value, "1/5" | FR-1 |
| M2 | Breathe on the sensor, wait | Temperature rises within a few seconds | FR-8 |
| M3 | Tap next 5 times | 2/5 … 5/5, then 1/5; log `NEXT -> screen n` | FR-1, FR-2 |
| M4 | Tap back at 1/5 | 5/5 | FR-3 |
| M5 | Hold next for 10 s | Steps slowly at first, then faster | FR-4 |
| M6 | Tap quickly 10 times | Exactly 10 steps, no doubles | FR-9 |
| M7 | Press both briefly (< 1 s) | No step, no rotation | FR-5, FR-9 |
| M8 | Hold both 1 s | Rotates to 90°, portrait layout, log `rotation 90 deg` | FR-5, FR-6 |
| M9 | Keep holding both | 180°, 270°, 0° every second | FR-5 |
| M10 | In each orientation, press the right/bottom button | Goes to the next screen | FR-7 |
| M11 | In portrait and landscape, visit all screens | No text cut off at the border | FR-6 |
| M12 | Visit all screens; then breathe on the sensor on the Humidity screen | LED color matches the table in section 3 for each screen; humidity LED turns yellow/red as the value rises | FR-10 |
| M13 | Power up, go to Air quality; wait 5 minutes; then breathe on the sensor for a few seconds | `warm-up` with a blue LED for 5 minutes (`app`: no `%`), then about 100 % (green); the breath pushes it down (yellow or red), then it recovers within a minute | FR-10, FR-11 |
| M14 | Visit all screens; on the Temperature screen breathe on the sensor; rotate the board to 180° and 90° | LED 4 always dark; About shows no bar; temperature bar grows by about 1 LED; bar (LEDs 5–10) always grows from the viewer's left / bottom | FR-12 |
| M15 | Step through all 6 screens with "next"; watch the RGB LED at the same time | LEDs 1–3 show 001, 010, 011, 100, 101, 110 (then 001 again), clearly dimmer than the bar; RGB LED colors unchanged | FR-10, FR-13 |

Inspections (checked by reading code or running a command, not by using the board):

| # | Check | Expected | Verifies |
|---|---|---|---|
| I1 | Every wait in the main loop of `display.rs` is an `.await` on a pin or timer | No busy loops; CPU sleeps between events | NFR-2 |
| I2 | `cargo build --bins` in `firmware/` and `cargo test` in `ui/` | Firmware builds as `no_std` without a heap; tests run on the PC | NFR-1, NFR-3 |

### 6.3 Not covered by automated tests

- Drawing and real pixel positions (needs the display)
- Button timing, debouncing and interrupts (needs real buttons)
- The BME690 I2C driver (`src/bme690.rs`); its compensation math is tested separately
  in `bme690-compensation/tests/` (not part of this document's traceability)

### 6.4 Traceability matrix

Requirement → code that implements it → tests that verify it.

| Req | Implemented in | Unit tests | Manual / inspection |
|---|---|---|---|
| FR-1 | `screen.rs`: `Screen`; `display.rs`: step 1 | `going_round_once_visits_every_screen`, `numbers_are_one_based` | M1, M3 |
| FR-2 | `screen.rs`: `next`; `display.rs`: one-button branch | `next_walks_forward_and_wraps`, `next_then_prev_returns_to_start_for_every_screen`, `going_round_once_visits_every_screen` | M3 |
| FR-3 | `screen.rs`: `prev`; `display.rs`: one-button branch | `prev_walks_back_and_wraps_without_underflow`, `next_then_prev_returns_to_start_for_every_screen` | M4 |
| FR-4 | `buttons.rs`: `repeat_delay_ms`; `display.rs`: one-button branch | `repeat_gets_faster_and_never_slower`, `repeat_has_readable_start_and_a_minimum` | M5 |
| FR-5 | `orientation.rs`: `rotate_cw`; `buttons.rs`: `ROTATE_HOLD_MS`, `decode`; `display.rs`: both-held branch, `to_display_rotation` | `four_turns_return_to_start`, `each_turn_adds_90_degrees`, `both_and_none_ignore_orientation`, `timing_values_are_sane` | M7, M8, M9 |
| FR-6 | `screen.rs`: `title_long`, `title_short`; `orientation.rs`: `is_portrait`; `display.rs`: step 2 | `short_titles_fit_portrait_width`, `long_titles_fit_landscape_width`, `portrait_only_at_90_and_270`, `typical_temperatures_fit_portrait_width` | M8, M11 |
| FR-7 | `orientation.rs`: `left_button_is_next`; `buttons.rs`: `decode` | `decode_normal_orientation`, `decode_upside_down_swaps_buttons`, `each_button_does_the_opposite_of_the_other`, `opposite_orientations_have_opposite_button_mapping`, `normal_orientation_has_right_button_as_next` | M10 |
| FR-8 | `buttons.rs`: `REFRESH_MS`; `display.rs`: steps 1 and 3 | `values_refresh_at_least_every_second` | M2 |
| FR-9 | `buttons.rs`: `DEBOUNCE_MS`, `BOTH_WINDOW_MS`, `decode`; `display.rs`: step 4, both-held branch | `both_and_none_ignore_orientation`, `timing_values_are_sane` | M6, M7 |
| FR-10 | `rating.rs`: `rate`, `rate_temperature`, `rate_humidity`, `rate_gas`, `rate_air_quality`, `Rating::rgb_percent`, `YELLOW_GREEN_PERCENT`; `display.rs`: step 2b (PWM) | `temperature_bands_and_limits`, `humidity_bands_and_limits`, `gas_higher_resistance_is_better`, `air_quality_bands_and_limits`, `every_screen_has_a_rating`, `colors_are_distinct_and_off_is_dark`, `yellow_has_dimmed_green` | M12, M13 |
| FR-11 | `air_quality.rs`: `AirQualityIndex::update`, `write_text`, `unit`; `screen.rs`: `Screen::AirQuality`; `rating.rs`: `rate_air_quality`; `display.rs` and `app/main.rs`, `app/display.rs`: feed and show the index | `reports_warming_up_until_five_minutes_after_power_on`, `first_reading_after_warm_up_is_100_percent`, `shows_the_reading_relative_to_the_highest_since_warm_up`, `a_new_highest_reading_is_100_percent`, `readings_during_the_warm_up_do_not_set_the_baseline`, `a_missing_gas_value_after_warm_up_is_unknown`, `rounds_down_and_handles_the_largest_resistance`, `writes_percent_warm_up_and_unknown_as_short_text`, `percent_sign_only_with_a_percent_value`, `air_quality_bands_and_limits`, `next_walks_forward_and_wraps` | M13 |
| FR-12 | `bar.rs`: `level`, `level_for`, `pattern`, `GAP_LED`; `display.rs`: step 2c (strip GPIOs); `app/main.rs` (pattern), `app/led.rs` (strip GPIOs) | `layout_is_three_binary_leds_a_gap_and_a_six_led_bar`, `gap_is_always_dark`, `level_is_clamped_to_the_bar`, `level_rounds_to_the_nearest_led`, `level_never_decreases_when_the_value_rises`, `typical_values_give_about_half_a_bar`, `empty_bar_for_about_errors_and_unstable_gas`, `bar_lights_exactly_the_requested_number`, `bar_is_one_solid_block_from_one_end_of_the_bar`, `upside_down_fills_the_bar_from_the_other_end`, `screen_code_and_bar_never_affect_each_other` | M14 |
| FR-13 | `bar.rs`: `screen_bits`, `pattern`, `SCREEN_LED_BRIGHTNESS_PERCENT`; `display.rs`: step 2c (PWM slices 1 and 2); `app/main.rs`, `app/led.rs` (PWM slices 1 and 2) | `screen_numbers_in_binary_msb_first`, `every_screen_has_its_own_non_zero_code`, `pattern_starts_with_the_screen_code_in_every_orientation`, `binary_leds_are_dimmed_but_visible`, `layout_is_three_binary_leds_a_gap_and_a_six_led_bar`, `gap_is_always_dark`, `screen_code_and_bar_never_affect_each_other` | M15 |
| NFR-1 | `lib.rs`: `no_std`; `format.rs`: `write_hundredths` | `positive_values`, `negative_values_keep_their_sign`, `extreme_values_do_not_panic` | I2 |
| NFR-2 | `display.rs`: step 3 | — | I1 |
| NFR-3 | `lib.rs` (crate without hardware dependencies) | the whole `ese-ui` test suite | I2 |

### 6.5 How traceability is kept up to date

Convention (plain text, no tools needed):

- Code that implements a requirement gets a comment `Implements: FR-x` (several IDs separated by commas)
- Every unit test gets a doc comment `/// Verifies: FR-x` above `#[test]`
- Manual tests and inspections list their IDs in the "Verifies" column above
- New requirement: add a row to section 2 **and** to the matrix in 6.4

Check that nothing is missing:

```bash
cd firmware
./scripts/check-traceability.sh
```

The script reads the requirement IDs from section 2 and fails if a requirement has
no `Implements:` tag, has no unit or manual test, or if a tag points to an ID that
doesn't exist. It only uses `grep`, so it needs nothing installed (on Windows, run
it in Git Bash).

## 7. Limitations and future work

- Every redraw does a full measurement with the gas heater on (~150 ms); the heater
  slightly warms the sensor, so temperature reads a bit above room temperature
- No automatic orientation: an accelerometer on the expansion header could call
  `set_rotation` automatically
- The portrait button mapping assumes the driver rotates clockwise; verify with M10
- Orientation is not saved; after a reset it starts at 0°
- The LED limits are rough comfort values, not a calibrated air-quality index (that
  needs Bosch's BSEC library); the red LED glows faintly even when "off"
- The air-quality index is relative to the best air since power-on: in a room that was
  already stuffy at power-on, that stuffy air counts as 100 %. It does not correct for
  humidity, and it forgets its baseline at every reset
- The blue LED strip is not used yet (e.g. a bar showing where the value sits in its range)
