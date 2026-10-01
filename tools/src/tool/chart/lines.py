from dataclasses import dataclass
from html import escape
from typing import TYPE_CHECKING, Any, ClassVar

from rich.console import Group
from rich.table import Table as Grid
from rich.text import Text

from tool.chart.hue import Hue
from tool.theme.line import Line

if TYPE_CHECKING:
    from rich.console import RenderableType

    from tool.theme.theme import Theme

type Series = tuple[tuple[str, tuple[float, ...]], ...]


@dataclass(frozen=True, slots=True)
class Lines:
    """How each subject's time grows across the scales it raced at: a line per subject.

    Scales are categories, evenly spaced; the value axis starts at zero.
    """

    title: str
    unit: str
    scales: tuple[int, ...]
    series: Series

    HEIGHT: ClassVar[int] = 6
    # SVG geometry: the plot's box inside the viewBox, and how far apart end labels must sit.
    WIDTH: ClassVar[int] = 640
    TALL: ClassVar[int] = 200
    LEFT: ClassVar[int] = 64
    RIGHT: ClassVar[int] = 132
    TOP: ClassVar[int] = 28
    BOTTOM: ClassVar[int] = 28
    APART: ClassVar[int] = 13

    @property
    def top(self) -> float:
        return max((value for _, values in self.series for value in values), default=0.0) or 1.0

    def plot(self, theme: Theme, width: int) -> RenderableType:
        hue = Hue(theme.palette)
        legend = Text("  ")
        for subject, _ in self.series:
            legend.append("━ ", hue.of(subject))
            legend.append(f"{subject}   ", "subtle")
        label = max(len(f"{self.top:,.0f}"), 4)
        run = max(width - label - 4, 8)
        # Zero rides along first, in the ground's colour, so every line reads from a zero baseline
        # and any cell a real series shares with it takes that series' colour.
        plotted = ((0.0,), *(values for _, values in self.series))
        colours = (theme.palette.background, *(hue.of(subject) for subject, _ in self.series))
        grid = Grid.grid(padding=(0, 1))
        grid.add_column(width=label, justify="right", no_wrap=True)
        grid.add_column(width=run, no_wrap=True)
        axis = Text("\n" * (self.HEIGHT - 1)).join(
            (Text(f"{self.top:,.0f}", "dim"), Text("0", "dim")),
        )
        grid.add_row(axis, Line(plotted, colours, height=self.HEIGHT))
        ends = Text(f"{self.scales[0]:,}", "dim")
        ends.append(f"{self.scales[-1]:,}".rjust(max(run - len(ends), 1)), "dim")
        grid.add_row(Text(""), ends)
        return Group(
            Text.assemble((self.title, "bold"), ("  ", ""), (self.unit, "dim")),
            grid,
            legend,
        )

    def x(self, index: int) -> float:
        span = self.WIDTH - self.LEFT - self.RIGHT
        return self.LEFT + (span * index / (len(self.scales) - 1) if len(self.scales) > 1 else 0)

    def y(self, value: float) -> float:
        return self.TOP + (1 - value / self.top) * (self.TALL - self.TOP - self.BOTTOM)

    def svg(self) -> str:
        marks: list[str] = []
        for fraction in (0.0, 0.5, 1.0):
            y = self.y(self.top * fraction)
            marks.append(
                f'<line class="grid" x1="{self.LEFT}" x2="{self.WIDTH - self.RIGHT}" '
                f'y1="{y:.1f}" y2="{y:.1f}"/>'
                f'<text class="muted" x="{self.LEFT - 8}" y="{y + 4:.1f}" '
                f'text-anchor="end">{self.top * fraction:,.0f}</text>',
            )
        for index, scale in enumerate(self.scales):
            marks.append(
                f'<text class="muted" x="{self.x(index):.1f}" y="{self.TALL - 8}" '
                f'text-anchor="middle">{scale:,}</text>',
            )
        ends: list[tuple[float, str, str]] = []
        for subject, values in self.series:
            css = Hue.css(subject)
            points = " ".join(
                f"{self.x(index):.1f},{self.y(value):.1f}" for index, value in enumerate(values)
            )
            marks.append(f'<polyline class="line {css}" points="{points}"/>')
            for index, value in enumerate(values):
                tip = f"{subject} at {self.scales[index]:,}: {value:,.1f} {self.unit}"
                marks.append(
                    f'<circle class="dot {css}" cx="{self.x(index):.1f}" '
                    f'cy="{self.y(value):.1f}" r="4"><title>{escape(tip)}</title></circle>',
                )
            ends.append((self.y(values[-1]), subject, css))
        placed = -float(self.APART)
        for y, subject, css in sorted(ends):
            placed = max(y, placed + self.APART)
            marks.append(
                f'<text class="label" x="{self.WIDTH - self.RIGHT + 10}" y="{placed + 4:.1f}">'
                f'<tspan class="key {css}">━</tspan> {escape(subject)}</text>',
            )
        return (
            f'<svg class="chart" viewBox="0 0 {self.WIDTH} {self.TALL}" role="img" '
            f'aria-label="{escape(self.title)}">{"".join(marks)}</svg>'
        )

    def data(self) -> dict[str, Any]:
        return {
            "kind": "lines",
            "title": self.title,
            "unit": self.unit,
            "scales": list(self.scales),
            "series": {subject: list(values) for subject, values in self.series},
        }
