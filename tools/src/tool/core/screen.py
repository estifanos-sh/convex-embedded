"""The terminal `tool` draws on: results on stdout, status on stderr, and one live region.

On a terminal (stderr a TTY, `NO_COLOR` unset, `TERM` not `dumb`) status is colored and running
work animates in a region redrawn in place below the lines already printed. Anywhere else (a log,
an agent, CI) every line is plain text written once. `TOOL_VERBOSE` streams commands' own output
to the terminal, which a redrawn region would tear, so it keeps color and drops the animation.
"""

import os
import sys
import threading
import time
from typing import TYPE_CHECKING, ClassVar, Protocol, TextIO

from rich import box
from rich.console import Console, Group
from rich.live import Live
from rich.panel import Panel
from rich.table import Table as Grid
from rich.text import Text
from rich.theme import Theme

if TYPE_CHECKING:
    from collections.abc import Mapping

    from rich.console import RenderableType

    from tool.core.table import Cell, Table


class Shown(Protocol):
    """Something drawn in the live region while it lasts: a running task, the validate board."""

    def renderable(self) -> RenderableType: ...


class Screen:
    STYLES: ClassVar[dict[str, str]] = {
        "ok": "green",
        "best": "bold green",
        "fail": "bold red",
        "hit": "cyan",
        "skip": "dim",
        "wait": "yellow",
        "run": "bold blue",
        "warn": "yellow",
        "dim": "dim",
        "bold": "bold",
        "head": "bold magenta",
        "change": "magenta",
        "label": "bold",
    }
    FRAMES = "⠋⠙⠹⠸⠼⠴⠦⠧⠇⠏"

    def __init__(
        self,
        env: Mapping[str, str] | None = None,
        *,
        out: TextIO | None = None,
        err: TextIO | None = None,
    ) -> None:
        env = os.environ if env is None else env
        self._out = out
        self._err = err
        colorless = bool(env.get("NO_COLOR")) or env.get("TERM") == "dumb"
        self.fancy = not colorless and self.terminal(self.err)
        self.colored = not colorless and self.terminal(self.out)
        self.animated = self.fancy and not env.get("TOOL_VERBOSE")
        self.verbose = bool(env.get("TOOL_VERBOSE"))
        self.lock = threading.RLock()
        self.shown: list[Shown] = []
        self.live: Live | None = None
        theme = Theme(self.STYLES)
        self.console = Console(file=self.err, theme=theme, highlight=False) if self.fancy else None
        self.results = (
            Console(file=self.out, theme=theme, highlight=False) if self.colored else None
        )

    @property
    def out(self) -> TextIO:
        return self._out or sys.stdout

    @property
    def err(self) -> TextIO:
        return self._err or sys.stderr

    @property
    def chatty(self) -> bool:
        """Whether work that went well is shown: on a terminal, or when TOOL_VERBOSE asks."""
        return self.terminal(self.err) or self.verbose

    @staticmethod
    def terminal(stream: TextIO) -> bool:
        try:
            return stream.isatty()
        except ValueError, AttributeError:
            return False

    @staticmethod
    def span(seconds: float) -> str:
        """Say how long something took: `0.4s`, `12.3s`, `3m12s`, `1h02m`."""
        if seconds < 60:  # noqa: PLR2004 -- a minute
            return f"{seconds:.1f}s"
        minutes, rest = divmod(int(seconds), 60)
        if minutes < 60:  # noqa: PLR2004 -- an hour
            return f"{minutes}m{rest:02d}s"
        return f"{minutes // 60}h{minutes % 60:02d}m"

    @classmethod
    def frame(cls) -> str:
        return cls.FRAMES[int(time.monotonic() * 10) % len(cls.FRAMES)]

    def line(self, *cells: Cell) -> None:
        """Write one status line to stderr, above the live region when one is drawn."""
        with self.lock:
            if self.console is None:
                print("".join(text for text, _ in cells), file=self.err, flush=True)
            else:
                self.console.print(Text.assemble(*cells), soft_wrap=True)

    def result(self, text: object, end: str = "\n") -> None:
        with self.lock:
            if self.console is not None and self.live is not None and self.terminal(self.out):
                self.console.print(Text(str(text)), end=end, soft_wrap=True)
            else:
                print(text, end=end, file=self.out, flush=True)

    def table(self, table: Table, *, result: bool) -> None:
        """Draw `table` on stdout as a result, or on stderr as status."""
        console = self.results if result else self.console
        with self.lock:
            if console is None:
                print(table.plain(), file=self.out if result else self.err, flush=True)
            else:
                console.print(self.grid(table, console.width))

    @staticmethod
    def grid(table: Table, width: int = 80) -> Grid:
        grid = Grid(
            title=table.title or None,
            caption=table.caption or None,
            box=box.SIMPLE_HEAD,
            header_style="dim",
            title_style="bold",
            title_justify="left",
            caption_justify="left",
            show_header=any(table.columns),
            show_edge=False,
            pad_edge=False,
        )
        widths = [
            max([len(column), *(len(row[index][0]) for row in table.rows)])
            for index, column in enumerate(table.columns)
        ]
        # The wide column takes what the others leave, each with its padding and separator.
        rest = sum(width + 3 for index, width in enumerate(widths) if index != table.wide)
        for index, column in enumerate(table.columns):
            grid.add_column(
                column,
                justify="right" if index in table.right else "left",
                no_wrap=index == table.wide,
                overflow="ellipsis" if index == table.wide else "fold",
                max_width=max(table.NARROWEST, width - rest) if index == table.wide else None,
            )
        for row in table.rows:
            grid.add_row(*(Text(text, style=style) for text, style in row))
        return grid

    def block(self, title: Cell, body: list[str], footer: str = "") -> None:
        """Write a framed block: a failure's log excerpt, an error's facts."""
        with self.lock:
            if self.console is None:
                lines = [title[0], *(f"  │ {line}" for line in body)]
                print("\n".join([*lines, *([f"  {footer}"] if footer else [])]), file=self.err)
                self.err.flush()
                return
            self.console.print(
                Panel(
                    Text.from_ansi("\n".join(body)),
                    title=Text(title[0], style=title[1]),
                    title_align="left",
                    subtitle=Text(footer, style="dim") if footer else None,
                    subtitle_align="left",
                    border_style="red" if title[1] == "fail" else "dim",
                    box=box.ROUNDED,
                ),
            )

    def facts(self, title: Cell, facts: tuple[tuple[str, str], ...]) -> None:
        """Write an error's named parts as a red panel."""
        if self.console is None:
            return
        grid = Grid.grid(padding=(0, 2))
        grid.add_column(style="bold")
        grid.add_column()
        for name, value in facts:
            grid.add_row(name, Text(value, style="green" if name == "fix" else ""))
        with self.lock:
            self.console.print(
                Panel(
                    grid,
                    title=Text(title[0], style=title[1]),
                    title_align="left",
                    border_style="red",
                    box=box.ROUNDED,
                ),
            )

    def show(self, item: Shown) -> None:
        if not self.animated or self.console is None:
            return
        with self.lock:
            self.shown.append(item)
            if self.live is None:
                self.live = Live(
                    get_renderable=self.render,
                    console=self.console,
                    refresh_per_second=10,
                    transient=True,
                    redirect_stdout=False,
                    redirect_stderr=False,
                )
                self.live.start()

    def hide(self, item: Shown) -> None:
        # The region stays up, empty, until `close`: rich leaves a blank line each time a live
        # display stops, so stopping it between tasks would space every step line apart.
        with self.lock:
            if item in self.shown:
                self.shown.remove(item)
            if self.live is not None:
                self.live.refresh()

    def render(self) -> RenderableType:
        with self.lock:
            shown = list(self.shown)
        return Group(*(item.renderable() for item in shown))

    def close(self) -> None:
        """Stop the live region, leaving what it last drew erased."""
        with self.lock:
            self.shown.clear()
            if self.live is not None:
                self.live.stop()
                self.live = None
