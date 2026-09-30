from typing import TYPE_CHECKING, ClassVar

from rich.console import Group
from rich.padding import Padding
from rich.table import Table as Grid
from rich.text import Text
from textual.binding import Binding
from textual.containers import VerticalScroll
from textual.screen import Screen
from textual.widgets import Footer, Static

from tool.core.screen import Screen as Terminal
from tool.theme.bar import Bar
from tool.theme.glyph import Glyph
from tool.theme.sparkline import Sparkline
from tool.tui.banner import Banner

if TYPE_CHECKING:
    from rich.console import RenderableType
    from textual.app import ComposeResult

    from tool.theme.theme import Theme
    from tool.tui.gauge import Gauge


class Machine(Screen):
    """The machine budget, live: slots and who holds them, the jobserver, and its history."""

    DEFAULT_CSS = """
    Machine { background: $background; }
    Machine #page { height: 1fr; }
    Machine #budget { padding: 1 2; height: auto; }
    """

    BINDINGS: ClassVar = [
        Binding("j,down", "scroll(1)", "scroll", key_display="↑↓"),
        Binding("k,up", "scroll(-1)", "scroll", show=False),
        Binding("escape", "back", "menu"),
    ]

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        with VerticalScroll(id="page"):
            yield Static(id="budget")
        yield Footer()

    def show(self, gauge: Gauge, theme: Theme) -> None:
        self.query_one("#budget", Static).update(self.draw(gauge, theme))

    @staticmethod
    def draw(gauge: Gauge, theme: Theme) -> RenderableType:
        held = {holder.slot for holder in gauge.holders}
        dots = Text()
        for slot in range(gauge.slots):
            dots.append(
                f"{Glyph.HELD if slot in held else Glyph.FREE} ",
                "pink" if slot in held else "dim",
            )
        dots.append(f" {len(held)} of {gauge.slots} held, {gauge.cores} cores each", "subtle")
        grid = Grid.grid(padding=(0, 2))
        grid.add_column(style="key", no_wrap=True, justify="right")
        grid.add_column()
        grid.add_row("slots", dots)
        grid.add_row(
            "held",
            Group(
                Bar(len(held), max(gauge.slots, 1), theme.accent, theme.palette.raised, width=32),
            ),
        )
        grid.add_row("history", Sparkline(gauge.history or (0,), theme.cool, width=48))
        server = (
            Text(f"{gauge.tokens} tokens, served by pid {gauge.owner}", "value")
            if gauge.owner
            else Text(f"{gauge.tokens} tokens, idle: the next build starts it", "dim")
        )
        grid.add_row("jobserver", server)
        grid.add_row("builds", Text(gauge.builds or "none holds a token", "subtle"))
        parts: list[RenderableType] = [
            Text("Budget", style="head"),
            Text(),
            grid,
        ]
        if gauge.table is not None:
            parts.extend((Text(), Terminal.grid(gauge.table, 100)))
        else:
            parts.extend((Text(), Text("  every slot is free — a quiet machine", "dim")))
        parts.extend((Text(), Text("refreshed every two seconds", "muted")))
        return Padding(Group(*parts), (0, 0))

    def action_scroll(self, step: int) -> None:
        self.query_one("#page", VerticalScroll).scroll_relative(y=step, animate=False)

    def action_back(self) -> None:
        self.dismiss()
