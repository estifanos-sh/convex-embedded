from typing import TYPE_CHECKING, ClassVar

from rich.markdown import Markdown
from rich.text import Text
from textual.binding import Binding
from textual.containers import VerticalScroll
from textual.screen import Screen
from textual.widgets import Footer, Static

from tool.tui.banner import Banner

if TYPE_CHECKING:
    from pathlib import Path

    from rich.console import RenderableType
    from textual.app import ComposeResult


class Notes(Screen):
    """The release notes the last `tool update` wrote, rendered from their markdown to scroll."""

    DEFAULT_CSS = """
    Notes { background: $background; }
    Notes #heading { padding: 1 2 0 2; height: auto; }
    Notes #where { padding: 0 2; height: auto; color: $text-muted; }
    Notes #page { margin: 1 2 0 2; height: 1fr; padding: 0 1; border-left: solid $border; }
    Notes #page:focus { border-left: solid $violet; background-tint: $foreground 0%; }
    Notes #notes { height: auto; }
    """

    # The command whose passing run opens this screen; named here so the TUI never imports it.
    COMMAND: ClassVar[str] = "update"

    BINDINGS: ClassVar = [
        Binding("j,down", "scroll(1)", "scroll", key_display="↑↓"),
        Binding("k,up", "scroll(-1)", "scroll", show=False),
        Binding("space,pagedown", "page(1)", "page", key_display="␣"),
        Binding("pageup", "page(-1)", "page", show=False),
        Binding("g,home", "edge(0)", "top", show=False),
        Binding("G,end", "edge(1)", "end", show=False),
        Binding("escape", "back", "back"),
    ]

    def __init__(self, path: Path) -> None:
        super().__init__()
        self.path = path

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        yield Static(self.heading(), id="heading")
        with VerticalScroll(id="page"):
            yield Static(self.page(), id="notes")
        yield Static(id="where")
        yield Footer()

    def heading(self) -> RenderableType:
        return Text.assemble(("Release notes", "head"), ("  what the last update moved", "dim"))

    def page(self) -> RenderableType:
        try:
            return Markdown(self.path.read_text(), hyperlinks=True)
        except OSError:
            return Text(
                "`tool update` writes the release notes of everything it moves here, with the "
                "places in our code a new feature or fix may simplify; `tool update --changelog` "
                "writes them again for the last update.",
                "subtle",
            )

    def on_mount(self) -> None:
        self.query_one("#page", VerticalScroll).focus()
        where = str(self.path) if self.path.is_file() else f"nothing at {self.path} yet"
        self.query_one("#where", Static).update(where)

    def action_scroll(self, step: int) -> None:
        self.query_one("#page", VerticalScroll).scroll_relative(y=step, animate=False)

    def action_page(self, step: int) -> None:
        page = self.query_one("#page", VerticalScroll)
        page.scroll_relative(y=step * max(page.size.height - 2, 1), animate=False)

    def action_edge(self, end: int) -> None:
        page = self.query_one("#page", VerticalScroll)
        if end:
            page.scroll_end(animate=False)
        else:
            page.scroll_home(animate=False)

    def action_back(self) -> None:
        self.dismiss()
