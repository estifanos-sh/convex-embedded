import io
import threading
from typing import TYPE_CHECKING, ClassVar, override

from rich.console import Console

from tool.core.board import Board
from tool.core.screen import Screen
from tool.core.table import Table
from tool.core.task import Task
from tool.theme.glyph import Glyph
from tool.tui.event import Event

if TYPE_CHECKING:
    from multiprocessing.connection import Connection

    from rich.console import RenderableType

    from tool.core.screen import Shown
    from tool.core.table import Cell


class Feed(Screen):
    """A screen that sends what a command draws to the TUI, event by event, instead of a terminal.

    It runs in the command's own process. Its live region is sent as snapshots a few times a
    second while anything is shown, so the TUI animates without reaching into the command.
    """

    TICK: ClassVar[float] = 1 / Glyph.RATE

    def __init__(self, connection: Connection) -> None:
        super().__init__({}, out=io.StringIO(), err=io.StringIO())
        self.connection = connection
        self.animated = True
        self.sending = threading.Lock()
        self.stopped = threading.Event()
        self.ticker: threading.Thread | None = None

    @property
    @override
    def chatty(self) -> bool:
        return True

    def send(self, event: Event) -> None:
        with self.sending:
            self.connection.send(event)

    @override
    def line(self, *cells: Cell) -> None:
        self.send(Event("line", cells))

    @override
    def status(self, mark: Cell, label: str, note: Cell, seconds: str) -> None:
        self.send(Event("status", (mark, (label, "label"), note, (seconds, "dim"))))

    @override
    def result(self, text: object, end: str = "\n") -> None:
        self.send(Event("result", text=f"{text}{end}"))

    @override
    def table(self, table: Table, *, result: bool) -> None:
        self.send(Event("table", table=table))

    @override
    def render(self, renderable: RenderableType, *, result: bool = True) -> None:
        console = Console(file=io.StringIO(), theme=self.styles, force_terminal=True, width=100)
        with console.capture() as captured:
            console.print(renderable)
        self.send(Event("text", text=captured.get()))

    @override
    def block(self, title: Cell, body: list[str], footer: str = "") -> None:
        self.send(Event("block", (title, *((line, "") for line in body)), text=footer))

    @override
    def facts(self, title: Cell, facts: tuple[tuple[str, str], ...]) -> None:
        self.send(Event("facts", (title, *facts)))

    @override
    def show(self, item: Shown) -> None:
        with self.lock:
            self.shown.append(item)
            if self.ticker is None:
                self.ticker = threading.Thread(target=self.tick, daemon=True)
                self.ticker.start()

    @override
    def hide(self, item: Shown) -> None:
        with self.lock:
            if item in self.shown:
                self.shown.remove(item)
        self.send(Event("live", live=self.snapshot()))

    def tick(self) -> None:
        while not self.stopped.wait(self.TICK):
            self.send(Event("live", live=self.snapshot()))

    def snapshot(self) -> tuple[Table, ...]:
        """Return what the live region holds: the validate board, and each running task."""
        with self.lock:
            shown = list(self.shown)
        views = []
        for item in shown:
            if isinstance(item, Board):
                views.append(item.table())
            elif isinstance(item, Task):
                mark = (Glyph.WAIT, "wait") if item.waiting else (Screen.frame(), "run")
                row = (
                    mark,
                    (item.label, "label"),
                    (item.note, "subtle"),
                    (Screen.span(item.seconds), "dim"),
                )
                views.append(Table(("", "", "", ""), (row,), right=frozenset({3})))
        return tuple(views)

    @override
    def close(self) -> None:
        with self.lock:
            self.shown.clear()
        self.send(Event("live"))

    def stop(self) -> None:
        self.stopped.set()
