from typing import TYPE_CHECKING, ClassVar

from rich.console import Group
from rich.table import Table as Grid
from rich.text import Text
from textual.binding import Binding
from textual.containers import VerticalScroll
from textual.screen import Screen
from textual.widgets import Footer, Static

from tool.theme.bar import Bar
from tool.theme.line import Line
from tool.theme.sparkline import Sparkline
from tool.tui.banner import Banner

if TYPE_CHECKING:
    from rich.console import RenderableType
    from textual.app import ComposeResult

    from tool.theme.theme import Theme
    from tool.tui.chart import Chart


class Results(Screen):
    """Bench results, charted: slice 2.

    For now it names what will land and shows the primitives the charts will draw with.
    """

    DEFAULT_CSS = """
    Results { background: $background; }
    Results #page { height: 1fr; }
    Results #results { padding: 1 2; height: auto; }
    """

    BINDINGS: ClassVar = [
        Binding("j,down", "scroll(1)", "scroll", key_display="↑↓"),
        Binding("k,up", "scroll(-1)", "scroll", show=False),
        Binding("escape", "back", "menu"),
    ]
    # A drawn curve for the preview: a cost growing with its input, the shape a scaling gate reads.
    PREVIEW: ClassVar[tuple[float, ...]] = (1, 2, 2.5, 4, 5.5, 6, 8.5, 10, 11, 14, 15.5, 18)

    def __init__(self, theme: Theme, charts: tuple[Chart, ...] = ()) -> None:
        super().__init__()
        self.look = theme
        self.charts = charts

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        with VerticalScroll(id="page"):
            yield Static(self.draw(), id="results")
        yield Footer()

    def show(self, theme: Theme) -> None:
        self.look = theme
        self.query_one("#results", Static).update(self.draw())

    def draw(self) -> RenderableType:
        theme = self.look
        if self.charts:
            return Group(*(chart.plot(80, 12) for chart in self.charts))
        grid = Grid.grid(padding=(0, 2))
        grid.add_column(style="key", justify="right", no_wrap=True)
        grid.add_column()
        grid.add_row(
            "line",
            Line(
                (self.PREVIEW, self.PREVIEW[::-1]),
                (theme.palette.violet, theme.palette.teal),
                height=4,
                width=40,
            ),
        )
        grid.add_row("bar", Bar(0.62, 1, theme.cool, theme.palette.raised, width=40))
        grid.add_row("sparkline", Sparkline(self.PREVIEW, theme.accent, width=40))
        grid.add_row("gradient", theme.accent.text("━" * 40))
        return Group(
            Text("Results", style="head"),
            Text(),
            Text(
                "No bench reports charted yet: charts, report picking and export to SVG, HTML",
                "subtle",
            ),
            Text("and JSON land in the next slice. They will draw with these:", "subtle"),
            Text(),
            grid,
        )

    def action_scroll(self, step: int) -> None:
        self.query_one("#page", VerticalScroll).scroll_relative(y=step, animate=False)

    def action_back(self) -> None:
        self.dismiss()
