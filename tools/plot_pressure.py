# /// script
# requires-python = ">=3.10"
# dependencies = ["matplotlib"]
# ///
"""Live plot of the pressure lines that the `pressure_plot` firmware logs.

Reads probe-rs output from stdin and draws the last WINDOW_S seconds as a moving graph.
Lines that are not pressure values are passed through to the terminal.

    cd firmware
    cargo run --release --bin pressure_plot | uv run ../tools/plot_pressure.py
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
# defmt line: "<seconds since boot> [INFO ] P <pascal> (pressure_plot src/bin/...)"
LINE = re.compile(r"^\s*(\d+\.\d+)\s+\[INFO\s*\]\s+P\s+(-?\d+(?:\.\d+)?)")

samples: deque[tuple[float, float]] = deque()


def read_stdin() -> None:
    for line in sys.stdin:
        match = LINE.match(line)
        if match:
            samples.append((float(match[1]), float(match[2])))
        else:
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
    span = max(times[-1] - times[0], 1e-3)
    axes.set_title(
        f"raw {pressures[-1]:.1f} Pa   average {smooth[-1]:.1f} Pa   ({len(pressures) / span:.0f} values/s)"
    )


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
