from typing import TYPE_CHECKING, ClassVar

from rich.table import Table as Grid
from rich.text import Text
from textual.binding import Binding
from textual.screen import Screen
from textual.widgets import Footer, RichLog, Static

from tool.theme.glyph import Glyph
from tool.tui.banner import Banner
from tool.tui.paint import Paint

if TYPE_CHECKING:
    from textual.app import ComposeResult

    from tool.tui.job import Job


class Run(Screen):
    """One job as it runs: its lines, its live tasks or validate board, and how long it has run.

    Esc goes back and leaves it running.
    """

    DEFAULT_CSS = """
    Run { background: $background; }
    Run #state { padding: 1 2 0 2; height: auto; }
    Run #log {
        margin: 1 1 0 1;
        padding: 0 1;
        border: round $border;
        background: $background;
        height: 1fr;
        scrollbar-size-vertical: 1;
    }
    Run #log:focus { border: round $violet; background-tint: $foreground 0%; }
    Run #live { height: auto; max-height: 50%; padding: 1 1 0 1; }
    """

    BINDINGS: ClassVar = [
        Binding("escape", "back", "back"),
        Binding("ctrl+c", "cancel", "cancel", priority=True),
        Binding("x", "cancel", "cancel", show=False),
    ]

    def __init__(self, job: Job) -> None:
        super().__init__()
        self.job = job
        self.shown = 0
        self.paint = Paint()

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        yield Static(id="state")
        yield RichLog(id="log", wrap=False, auto_scroll=True)
        yield Static(id="live")
        yield Footer()

    def on_mount(self) -> None:
        self.refresh_job()
        self.set_interval(1 / Glyph.RATE, self.refresh_job)

    def refresh_job(self) -> None:
        """Draw what the job sent since the last tick, its live region, and where it stands."""
        log = self.query_one("#log", RichLog)
        self.paint.width = max(log.size.width, 40)
        events = self.job.events[self.shown :]
        self.shown += len(events)
        for event in events:
            painted = self.paint.event(event)
            if painted is not None:
                log.write(painted, expand=True)
        self.query_one("#live", Static).update(self.paint.live(self.job.live))
        self.query_one("#state", Static).update(self.state())

    def state(self) -> Grid:
        grid = Grid.grid(expand=True, padding=(0, 2))
        grid.add_column(ratio=1, no_wrap=True, overflow="ellipsis")
        grid.add_column(no_wrap=True, justify="right")
        grid.add_row(
            Text.assemble((f"{Glyph.CURSOR} ", "pink"), (self.job.line, "bold")),
            Paint.state(self.job),
        )
        return grid

    def action_cancel(self) -> None:
        if self.job.running:
            self.job.cancel()
            self.notify("cancelling: ^C sent to the command and its tools")

    def action_back(self) -> None:
        self.dismiss()
