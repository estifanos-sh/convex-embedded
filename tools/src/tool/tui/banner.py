from typing import TYPE_CHECKING

from rich.style import Style
from rich.table import Table as Grid
from rich.text import Text
from textual.message import Message
from textual.widgets import Static

from tool.theme.glyph import Glyph
from tool.theme.sparkline import Sparkline

if TYPE_CHECKING:
    from rich.console import RenderableType

    from tool.theme.theme import Theme
    from tool.tui.gauge import Gauge


class Banner(Static):
    """The top line: the tool's name, the checkout and its change, and the machine budget.

    The name sits on the accent gradient; the budget is a dot per slot and a sparkline of how many
    were held at each reading.
    """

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
        grid = Grid.grid(expand=True)
        grid.add_column(ratio=1, no_wrap=True, overflow="ellipsis")
        grid.add_column(no_wrap=True, justify="right")
        change, _, title = gauge.change.partition(" ")
        left = Text.assemble(
            cls.pill("tool", theme),
            (f"  {gauge.checkout}", "subtle"),
            (f"  @{change}" if change else "", "teal"),
            (f" {title}" if title else "", "dim"),
        )
        if not gauge.slots:
            grid.add_row(left, Text(""))
            return grid
        held = {holder.slot for holder in gauge.holders}
        right = Text("slots ", "dim")
        for slot in range(gauge.slots):
            right.append(
                Glyph.HELD if slot in held else Glyph.FREE,
                "pink" if slot in held else "dim",
            )
        right.append(f"  {gauge.tokens} tokens  ", "dim")
        spark = Sparkline(gauge.history or (0,), theme.cool, width=12)
        spark_text = Text()
        top = len(Glyph.LEVELS) - 1
        for level in spark.levels(12):
            style = Style(color=theme.cool.at(level / top)) if level else "dim"
            spark_text.append(Glyph.LEVELS[level], style)
        right.append_text(spark_text)
        right.append(" ")
        grid.add_row(left, right)
        return grid
