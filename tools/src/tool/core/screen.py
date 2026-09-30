"""The terminal `tool` draws on: results on stdout, status on stderr, and one live region.

On a terminal (stderr a TTY, `NO_COLOR` unset, `TERM` not `dumb`) status is styled from the theme
(`tool/theme/`) and running work animates in a region redrawn in place below the lines already
printed. Anywhere else (a log, an agent, CI) every line is plain text written once, with the same
glyphs and words. `TOOL_VERBOSE` streams commands' own output to the terminal, which a redrawn
region would tear, so it keeps the styles and drops the animation.
"""

import os
import sys
import threading
import time
from typing import TYPE_CHECKING, Protocol, TextIO

from rich import box
from rich.console import Console, Group
from rich.live import Live
from rich.padding import Padding
from rich.style import Style
from rich.table import Table as Grid
from rich.text import Text
from rich.theme import Theme as Styles

from tool.core.excerpt import Excerpt
from tool.theme.glyph import Glyph
from tool.theme.theme import Theme

if TYPE_CHECKING:
    from collections.abc import Mapping

    from rich.console import RenderableType

    from tool.core.table import Cell, Table


class Shown(Protocol):
    """Something drawn in the live region while it lasts: a running task, the validate board."""

    def renderable(self) -> RenderableType: ...


class Screen:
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
        self.theme = Theme.open(env)
        self.styles = styles = Styles(self.theme.styles)
        self.console = Console(file=self.err, theme=styles, highlight=False) if self.fancy else None
        self.results = (
            Console(file=self.out, theme=styles, highlight=False) if self.colored else None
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

    @staticmethod
    def frame() -> str:
        return Glyph.spin(time.monotonic())

    def line(self, *cells: Cell) -> None:
        """Write one status line to stderr, above the live region when one is drawn."""
        with self.lock:
            if self.console is None:
                print("".join(text for text, _ in cells), file=self.err, flush=True)
            else:
                self.console.print(Text.assemble(*cells), soft_wrap=True)

    def status(self, mark: Cell, label: str, note: Cell, seconds: str) -> None:
        """Write a finished task's line: its mark, label and note, its time at the right edge."""
        with self.lock:
            if self.console is None:
                parts = [f"{mark[0]} {label}", note[0], seconds]
                print("  ".join(part for part in parts if part), file=self.err, flush=True)
                return
            self.console.print(self.row(mark, label, note, seconds))

    @staticmethod
    def row(mark: Cell, label: str, note: Cell, seconds: str) -> Grid:
        """Lay out one task: mark and label, a note that gives way first, the time flush right."""
        grid = Grid.grid(padding=(0, 1), expand=True)
        grid.add_column(width=1, no_wrap=True)
        grid.add_column(no_wrap=True)
        grid.add_column(ratio=1, no_wrap=True, overflow="ellipsis")
        grid.add_column(justify="right", no_wrap=True, style="dim")
        grid.add_row(
            Text(mark[0], style=mark[1]),
            Text(label, style="label"),
            Text(f" {note[0]}" if note[0] else "", style=note[1] or "dim"),
            seconds,
        )
        return grid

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
                console.print(Padding(self.grid(table, console.width - 2), (0, 0, 0, 2)))

    def render(self, renderable: RenderableType, *, result: bool = True) -> None:
        """Draw a renderable (a help page, a chart) on stdout as a result, or on stderr."""
        console = self.results if result else self.console
        with self.lock:
            if console is None:
                Console(
                    file=self.out if result else self.err,
                    theme=self.styles,
                    no_color=True,
                    highlight=False,
                ).print(renderable)
            else:
                console.print(renderable)

    @staticmethod
    def grid(table: Table, width: int = 80) -> Grid:
        """Lay out `table` tidily: a muted header over a hairline, no frame, a muted caption."""
        grid = Grid(
            title=table.title or None,
            caption=table.caption or None,
            box=box.SIMPLE_HEAD,
            border_style="rule",
            header_style="muted",
            title_style="head",
            caption_style="muted",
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
        """Write a block hung from a gutter: a failure's log excerpt under its title."""
        with self.lock:
            if self.console is None:
                lines = [title[0], *(f"  {Glyph.GUTTER} {line}" for line in body)]
                print("\n".join([*lines, *([f"  {footer}"] if footer else [])]), file=self.err)
                self.err.flush()
                return
            self.console.print(self.hung(title, body, footer))

    @staticmethod
    def hung(title: Cell, body: list[str], footer: str = "") -> RenderableType:
        """Lay out a title, its lines hung from a gutter, and a footer closing the gutter."""
        rule = "fail" if title[1] == "fail" else "rule"
        lines = [Text.assemble((f"{Glyph.TOP} ", rule), (title[0], title[1]))]
        lines.extend(
            Text.assemble((f"{Glyph.GUTTER}  ", rule), Screen.excerpted(text)) for text in body
        )
        if footer:
            lines.append(Text.assemble((f"{Glyph.BOTTOM} ", rule), (footer, "dim")))
        return Padding(Group(*lines), (0, 0, 0, 2))

    @staticmethod
    def excerpted(text: str) -> Text:
        """Style a failure block's line: an error as the failure, a folded repeat as a warning."""
        line = Text.from_ansi(text)
        if Excerpt.error(line.plain):
            line.stylize("fail")
        elif line.plain.startswith(Glyph.TIMES):
            line.stylize("warn")
        return line

    def facts(self, title: Cell, facts: tuple[tuple[str, str], ...]) -> None:
        """Write an error's named parts as key-value lines under its title."""
        with self.lock:
            if self.console is None:
                width = max((len(name) for name, _ in facts), default=0)
                lines = [title[0], *(f"  {name:>{width}}  {value}" for name, value in facts)]
                print("\n".join(lines), file=self.err, flush=True)
                return
            self.console.print(self.named(title, facts))

    @staticmethod
    def named(title: Cell, facts: tuple[tuple[str, str], ...]) -> RenderableType:
        """Lay out a title over key-value lines, keys right-aligned, a fix in the fix style."""
        grid = Grid.grid(padding=(0, 2, 0, 0))
        grid.add_column(justify="right", style="key", no_wrap=True)
        grid.add_column(style="value")
        for name, value in facts:
            grid.add_row(name, Text(value, style="fix" if name == "fix" else "value"))
        return Group(Text.assemble("  ", title), Padding(grid, (0, 0, 0, 4)))

    def pill(self, text: str) -> Text:
        """Return `text` as a label on the accent gradient: the header's command."""
        painted = Text(f" {text} ", style=Style(bold=True, color=self.theme.palette.strong))
        last = max(len(painted) - 1, 1)
        for index in range(len(painted)):
            painted.stylize(Style(bgcolor=self.theme.accent.at(index / last)), index, index + 1)
        return painted

    def show(self, item: Shown) -> None:
        if not self.animated or self.console is None:
            return
        with self.lock:
            self.shown.append(item)
            if self.live is None:
                self.live = Live(
                    get_renderable=self.draw,
                    console=self.console,
                    refresh_per_second=Glyph.RATE,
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

    def draw(self) -> RenderableType:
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
