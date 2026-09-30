from typing import TYPE_CHECKING, ClassVar

from rich.table import Table as Grid
from rich.text import Text
from textual.binding import Binding
from textual.message import Message
from textual.screen import Screen
from textual.widgets import Footer, OptionList, Static
from textual.widgets.option_list import Option

from tool.theme.glyph import Glyph
from tool.tui.banner import Banner
from tool.tui.paint import Paint

if TYPE_CHECKING:
    from textual.app import ComposeResult

    from tool.tui.job import Job


class Runs(Screen):
    """Every job this session started, newest first; ⏎ opens one's run view."""

    DEFAULT_CSS = """
    Runs { background: $background; }
    Runs #heading { padding: 1 2 0 2; height: auto; }
    Runs OptionList { border: none; background: $background; margin: 1 1 0 1; height: 1fr; }
    Runs OptionList > .option-list--option-highlighted { background: $raised; }
    Runs OptionList:focus > .option-list--option-highlighted { background: $raised; }
    """

    BINDINGS: ClassVar = [
        Binding("down,j", "move(1)", "move", key_display="↑↓"),
        Binding("up,k", "move(-1)", "move", show=False),
        Binding("enter", "open", "open", key_display="⏎"),
        Binding("escape", "back", "menu"),
    ]

    class Opened(Message):
        def __init__(self, job: Job) -> None:
            super().__init__()
            self.job = job

    def __init__(self, jobs: list[Job]) -> None:
        super().__init__()
        self.jobs = jobs

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        yield Static(Text("Runs", style="head"), id="heading")
        yield OptionList(id="jobs")
        yield Footer()

    def on_mount(self) -> None:
        self.fill()
        self.query_one("#jobs", OptionList).focus()
        self.set_interval(1 / Glyph.RATE, self.tick)

    def fill(self) -> None:
        listed = self.query_one("#jobs", OptionList)
        highlighted = listed.highlighted
        listed.clear_options()
        if not self.jobs:
            listed.add_option(
                Option(
                    Text("  nothing has run yet — pick a command from the menu", "dim"),
                    disabled=True,
                ),
            )
            return
        for index, job in reversed(list(enumerate(self.jobs))):
            grid = Grid.grid(expand=True, padding=(0, 2))
            grid.add_column(ratio=1, no_wrap=True, overflow="ellipsis")
            grid.add_column(no_wrap=True, justify="right")
            grid.add_row(Text(job.line, style="label"), Paint.state(job))
            listed.add_option(Option(grid, id=str(index)))
        listed.highlighted = highlighted if highlighted is not None else 0

    def tick(self) -> None:
        if any(job.running for job in self.jobs):
            self.fill()

    def on_option_list_option_selected(self, event: OptionList.OptionSelected) -> None:
        self.open(event.option_id)

    def open(self, index: str | None) -> None:
        if index is not None:
            self.post_message(self.Opened(self.jobs[int(index)]))

    def action_move(self, step: int) -> None:
        listed = self.query_one("#jobs", OptionList)
        if step > 0:
            listed.action_cursor_down()
        else:
            listed.action_cursor_up()

    def action_open(self) -> None:
        listed = self.query_one("#jobs", OptionList)
        if listed.highlighted is not None:
            self.open(listed.options[listed.highlighted].id)

    def action_back(self) -> None:
        self.dismiss()
