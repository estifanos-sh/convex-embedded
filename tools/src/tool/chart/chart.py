from typing import TYPE_CHECKING, Any, Protocol

if TYPE_CHECKING:
    from rich.console import RenderableType

    from tool.theme.theme import Theme


class Chart(Protocol):
    """One chart of a bench report, drawn the same way everywhere it shows.

    The terminal (the TUI's Results screen and `tool bench --export svg`) draws `plot` with the
    theme's primitives; the HTML report draws `svg`, whose colours are the page's palette tokens;
    the JSON export is `data`.
    """

    @property
    def title(self) -> str: ...

    @property
    def unit(self) -> str: ...

    def plot(self, theme: Theme, width: int) -> RenderableType:
        """Return the chart laid out in `width` cells."""
        ...

    def svg(self) -> str:
        """Return the chart as an inline SVG element styled by the page's token classes."""
        ...

    def data(self) -> dict[str, Any]:
        """Return what the chart shows as plain values."""
        ...
