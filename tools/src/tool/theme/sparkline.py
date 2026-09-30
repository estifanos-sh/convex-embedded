from dataclasses import dataclass
from typing import TYPE_CHECKING

from rich.segment import Segment
from rich.style import Style

from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from collections.abc import Iterator

    from rich.console import Console, ConsoleOptions

    from tool.theme.gradient import Gradient


@dataclass(frozen=True, slots=True)
class Sparkline:
    """Values as one row of rising blocks, the last `width` of them, coloured by height."""

    values: tuple[float, ...]
    gradient: Gradient
    width: int | None = None

    def levels(self, width: int) -> list[int]:
        """Return each shown value's level, 0 to 7, scaled from zero to the shown maximum.

        A flat line, however high, sits on the lowest level: a history that never moved is a
        baseline, never a solid bar.
        """
        shown = self.values[-width:] if width else ()
        if not shown or min(shown) == max(shown):
            return [0] * len(shown)
        low, high = min(0, *shown), max(shown)
        top = len(Glyph.LEVELS) - 1
        return [round((value - low) / (high - low) * top) for value in shown]

    def __rich_console__(self, console: Console, options: ConsoleOptions) -> Iterator[Segment]:
        width = min(self.width or options.max_width, options.max_width)
        colour = console.color_system is not None and not console.no_color
        top = len(Glyph.LEVELS) - 1
        for level in self.levels(width):
            style = Style(color=self.gradient.at(level / top)) if colour else Style()
            yield Segment(Glyph.LEVELS[level], style)
