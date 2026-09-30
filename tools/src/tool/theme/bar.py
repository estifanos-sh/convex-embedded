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
class Bar:
    """A value of a total as a smooth bar: whole cells, then one cell filled by eighths.

    Each filled cell takes its colour from its place along `gradient`; the rest of the width is
    the `track`. Without colour the track is blank, so the bar reads by its length alone.
    """

    value: float
    total: float
    gradient: Gradient
    track: str
    width: int | None = None

    @property
    def fraction(self) -> float:
        return 0.0 if self.total <= 0 else min(max(self.value / self.total, 0.0), 1.0)

    def cells(self, width: int) -> tuple[int, int]:
        """Return the whole cells filled and the eighths of the next one."""
        eighths = round(self.fraction * width * 8)
        return divmod(eighths, 8)

    def __rich_console__(self, console: Console, options: ConsoleOptions) -> Iterator[Segment]:
        width = min(self.width or options.max_width, options.max_width)
        whole, eighths = self.cells(width)
        colour = console.color_system is not None and not console.no_color
        track = Style(color=self.track) if colour else Style()
        for index in range(whole):
            yield Segment(Glyph.EIGHTHS[-1], self.fill(index, width, colour=colour))
        rest = width - whole
        if eighths and rest:
            style = self.fill(whole, width, colour=colour)
            if colour:
                style += Style(bgcolor=self.track)
            yield Segment(Glyph.EIGHTHS[eighths], style)
            rest -= 1
        if rest:
            yield Segment((Glyph.EIGHTHS[-1] if colour else " ") * rest, track)

    def fill(self, index: int, width: int, *, colour: bool) -> Style:
        if not colour:
            return Style()
        return Style(color=self.gradient.at(index / max(width - 1, 1)))
