from dataclasses import dataclass
from typing import TYPE_CHECKING, ClassVar

from rich.segment import Segment
from rich.style import Style

if TYPE_CHECKING:
    from collections.abc import Iterator

    from rich.console import Console, ConsoleOptions


@dataclass(frozen=True, slots=True)
class Line:
    """Series plotted in braille: a cell is two dot columns by four dot rows.

    Every series is resampled to the plot's dot width and scaled to one shared range, and
    consecutive points are joined by a vertical run, so a steep step reads as a line.
    """

    series: tuple[tuple[float, ...], ...]
    colours: tuple[str, ...]
    height: int = 4
    width: int | None = None

    BLANK: ClassVar[int] = 0x2800
    # The bit of each dot, by column then row within a cell (Unicode's braille numbering).
    DOTS: ClassVar[tuple[tuple[int, ...], ...]] = (
        (0x01, 0x02, 0x04, 0x40),
        (0x08, 0x10, 0x20, 0x80),
    )

    @staticmethod
    def resample(values: tuple[float, ...], count: int) -> list[float]:
        """Return `count` values read along `values` by linear interpolation."""
        if len(values) == 1 or count == 1:
            return [values[-1]] * count
        last = len(values) - 1
        sampled = []
        for index in range(count):
            place = index * last / (count - 1)
            low = min(int(place), last - 1)
            sampled.append(values[low] + (values[low + 1] - values[low]) * (place - low))
        return sampled

    def grid(self, width: int) -> tuple[list[list[int]], list[list[int]]]:
        """Return each cell's dot bits and the index of the series drawn last in it (-1: none)."""
        bits = [[0] * width for _ in range(self.height)]
        owner = [[-1] * width for _ in range(self.height)]
        drawn = [series for series in self.series if series]
        if not drawn:
            return bits, owner
        low = min(min(series) for series in drawn)
        high = max(max(series) for series in drawn)
        span = high - low or 1.0
        rows = self.height * 4 - 1
        for number, series in enumerate(self.series):
            if not series:
                continue
            points = [
                rows - round((value - low) / span * rows)
                for value in self.resample(series, width * 2)
            ]
            for x, y in enumerate(points):
                previous = points[x - 1] if x else y
                for dot in range(min(previous, y), max(previous, y) + 1):
                    cell, column = divmod(x, 2)
                    row, place = divmod(dot, 4)
                    bits[row][cell] |= self.DOTS[column][place]
                    owner[row][cell] = number
        return bits, owner

    def __rich_console__(self, console: Console, options: ConsoleOptions) -> Iterator[Segment]:
        width = min(self.width or options.max_width, options.max_width)
        colour = console.color_system is not None and not console.no_color
        bits, owner = self.grid(width)
        for row in range(self.height):
            for cell in range(width):
                series = owner[row][cell]
                style = (
                    Style(color=self.colours[series % len(self.colours)])
                    if colour and series >= 0 and self.colours
                    else Style()
                )
                yield Segment(chr(self.BLANK + bits[row][cell]), style)
            yield Segment.line()
