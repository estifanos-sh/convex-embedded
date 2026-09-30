from typing import TYPE_CHECKING

from rich.console import Group
from rich.padding import Padding
from rich.text import Text

from tool.core.screen import Screen
from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from rich.console import RenderableType

    from tool.core.table import Table
    from tool.tui.event import Event
    from tool.tui.job import Job


class Paint:
    """Turns what a job sent into renderables, laid out as the command line lays them out.

    Styles stay names (`ok`, `run`, `dim`); the app's console carries the theme that resolves them.
    """

    def __init__(self, width: int = 80) -> None:
        self.width = width

    def event(self, event: Event) -> RenderableType | None:
        painters = {
            "line": self.line,
            "status": self.status,
            "result": self.result,
            "table": self.table,
            "text": self.text,
            "block": self.block,
            "facts": self.facts,
        }
        painter = painters.get(event.kind)
        return None if painter is None else painter(event)

    @staticmethod
    def line(event: Event) -> RenderableType:
        return Padding(Text.assemble(*event.cells), (0, 0, 0, 2))

    @staticmethod
    def status(event: Event) -> RenderableType:
        mark, label, note, seconds = event.cells
        return Padding(Screen.row(mark, label[0], note, seconds[0]), (0, 0, 0, 2))

    @staticmethod
    def result(event: Event) -> RenderableType:
        return Padding(Text(event.text.rstrip("\n")), (0, 0, 0, 2))

    def table(self, event: Event) -> RenderableType | None:
        if event.table is None:
            return None
        return Padding(Screen.grid(event.table, self.width - 4), (0, 0, 0, 2))

    @staticmethod
    def text(event: Event) -> RenderableType:
        return Text.from_ansi(event.text.rstrip("\n"))

    @staticmethod
    def block(event: Event) -> RenderableType:
        title, *body = event.cells
        return Screen.hung(title, [text for text, _ in body], event.text)

    @staticmethod
    def facts(event: Event) -> RenderableType:
        title, *facts = event.cells
        return Screen.named(title, tuple(facts))

    def live(self, views: tuple[Table, ...]) -> RenderableType:
        """Draw the live region: a board as its table, each running task as its row."""
        parts: list[RenderableType] = []
        for view in views:
            if len(view.columns) == 4 and not any(view.columns):  # noqa: PLR2004 -- a task's row
                mark, label, note, seconds = view.rows[0]
                parts.append(Screen.row(mark, label[0], note, seconds[0]))
            else:
                parts.append(Screen.grid(view, self.width - 4))
        return Padding(Group(*parts), (0, 0, 0, 2))

    @staticmethod
    def state(job: Job) -> Text:
        """Say where a job stands: a spinner while it runs, then how it ended and how long."""
        seconds = Screen.span(job.seconds)
        if job.running:
            return Text.assemble(
                (f"{Screen.frame()} ", "run"),
                ("running  ", "accent"),
                (seconds, "dim"),
            )
        if job.cancelled:
            return Text.assemble(
                (f"{Glyph.QUEUED} ", "dim"),
                ("cancelled  ", "dim"),
                (seconds, "dim"),
            )
        if job.ok:
            return Text.assemble((f"{Glyph.OK} ", "ok"), ("passed  ", "ok"), (seconds, "dim"))
        return Text.assemble(
            (f"{Glyph.FAIL} ", "fail"),
            (f"failed ({job.code})  ", "fail"),
            (seconds, "dim"),
        )
