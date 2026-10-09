from typing import TYPE_CHECKING

from rich.style import Style
from rich.text import Text
from textual.message import Message
from textual.widgets import Static

if TYPE_CHECKING:
    from rich.console import RenderableType

    from tool.theme.theme import Theme
    from tool.tui.gauge import Gauge


class Banner(Static):
    """The top line: the tool's name on the accent gradient, the checkout and its change."""

    DEFAULT_CSS = """
    Banner { dock: top; height: 1; background: $surface; }
    """

    class Ready(Message):
        """A banner was mounted and waits for the app's last reading."""

    def on_mount(self) -> None:
        self.post_message(self.Ready())

    def show(self, gauge: Gauge, theme: Theme) -> None:
        self.update(self.draw(gauge, theme))

    @staticmethod
    def pill(text: str, theme: Theme) -> Text:
        painted = Text(f" {text} ", style=Style(bold=True, color=theme.palette.strong))
        last = max(len(painted) - 1, 1)
        for index in range(len(painted)):
            painted.stylize(Style(bgcolor=theme.accent.at(index / last)), index, index + 1)
        return painted

    @classmethod
    def draw(cls, gauge: Gauge, theme: Theme) -> RenderableType:
        change, _, title = gauge.change.partition(" ")
        return Text.assemble(
            cls.pill("tool", theme),
            (f"  {gauge.checkout}", "subtle"),
            (f"  @{change}" if change else "", "teal"),
            (f" {title}" if title else "", "dim"),
            no_wrap=True,
            overflow="ellipsis",
        )
