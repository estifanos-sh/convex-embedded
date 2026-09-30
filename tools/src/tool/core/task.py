import time
from typing import TYPE_CHECKING, Protocol

from tool.core.screen import Screen
from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from rich.console import RenderableType


class Place(Protocol):
    """Where a task shows instead of a line of its own: a validate board's row, a group."""

    def doing(self, task: Task, /) -> None: ...

    def done(self, task: Task, /) -> None: ...


class Task:
    """One piece of work shown while it runs: a spinner, its label, a note and the time so far.

    On a validate board it is its step's row's note instead, and leaves no line of its own.
    """

    def __init__(
        self,
        screen: Screen,
        label: str,
        *,
        row: Place | None = None,
        waiting: bool = False,
    ) -> None:
        self.screen = screen
        self.label = label
        self.row = row
        # A wait on another process (a lock, a slot) rather than work of its own.
        self.waiting = waiting
        self.note = ""
        self.started = time.monotonic()
        self.finished = False
        self.ok = False
        if row is None:
            screen.show(self)
        else:
            row.doing(self)

    @property
    def seconds(self) -> float:
        return time.monotonic() - self.started

    def update(self, note: str) -> None:
        self.note = note

    @property
    def text(self) -> str:
        return f"{self.label} · {self.note}" if self.note else self.label

    def renderable(self) -> RenderableType:
        return Screen.row(
            (Screen.frame(), "wait" if self.waiting else "run"),
            self.label,
            (self.note, "subtle"),
            Screen.span(self.seconds),
        )

    def done(self, *, ok: bool) -> None:
        """Replace the spinner with one line saying how the work went and how long it took."""
        if self.finished:
            return
        self.finished = True
        self.ok = ok
        if self.row is not None:
            self.row.done(self)
            return
        self.screen.hide(self)
        # Off a terminal only a failure is worth a line: a caller reading stderr (a script, a
        # test, an agent) gets silence for work that went well; TOOL_VERBOSE shows every line.
        if ok and not self.screen.chatty:
            return
        mark = (
            (Glyph.WAIT, "wait")
            if self.waiting
            else (Glyph.OK, "ok")
            if ok
            else (Glyph.FAIL, "fail")
        )
        self.screen.status(mark, self.label, (self.note, "dim"), Screen.span(self.seconds))
