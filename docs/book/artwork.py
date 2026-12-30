#!/usr/bin/env python3
"""Draw the cover and the part openers: a conversation between programs.

Every upright line is a program and every slanted line a message, so each picture is a sequence
diagram such as those in the book, with time running up the page. The bright path is one exchange,
followed from its first message to its last. Between the lines run columns of made-up newsprint.
Everything is seeded and original.

    python3 docs/book/artwork.py <output-directory> pdf|png
"""

from __future__ import annotations

import sys
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt  # noqa: E402
import numpy as np  # noqa: E402
from matplotlib.collections import LineCollection  # noqa: E402

PAGE_WIDTH, PAGE_HEIGHT = 7.5, 9.25  # inches
NAVY, PRINT, LINE, MESSAGE, QUIET_DOT = "#14293C", "#24425A", "#38566F", "#6F8DA6", "#A9BFD0"
EMBER, GOLD, BLUE = "#E8704E", "#DDB06A", "#8FC1E3"


def newsprint(random: np.random.Generator, columns: np.ndarray) -> LineCollection:
    """Lines of text in the columns between the programs, with gaps where a story ends."""
    strokes = []
    for left, right in zip(columns[:-1], columns[1:]):
        inner_left, inner_right = left + 0.13, right - 0.13
        height = random.uniform(-0.2, 0.2)
        while height < PAGE_HEIGHT:
            for line in range(random.integers(5, 13)):
                full = line and random.random() > 0.12
                end = inner_right if full else inner_left + (inner_right - inner_left) * random.uniform(0.35, 0.85)
                strokes.append([(inner_left, height), (end, height)])
                height += 0.075
            height += random.choice([0.16, 0.16, 0.42])
    return LineCollection(strokes, colors=PRINT, linewidths=1.5, alpha=0.62)


def exchange(random: np.random.Generator, programs: int, start: int, first: float, last: float, count: int) -> list[tuple[int, float]]:
    """The programs one conversation passes through, and when: never twice in a row at the same one."""
    at, stops = start, []
    for height in np.linspace(first, last, count):
        stops.append((at, height + random.uniform(-0.05, 0.05)))
        step = random.choice([-2, -1, 1, 2], p=[0.15, 0.35, 0.35, 0.15])
        at = at + step if 0 <= at + step < programs else at - step
    return stops


def draw(target: Path, seed: int, bright: str, programs: int = 8, quiet_until: float = 0.0) -> None:
    random = np.random.default_rng(seed)
    figure = plt.figure(figsize=(PAGE_WIDTH, PAGE_HEIGHT), facecolor=NAVY)
    axis = figure.add_axes((0, 0, 1, 1))
    axis.set_axis_off()
    axis.set(xlim=(0, PAGE_WIDTH), ylim=(0, PAGE_HEIGHT))
    columns = np.linspace(0.45, PAGE_WIDTH - 0.45, programs)
    axis.add_collection(newsprint(random, columns))
    for x in columns:
        axis.plot([x, x], [0, PAGE_HEIGHT], color=LINE, linewidth=1.0)

    ceiling = PAGE_HEIGHT - quiet_until
    for _ in range(26):  # other people's conversations
        length = random.integers(2, 6)
        first = random.uniform(-0.4, ceiling - 0.4)
        stops = exchange(random, programs, random.integers(0, programs), first, first + 0.42 * length, length + 1)
        x, y = columns[[stop[0] for stop in stops]], [stop[1] for stop in stops]
        axis.plot(x, y, color=MESSAGE, linewidth=0.9, alpha=0.5, solid_capstyle="round")
        axis.plot(x, y, "o", markersize=2.6, color=QUIET_DOT, alpha=0.7)

    stops = exchange(random, programs, 1, 0.55, ceiling - 0.55, 9)
    x, y = columns[[stop[0] for stop in stops]], [stop[1] for stop in stops]
    axis.plot(x, y, color=NAVY, linewidth=7.0, solid_joinstyle="round", solid_capstyle="round")
    axis.plot(x, y, color=bright, linewidth=2.8, solid_joinstyle="round", solid_capstyle="round")
    axis.plot(x, y, "o", markersize=7.2, markerfacecolor="white", markeredgecolor=bright, markeredgewidth=2.1)
    axis.plot(x[-1], y[-1], "o", markersize=17, markerfacecolor="none", markeredgecolor=bright, markeredgewidth=1.6)
    figure.savefig(target, dpi=190, facecolor=NAVY, metadata={"CreationDate": None} if target.suffix == ".pdf" else None)
    plt.close(figure)


def main() -> None:
    output_directory, image_format = Path(sys.argv[1]), sys.argv[2]
    output_directory.mkdir(parents=True, exist_ok=True)
    draw(output_directory / f"cover.{image_format}", 11, EMBER, quiet_until=4.1)
    for numeral, seed, bright in zip(["I", "II", "III", "IV", "V", "VI"], [3, 5, 8, 13, 21, 34], [EMBER, BLUE, GOLD, EMBER, BLUE, GOLD]):
        draw(output_directory / f"part-{numeral}.{image_format}", seed, bright, quiet_until=4.4)


if __name__ == "__main__":
    main()
