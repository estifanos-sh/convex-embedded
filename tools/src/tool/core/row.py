import time
from typing import TYPE_CHECKING

from tool.core.screen import Screen
from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from tool.core.report import Step
    from tool.core.table import Cell
    from tool.core.task import Task


class Row:
    """One step of a validation as the board shows it: queued, running, waiting, then its step."""

    def __init__(self, name: str, needs: tuple[str, ...]) -> None:
        self.name = name
        self.needs = needs
        self.started: float | None = None
        self.task: Task | None = None
        self.step: Step | None = None

    def start(self) -> None:
        self.started = time.monotonic()

    def doing(self, task: Task) -> None:
        self.task = task

    def done(self, task: Task) -> None:
        if self.task is task:
            self.task = None

    def finish(self, step: Step) -> None:
        self.step = step
        self.task = None

    @property
    def settled(self) -> bool:
        return self.step is not None

    def cells(self, pending: tuple[str, ...]) -> tuple[Cell, ...]:
        """Show the row; `pending` names the steps it needs that have not finished yet."""
        if self.step is not None:
            return self.step.cells()
        if self.started is None:
            waiting = f"after {', '.join(pending)}" if pending else "queued"
            return (
                (Glyph.QUEUED, "dim"),
                (self.name, "dim"),
                ("waiting", "dim"),
                ("", ""),
                ("", ""),
                (waiting, "dim"),
            )
        seconds = Screen.span(time.monotonic() - self.started)
        task = self.task
        if task is not None and task.waiting:
            return (
                (Screen.frame(), "wait"),
                (self.name, "label"),
                ("waiting", "wait"),
                (seconds, "dim"),
                ("", ""),
                (task.text, "wait"),
            )
        note = "" if task is None else task.text
        return (
            (Screen.frame(), "run"),
            (self.name, "label"),
            ("running", "run"),
            (seconds, "dim"),
            ("", ""),
            (note, "dim"),
        )
