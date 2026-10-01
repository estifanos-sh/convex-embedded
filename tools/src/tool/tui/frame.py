from typing import TYPE_CHECKING, ClassVar

from textual.containers import Vertical
from textual.screen import Screen
from textual.widgets import Footer, Static

from tool.tui.banner import Banner

if TYPE_CHECKING:
    from rich.console import RenderableType
    from textual.app import ComposeResult
    from textual.widget import Widget


class Frame(Screen):
    """The one layout every screen fills: header, title row, body, action bar and footer.

    A screen says what goes in each part (`heading`, `body`, `actions`); the frame places them,
    so every screen's rows share one left edge, one gutter and one title row.
    """

    # Columns between the terminal's edge and every part's left (and right) edge.
    GUTTER: ClassVar[int] = 2
    # Blank rows between the header, the title row, the body and the action bar.
    GAP: ClassVar[int] = 1
    # Width of a list beside the body's main pane, such as the Results screen's reports.
    SIDE: ClassVar[int] = 28

    DEFAULT_CSS = f"""
    Frame {{ background: $background; }}
    Frame > #title {{ height: auto; margin: {GAP} {GUTTER} 0 {GUTTER}; }}
    Frame > #body {{ height: 1fr; margin: {GAP} {GUTTER} 0 {GUTTER}; }}
    Frame > #actions {{ height: auto; min-height: 1; margin: {GAP} {GUTTER} 0 {GUTTER}; }}
    Frame > Static#actions {{ color: $text-muted; }}
    """

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        yield Static(self.heading(), id="title")
        with Vertical(id="body"):
            yield from self.body()
        yield self.actions()
        yield Footer()

    def heading(self) -> RenderableType:
        """Return the title row: what the screen is, in the heading style."""
        raise NotImplementedError

    def body(self) -> ComposeResult:
        """Yield the widgets the body holds, top to bottom."""
        raise NotImplementedError

    def actions(self) -> Widget:
        """Return the action bar; by default a muted line the screen fills with `say`."""
        return Static(id="actions")

    def say(self, text: RenderableType) -> None:
        self.query_one("#actions", Static).update(text)

    def title_row(self, text: RenderableType) -> None:
        self.query_one("#title", Static).update(text)
