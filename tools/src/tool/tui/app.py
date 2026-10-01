import os
from typing import TYPE_CHECKING, ClassVar

from rich.theme import Theme as Styles
from textual import work
from textual.app import App
from textual.binding import Binding

from tool.core.screen import Screen as Terminal
from tool.core.workspace import Workspace
from tool.notes.report import Report
from tool.theme.glyph import Glyph
from tool.theme.theme import Theme
from tool.tui.banner import Banner
from tool.tui.catalog import Catalog
from tool.tui.editor import Editor
from tool.tui.gauge import Gauge
from tool.tui.job import Job
from tool.tui.machine import Machine
from tool.tui.menu import Menu
from tool.tui.notes import Notes
from tool.tui.results import Results
from tool.tui.run import Run
from tool.tui.runs import Runs
from tool.tui.size import Size

if TYPE_CHECKING:
    from collections.abc import Mapping
    from pathlib import Path


class Tool(App):
    """`uv run tool` on a terminal: browse every command, fill its form, run it and watch it.

    Commands run through the same command classes as the command line, each in a process of its
    own (`Job`); the TUI only reads what they draw.
    """

    TITLE = "tool"
    ENABLE_COMMAND_PALETTE = False
    # A scrollbar shows only while its content overflows: one cell, a subtle thumb, no track.
    # The footer keeps a spare row under it, which a terminal that clips its last row eats.
    CSS = """
    Screen { background: $background; }
    * {
        scrollbar-size: 1 1;
        scrollbar-background: $background;
        scrollbar-background-hover: $background;
        scrollbar-background-active: $background;
        scrollbar-color: $border;
        scrollbar-color-hover: $text-muted;
        scrollbar-color-active: $violet;
        scrollbar-corner-color: $background;
    }
    Footer { background: $background; padding: 0 1; margin-bottom: 1; }
    Toast { background: $surface; border-left: thick $violet; }
    Toast.-error { border-left: thick $error; }
    """
    BINDINGS: ClassVar = [
        Binding("q", "quit", "quit"),
        Binding("r", "runs", "runs"),
        Binding("b", "budget", "budget"),
        Binding("c", "results", "results"),
        Binding("s", "size", "size"),
        Binding("u", "notes", "notes"),
        Binding("t", "theme", "theme"),
    ]
    # Seconds between readings of the machine budget.
    POLL: ClassVar[float] = 2.0

    def __init__(
        self,
        env: Mapping[str, str] | None = None,
        *,
        catalog: Catalog | None = None,
        poll: bool = True,
        notes: Path | None = None,
        bench: Path | None = None,
    ) -> None:
        super().__init__()
        Job.prepare()
        env = os.environ if env is None else env
        self.palettes = {
            "dark": Theme(Theme.DARK),
            "light": Theme(Theme.LIGHT),
        }
        self.look = Theme.open(env)
        for theme in self.palettes.values():
            self.register_theme(theme.textual)
        self.theme = self.look.textual.name
        self.console.push_theme(Styles(self.look.styles))
        self.catalog = catalog or Catalog()
        self.jobs: list[Job] = []
        # Jobs whose end has been said.
        self.told: set[Job] = set()
        self.gauge = Gauge()
        # Whether the budget is read: a test's app draws no machine state.
        self.polling = poll
        # Where `tool update` writes its release notes, which the Notes screen shows after one.
        self.notes = notes or Workspace.open().scratch / "update" / Report.MARKDOWN
        # Where `tool bench` writes its reports, which the Results screen lists.
        self.bench = bench or Workspace.open().scratch / "bench"

    def on_mount(self) -> None:
        self.push_screen(Menu(self.catalog))
        self.set_interval(1 / Glyph.RATE, self.watch_jobs)
        if self.polling:
            self.poll()
            self.set_interval(self.POLL, self.poll)

    @work(thread=True, exclusive=True, group="gauge")
    def poll(self) -> None:
        """Read the machine budget off the event loop, then redraw what shows it."""
        try:
            gauge = Gauge.open(self.gauge)
        except OSError:
            return
        self.call_from_thread(self.read, gauge)

    def read(self, gauge: Gauge) -> None:
        self.gauge = gauge
        for banner in self.screen.query(Banner):
            banner.show(gauge, self.look)
        if isinstance(self.screen, Machine):
            self.screen.show(gauge, self.look)
        if isinstance(self.screen, (Results, Size)):
            self.screen.show(self.look)

    def on_banner_ready(self) -> None:
        self.read(self.gauge)

    def watch_jobs(self) -> None:
        """Say when a job ends while its run view is not on screen."""
        for job in self.jobs:
            if job.running or job in self.told:
                continue
            self.told.add(job)
            if job.ok and job.argv[:1] == [Notes.COMMAND]:
                self.push_screen(Notes(self.notes))
                continue
            if isinstance(self.screen, Run) and self.screen.job is job:
                continue
            seconds = Terminal.span(job.seconds)
            if job.ok:
                self.notify(f"{Glyph.OK} {job.line} passed in {seconds}")
            else:
                self.notify(f"{Glyph.FAIL} {job.line} failed ({job.code})", severity="error")

    def on_menu_chosen(self, message: Menu.Chosen) -> None:
        self.push_screen(Editor(message.entry))

    def on_editor_launch(self, message: Editor.Launch) -> None:
        job = Job(message.argv)
        self.jobs.append(job)
        job.start()
        self.push_screen(Run(job))

    def on_runs_opened(self, message: Runs.Opened) -> None:
        self.push_screen(Run(message.job))

    def action_runs(self) -> None:
        self.push_screen(Runs(self.jobs))

    def action_budget(self) -> None:
        self.push_screen(Machine())

    def action_results(self) -> None:
        self.push_screen(Results(self.look, self.bench))

    def action_size(self) -> None:
        self.push_screen(Size(self.look, Workspace.open().scratch / "size/report.json"))

    def action_notes(self) -> None:
        self.push_screen(Notes(self.notes))

    def action_theme(self) -> None:
        self.look = self.palettes["light" if self.look.palette.dark else "dark"]
        self.console.pop_theme()
        self.console.push_theme(Styles(self.look.styles))
        self.theme = self.look.textual.name
        self.read(self.gauge)
