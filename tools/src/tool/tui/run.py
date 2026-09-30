from typing import TYPE_CHECKING, ClassVar

from rich.table import Table as Grid
from rich.text import Text
from textual.binding import Binding
from textual.containers import Vertical, VerticalScroll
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

    The live region is the flow's last lines, under what the job has printed, so the running step
    reads as where the log is now. The flow follows its end until it is scrolled up. Esc goes back
    and leaves it running.
    """

    DEFAULT_CSS = """
    Run { background: $background; }
    Run #state { padding: 1 2 0 2; height: auto; }
    Run #flow { margin: 1 1 0 2; background: $background; height: 1fr; }
    Run #flow:focus { background-tint: $foreground 0%; }
    Run #body { height: auto; padding: 0 1; border-left: solid $border; }
    Run #flow:focus #body { border-left: solid $violet; }
    Run #log { height: auto; overflow: hidden; background: $background; }
    Run #live { height: auto; margin-top: 1; }
    Run #live.idle { display: none; }
    """

    BINDINGS: ClassVar = [
        Binding("escape", "back", "back"),
        Binding("ctrl+c", "cancel", "cancel", priority=True),
        Binding("x", "cancel", "cancel", show=False),
        Binding("j,down", "scroll(1)", "scroll", key_display="↑↓"),
        Binding("k,up", "scroll(-1)", "scroll", show=False),
    ]

    def __init__(self, job: Job) -> None:
        super().__init__()
        self.job = job
        self.shown = 0
        self.paint = Paint()

    def compose(self) -> ComposeResult:
        yield Banner(id="banner")
        yield Static(id="state")
        with VerticalScroll(id="flow"), Vertical(id="body"):
            yield RichLog(id="log", wrap=False, auto_scroll=False)
            yield Static(id="live")
        yield Footer()

    def on_mount(self) -> None:
        self.query_one("#log", RichLog).can_focus = False
        self.query_one("#flow", VerticalScroll).focus()
        self.refresh_job()
        self.set_interval(1 / Glyph.RATE, self.refresh_job)

    def refresh_job(self) -> None:
        """Draw what the job sent since the last tick, its live region, and where it stands."""
        flow = self.query_one("#flow", VerticalScroll)
        following = flow.scroll_y >= flow.max_scroll_y
        log = self.query_one("#log", RichLog)
        self.paint.width = max(flow.scrollable_content_region.width, 40)
        events = self.job.events[self.shown :]
        self.shown += len(events)
        for event in events:
            painted = self.paint.event(event)
            if painted is not None:
                log.write(painted, expand=True)
        live = self.query_one("#live", Static)
        live.update(self.paint.live(self.job.live))
        live.set_class(not self.job.live, "idle")
        self.query_one("#state", Static).update(self.state())
        if following:
            flow.call_after_refresh(flow.scroll_end, animate=False)

    def state(self) -> Grid:
        grid = Grid.grid(expand=True, padding=(0, 2))
        grid.add_column(ratio=1, no_wrap=True, overflow="ellipsis")
        grid.add_column(no_wrap=True, justify="right")
        grid.add_row(
            Text.assemble((f"{Glyph.CURSOR} ", "pink"), (self.job.line, "bold")),
            Paint.state(self.job),
        )
        return grid

    def action_scroll(self, step: int) -> None:
        flow = self.query_one("#flow", VerticalScroll)
        flow.scroll_relative(y=step, animate=False)

    def action_cancel(self) -> None:
        if self.job.running:
            self.job.cancel()
            self.notify("cancelling: ^C sent to the command and its tools")

    def action_back(self) -> None:
        self.dismiss()
