# /// script
# requires-python = ">=3.10"
# dependencies = ["matplotlib"]
# ///
"""Live plot of the pressure lines that the `pressure_plot` firmware logs.

Reads probe-rs output from stdin and draws the last WINDOW_S seconds as a moving graph.
Lines that are not pressure values are passed through to the terminal.

    cd firmware
    cargo run --release --bin pressure_plot | uv run ../tools/plot_pressure.py

Slow up and down moves of the board are shaded in the graph (green UP, red DOWN).
With the `app` firmware, each screen turn by the gesture is drawn as a vertical line:

    cargo run --release --bin app | uv run ../tools/plot_pressure.py

Check the detection on made-up data: uv run tools/plot_pressure.py --selftest
"""

import re
import sys
import threading
from collections import deque

import matplotlib.pyplot as plt
from matplotlib.animation import FuncAnimation

WINDOW_S = 20.0
# Moving average over this many seconds. Slow up and down moves (a second or more) pass,
# faster sensor noise is averaged out. Larger = smoother but slower to react.
SMOOTH_S = 0.5
# Move detection: compare the average now with the average LAG_S seconds ago.
# Air pressure drops about 12 Pa per metre, so 3 Pa is about 25 cm.
# A move starts above START_PA and ends below END_PA (hysteresis, like a Schmitt trigger).
LAG_S = 1.0
START_PA = 3.0
END_PA = 1.0
# defmt line: "<seconds since boot> [INFO ] P <pascal> (pressure_plot src/bin/...)"
LINE = re.compile(r"^\s*(\d+\.\d+)\s+\[INFO\s*\]\s+P\s+(-?\d+(?:\.\d+)?)")

# app firmware: "<seconds> [INFO ] gesture: rotation 180 deg (app src/bin/...)"
ROTATION = re.compile(r"^\s*(\d+\.\d+)\s+\[INFO\s*\]\s+gesture: rotation (\d+) deg")

samples: deque[tuple[float, float]] = deque()
rotations: deque[tuple[float, int]] = deque()


def read_stdin() -> None:
    for line in sys.stdin:
        match = LINE.match(line)
        if match:
            samples.append((float(match[1]), float(match[2])))
            continue
        rotation = ROTATION.match(line)
        if rotation:
            rotations.append((float(rotation[1]), int(rotation[2])))
        sys.stderr.write(line)


def moving_average(times: list[float], values: list[float]) -> list[float]:
    """Average of the values in the last SMOOTH_S seconds, for each sample."""
    averages = []
    start = 0
    total = 0.0
    for end, value in enumerate(values):
        total += value
        while times[end] - times[start] > SMOOTH_S:
            total -= values[start]
            start += 1
        averages.append(total / (end - start + 1))
    return averages


def detect_moves(times: list[float], averages: list[float]) -> list[tuple[float, float, str]]:
    """Find slow moves as (start, end, "UP" or "DOWN"). Pressure falls when the board goes up."""
    moves = []
    state = None
    start = 0.0
    past = 0  # index of the sample about LAG_S seconds before the current one
    for now, (time, average) in enumerate(zip(times, averages)):
        while past + 1 < now and times[past + 1] <= time - LAG_S:
            past += 1
        if time - times[0] < LAG_S:
            continue
        change = average - averages[past]
        if state is None:
            if abs(change) > START_PA:
                state = "UP" if change < 0 else "DOWN"
                start = times[past]
        elif abs(change) < END_PA:
            moves.append((start, time, state))
            state = None
    if state is not None:
        moves.append((start, times[-1], state))
    return moves


def self_test() -> None:
    import random

    random.seed(1)
    rate = 20  # values per second, slower than the real sensor to be on the safe side
    times = [i / rate for i in range(12 * rate)]

    def height(t: float) -> float:  # metres: up 0.75 m from 2 s to 3.5 s, down from 7 s to 8.5 s
        return min(max(t - 2, 0), 1.5) / 2 - min(max(t - 7, 0), 1.5) / 2

    for scale, expected in ((1.0, ["UP", "DOWN"]), (0.0, [])):
        pressures = [100000 - 12 * scale * height(t) + random.gauss(0, 1.3) for t in times]
        moves = detect_moves(times, moving_average(times, pressures))
        assert [kind for _, _, kind in moves] == expected, moves
    print("self-test passed")


def update(_frame: int) -> None:
    if not samples:
        return
    newest = samples[-1][0]
    while samples and samples[0][0] < newest - WINDOW_S:
        samples.popleft()
    times, pressures = map(list, zip(*list(samples)))
    smooth = moving_average(times, pressures)
    raw_line.set_data(times, pressures)
    smooth_line.set_data(times, smooth)
    axes.set_xlim(newest - WINDOW_S, newest)
    low, high = min(pressures), max(pressures)
    margin = max((high - low) * 0.1, 1.0)
    axes.set_ylim(low - margin, high + margin)
    for artist in move_artists:
        artist.remove()
    move_artists.clear()
    while rotations and rotations[0][0] < newest - WINDOW_S:
        rotations.popleft()
    for time, degrees in list(rotations):  # copy: the reader thread may append meanwhile
        move_artists.append(axes.axvline(time, color="black", linewidth=2))
        move_artists.append(
            axes.text(time, 0.85, f" {degrees}°", fontweight="bold", transform=axes.get_xaxis_transform())
        )
    for start, end, kind in detect_moves(times, smooth):
        color = "green" if kind == "UP" else "red"
        move_artists.append(axes.axvspan(start, end, color=color, alpha=0.2))
        move_artists.append(
            axes.text(start, 0.95, kind, color=color, fontweight="bold", transform=axes.get_xaxis_transform())
        )
    span = max(times[-1] - times[0], 1e-3)
    axes.set_title(
        f"raw {pressures[-1]:.1f} Pa   average {smooth[-1]:.1f} Pa   ({len(pressures) / span:.0f} values/s)"
    )


if "--selftest" in sys.argv:
    self_test()
    sys.exit()

move_artists: list = []
threading.Thread(target=read_stdin, daemon=True).start()

figure, axes = plt.subplots()
(raw_line,) = axes.plot([], [], linewidth=1, alpha=0.6, label="raw")
(smooth_line,) = axes.plot([], [], linewidth=2, label=f"average over {SMOOTH_S} s")
axes.legend(loc="upper left")
axes.set_xlabel("time since board start [s]")
axes.set_ylabel("pressure [Pa]")
axes.ticklabel_format(useOffset=False)
axes.grid(True)
animation = FuncAnimation(figure, update, interval=50, cache_frame_data=False)
plt.show()
