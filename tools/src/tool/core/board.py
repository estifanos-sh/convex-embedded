import time
from typing import TYPE_CHECKING, ClassVar, Self

from tool.core.row import Row
from tool.core.screen import Screen
from tool.core.table import Table
from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from collections.abc import Mapping

    from rich.console import RenderableType

    from tool.core.output import Output
    from tool.core.report import Step


class Board:
    """A validation's steps as they run.

    On a terminal it is one table redrawn in place; elsewhere a line when each step starts and one
    when it ends.
    """

    COLUMNS: ClassVar[tuple[str, ...]] = ("", "step", "state", "time", "tests", "detail")
    RIGHT: ClassVar[frozenset[int]] = frozenset({3})

    def __init__(self, output: Output, needs: Mapping[str, tuple[str, ...]]) -> None:
        self.output = output
        self.rows = {name: Row(name, wanted) for name, wanted in needs.items()}
        self.started = time.monotonic()
        self.width = max(map(len, needs), default=0)

    def __enter__(self) -> Self:
        self.output.screen.show(self)
        return self

    def __exit__(self, *_: object) -> None:
        self.output.screen.hide(self)

    def row(self, name: str) -> Row:
        return self.rows[name]

    def start(self, name: str) -> None:
        self.rows[name].start()
        # Off a terminal a step's line comes when it ends; TOOL_VERBOSE also marks its start.
        if not self.output.screen.animated and self.output.screen.verbose:
            self.output.screen.line(
                (f"{Glyph.CURSOR} ", "run"),
                (f"{name:<{self.width}}", "label"),
                ("  started", "dim"),
            )

    def finish(self, step: Step) -> None:
        self.rows[step.name].finish(step)
        if not self.output.screen.animated:
            self.output.screen.line(*step.line_cells(self.width))

    def table(self) -> Table:
        rows = tuple(
            row.cells(
                tuple(
                    need for need in row.needs if need in self.rows and not self.rows[need].settled
                ),
            )
            for row in self.rows.values()
        )
        return Table(self.COLUMNS, rows, caption=self.caption(), right=self.RIGHT)

    def caption(self) -> str:
        rows = self.rows.values()
        running = sum(row.started is not None and not row.settled for row in rows)
        settled = [row.step for row in rows if row.step is not None]
        failed = sum(not step.ok for step in settled)
        parts = [f"{running} running", f"{len(settled)}/{len(self.rows)} done"]
        if failed:
            parts.append(f"{failed} failed")
        parts.append(Screen.span(time.monotonic() - self.started))
        return " · ".join(parts)

    def renderable(self) -> RenderableType:
        return Screen.grid(self.table())
