from dataclasses import dataclass
from html import escape
from typing import TYPE_CHECKING, Any, ClassVar

from rich.console import Group
from rich.padding import Padding
from rich.table import Table as Grid
from rich.text import Text

from tool.chart.hue import Hue
from tool.suite.linear import Linear
from tool.theme.bar import Bar
from tool.theme.glyph import Glyph
from tool.theme.gradient import Gradient

if TYPE_CHECKING:
    from rich.console import RenderableType

    from tool.theme.theme import Theme

type Entries = tuple[tuple[str, float], ...]


@dataclass(frozen=True, slots=True)
class Bars:
    """A bar per subject in each group (a phase, or a scale), on one shared length scale.

    Each group's fastest contender is marked; the floor is drawn muted and never marked. Shorter
    is better for every unit a bench reports.
    """

    title: str
    unit: str
    groups: tuple[tuple[str, Entries], ...]

    MIB: ClassVar[float] = 1024 * 1024
    INDENT: ClassVar[int] = 4
    # SVG geometry: a row's height, the bar's thickness, the label column and the bar's longest run.
    ROW: ClassVar[int] = 20
    THICK: ClassVar[int] = 12
    LABEL: ClassVar[int] = 132
    RUN: ClassVar[int] = 380
    WIDTH: ClassVar[int] = 640

    @property
    def top(self) -> float:
        return max((value for _, entries in self.groups for _, value in entries), default=0.0)

    def text(self, value: float) -> str:
        return f"{value / self.MIB:,.1f}" if self.unit == "MiB" else f"{value:,.1f}"

    def plot(self, theme: Theme, width: int) -> RenderableType:
        hue = Hue(theme.palette)
        subjects = [subject for _, entries in self.groups for subject, _ in entries]
        name = max(map(len, subjects), default=8)
        values = max(
            (len(self.text(value)) for _, entries in self.groups for _, value in entries),
            default=4,
        )
        run = max(width - self.INDENT - name - values - 5, 8)
        parts: list[RenderableType] = [
            Text.assemble((self.title, "bold"), ("  ", ""), (self.unit, "dim")),
        ]
        for label, entries in self.groups:
            grid = Grid.grid(padding=(0, 1))
            grid.add_column(width=name, no_wrap=True)
            grid.add_column(width=run, no_wrap=True)
            grid.add_column(width=values, justify="right", no_wrap=True)
            grid.add_column(width=1, no_wrap=True)
            best = Linear.best(dict(entries))
            for subject, value in entries:
                floor = Hue.slot(subject) is None
                grid.add_row(
                    Text(subject, "dim" if floor else "label"),
                    Bar(value, self.top, Gradient((hue.of(subject),)), theme.palette.raised),
                    Text(self.text(value), "bold" if subject == best else "subtle"),
                    Text(Glyph.BEST if subject == best else "", "pink"),
                )
            parts.extend((Text(f"  {label}", "key"), Padding(grid, (0, 0, 0, self.INDENT))))
        return Group(*parts)

    def svg(self) -> str:
        rows = sum(len(entries) + 1 for _, entries in self.groups)
        height = rows * self.ROW + 8
        marks: list[str] = []
        y = 0
        for label, entries in self.groups:
            y += self.ROW
            marks.append(f'<text class="muted" x="0" y="{y - 6}">{escape(label)}</text>')
            best = Linear.best(dict(entries))
            for subject, value in entries:
                y += self.ROW
                mid = y - self.ROW / 2
                marks.append(self.row(subject, value, mid, best=subject == best))
        return (
            f'<svg class="chart" viewBox="0 0 {self.WIDTH} {height}" role="img" '
            f'aria-label="{escape(self.title)}">{"".join(marks)}</svg>'
        )

    def row(self, subject: str, value: float, mid: float, *, best: bool) -> str:
        """Return one subject's label, track, bar (with its hover title) and value."""
        top = mid - self.THICK / 2
        bar = self.path(self.LABEL, top, max(value / (self.top or 1.0) * self.RUN, 2.0))
        tip = escape(f"{subject}: {self.text(value)} {self.unit}")
        mark = f" {Glyph.BEST}" if best else ""
        return (
            f'<text class="label" x="0" y="{mid + 4}">{escape(subject)}</text>'
            f'<rect class="track" x="{self.LABEL}" y="{top}" width="{self.RUN}" '
            f'height="{self.THICK}" rx="2"/>'
            f'<path class="{Hue.css(subject)}" d="{bar}"><title>{tip}</title></path>'
            f'<text class="{"best" if best else "value"}" x="{self.LABEL + self.RUN + 8}" '
            f'y="{mid + 4}">{self.text(value)}{mark}</text>'
        )

    @staticmethod
    def path(x: float, y: float, length: float) -> str:
        """Return a bar anchored at `x` whose far end is rounded by 4 px."""
        height = Bars.THICK
        radius = min(4.0, length / 2, height / 2)
        flat = length - radius
        return (
            f"M{x:.1f},{y:.1f}h{flat:.1f}a{radius},{radius} 0 0 1 {radius},{radius}"
            f"v{height - 2 * radius:.1f}a{radius},{radius} 0 0 1 {-radius},{radius}"
            f"h{-flat:.1f}z"
        )

    def data(self) -> dict[str, Any]:
        return {
            "kind": "bars",
            "title": self.title,
            "unit": self.unit,
            "groups": [
                {"label": label, "values": dict(entries), "best": Linear.best(dict(entries))}
                for label, entries in self.groups
            ],
        }
