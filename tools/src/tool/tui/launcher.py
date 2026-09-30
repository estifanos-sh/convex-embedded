from typing import TYPE_CHECKING, ClassVar

from rich.table import Table as Grid
from rich.text import Text
from textual.binding import Binding
from textual.widget import Widget

from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from rich.console import RenderableType


class Launcher(Widget, can_focus=True):
    """The command line a form spells, as Huh's confirm button: the form's last field.

    Focused, ⏎ runs it; ctrl+r runs it from anywhere on the form, and it says so.
    """

    DEFAULT_CSS = """
    Launcher {
        height: auto;
        padding: 0 1;
        border: round $border;
    }
    Launcher:focus { border: round $violet; background: $raised; }
    """

    BINDINGS: ClassVar = [Binding("enter", "screen.launch", "run", key_display="⏎")]

    def __init__(self, *, id: str | None = None) -> None:  # noqa: A002 -- Textual's name
        super().__init__(id=id)
        self.line = ""
        self.problems: tuple[str, ...] = ()

    def show(self, line: str, problems: list[str]) -> None:
        self.line = line
        self.problems = tuple(problems)
        self.refresh(layout=True)

    def render(self) -> RenderableType:
        grid = Grid.grid(expand=True, padding=(0, 2))
        grid.add_column(ratio=1, overflow="fold")
        grid.add_column(no_wrap=True, justify="right")
        keys = Text()
        if self.has_focus:
            keys.append_text(Text.assemble(("⏎", "pink"), (" run  ", "dim")))
        keys.append_text(Text.assemble(("ctrl+r", "pink"), (" run", "dim")))
        grid.add_row(
            Text.assemble(
                (f"{Glyph.CURSOR} ", "cursor" if self.has_focus else "pink"),
                (self.line, "bold"),
            ),
            keys,
        )
        for problem in self.problems:
            grid.add_row(Text(f"  {Glyph.FAIL} {problem}", "fail"), "")
        return grid

    def on_focus(self) -> None:
        self.refresh()

    def on_blur(self) -> None:
        self.refresh()
