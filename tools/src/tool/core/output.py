import contextlib
from typing import TYPE_CHECKING

from rich.text import Text

from tool.core.error import ToolError
from tool.core.excerpt import Excerpt
from tool.core.group import Group
from tool.core.screen import Screen
from tool.core.task import Task
from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from collections.abc import Iterable, Iterator
    from pathlib import Path

    from tool.core.row import Row
    from tool.core.table import Cell, Table
    from tool.core.tally import Tally


class Output:
    """Everything `tool` shows: results on stdout; steps, progress and warnings on stderr.

    One visual language for every command (`tool/theme/`): a header, a line per step (a spinner
    while it runs, then ✓, ✕ or ⧗ with its time), failure excerpts hung from a gutter, and a
    closing line. Inside a validate step (`within`) a step's work and waits show on its board row
    instead.
    """

    # Failing tests a lane's tally names before it counts the rest.
    FAILURES = 12

    def __init__(
        self,
        screen: Screen | None = None,
        row: Row | None = None,
        group: Group | None = None,
    ) -> None:
        self.screen = screen or Screen()
        self.row = row
        self.group = group

    def within(self, row: Row) -> Output:
        return Output(self.screen, row)

    @contextlib.contextmanager
    def grouped(self, label: str) -> Iterator[Output]:
        """Show the commands run under the yielded output as one task named `label`.

        While it runs its note names the command running; once they all pass, the line is the
        label and its time alone, like any other task's.
        """
        with self.task(label) as task:
            yield Output(self.screen, self.row, Group(task))
            task.update("")

    def result(self, text: object = "", *, end: str = "\n") -> None:
        self.screen.result(text, end)

    def table(self, table: Table, *, result: bool = True) -> None:
        self.screen.table(table, result=result)

    def header(self, command: str, place: str, change: str) -> None:
        """Name the invocation: the command, the checkout it runs in and its jj change.

        Off a terminal (a log, a script, an agent) it is decoration and is not written.
        """
        if not Screen.terminal(self.screen.err):
            return
        self.screen.render(
            Text.assemble(
                self.screen.pill(command),
                (f"  {place}", "dim"),
                (f"  @{change}" if change else "", "change"),
                "\n",
            ),
            result=False,
        )

    def start(self, label: str) -> Task:
        """Show work that started; `Task.done` replaces it with a line saying how it went."""
        return Task(self.screen, label, row=self.row or self.group)

    @contextlib.contextmanager
    def task(self, label: str) -> Iterator[Task]:
        task = self.start(label)
        ok = False
        try:
            yield task
            ok = True
        finally:
            task.done(ok=ok)

    @contextlib.contextmanager
    def wait(self, text: str) -> Iterator[None]:
        """Show a wait on another process (a lock, a slot) for as long as it lasts."""
        if self.row is None and not self.screen.animated:
            self.screen.line((f"{Glyph.WAIT} ", "wait"), (text, "wait"))
        task = Task(self.screen, text, row=self.row, waiting=True)
        try:
            yield
        finally:
            task.done(ok=True)

    def item(self, mark: Cell, text: str, note: str = "") -> None:
        """Say one thing a command did: a commit it moved, a file it copied."""
        self.screen.line(mark, (text, "label"), (f"  {note}" if note else "", "dim"))

    def progress(self, text: object) -> None:
        self.screen.line((f"{Glyph.CURSOR} ", "accent"), (str(text), "subtle"))

    def warning(self, text: object) -> None:
        self.screen.line((f"{Glyph.WARN} ", "warn"), (str(text), "warn"))

    def tally(self, name: str, tally: Tally | None) -> None:
        """Say what a test lane ran, once it is done."""
        if self.row is not None or tally is None:
            return
        bad = tally.failed or tally.errors
        self.screen.line(
            (f"{Glyph.FAIL} " if bad else f"{Glyph.OK} ", "fail" if bad else "ok"),
            (name, "label"),
            (f"  {tally.executed} run", "subtle"),
            (f", {tally.failed} failed", "fail" if tally.failed else "dim"),
            (f", {tally.skipped} skipped", "warn" if tally.skipped else "dim"),
        )
        for failure in tally.failures[: self.FAILURES]:
            self.screen.line((f"  {Glyph.GUTTER} {Glyph.FAIL} ", "fail"), (failure, ""))
        if len(tally.failures) > self.FAILURES:
            more = len(tally.failures) - self.FAILURES
            self.screen.line((f"  {Glyph.GUTTER} … ", "dim"), (f"{more} more in the report", "dim"))

    def failure(
        self,
        what: str,
        lines: Iterable[str],
        log: Path | None = None,
        lead: Iterable[str] = (),
        reason: str = "",
    ) -> None:
        """Hang what failed from a gutter: its problems and errors first, then a folded tail."""
        if self.row is not None:
            return
        excerpt = Excerpt.fold(lines, lead, reason)
        self.screen.block(
            (f"{Glyph.FAIL} {what}", "fail"),
            list(excerpt.lines),
            excerpt.footer(log),
        )

    def excerpt(self, what: str, log: Path, reason: str = "") -> None:
        """Show a failed command's log folded to its errors and tail, and where the whole is."""
        self.failure(what, log.read_text(errors="replace").splitlines(), log, reason=reason)

    def error(self, command: str, error: Exception) -> None:
        # Off a terminal an error is one line a log search finds whole.
        if self.screen.console is None or not isinstance(error, ToolError) or not error.facts:
            self.screen.line(
                (f"{Glyph.FAIL} ", "fail"),
                (f"tool {command}: ", "fail"),
                (str(error), "value"),
            )
            return
        self.screen.facts((f"{Glyph.FAIL} tool {command}", "fail"), error.facts)

    def closing(self, command: str, *, ok: bool, seconds: float) -> None:
        if not Screen.terminal(self.screen.err):
            return
        self.screen.line(("", ""))
        self.screen.line(
            (f"{Glyph.OK if ok else Glyph.FAIL} ", "ok" if ok else "fail"),
            ("passed" if ok else "failed", "ok" if ok else "fail"),
            (f"  {command}", "label"),
            (f"  {Screen.span(seconds)}", "dim"),
        )

    def close(self) -> None:
        self.screen.close()
