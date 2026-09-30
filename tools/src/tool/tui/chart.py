from typing import TYPE_CHECKING, Literal, Protocol

if TYPE_CHECKING:
    from rich.console import RenderableType

type Export = Literal["svg", "html", "json"]


class Chart(Protocol):
    """The port slice 2's bench charts implement: one chart of a bench report.

    A chart draws with the theme's primitives (`Line` over scales, `Bar` per subject,
    `Sparkline` beside a row), so the TUI's `Results` screen and the command line show the same
    picture, and it exports what it shows.
    """

    title: str

    def plot(self, width: int, height: int) -> RenderableType:
        """Return the chart laid out in `width` cells by `height` rows."""
        ...

    def export(self, kind: Export) -> str:
        """Return the chart as an SVG or HTML document, or its data as JSON."""
        ...
