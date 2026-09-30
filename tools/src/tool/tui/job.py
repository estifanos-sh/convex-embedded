import contextlib
import multiprocessing
from multiprocessing import resource_tracker
import os
from pathlib import Path
import signal
import threading
import time
from typing import TYPE_CHECKING, ClassVar

from tool.core.commands import Commands
from tool.core.workspace import Workspace
from tool.tui.event import Event
from tool.tui.feed import Feed

if TYPE_CHECKING:
    from collections.abc import Callable
    from multiprocessing.connection import Connection
    from multiprocessing.process import BaseProcess

    from tool.core.table import Table


class Job:
    """One command run from the TUI: the same command classes, in a process of its own.

    Its own process is its own process group, so cancelling it is what ^C at a terminal is: SIGINT
    to the command and every tool it started, which `Session` turns into exit 130 after its locks
    and slots are released. Its descriptors 0-2 point at a log, never the TUI's terminal, so a
    tool that writes to its inherited stdout cannot tear the screen.
    """

    # Exit status of a job that never reported one (it was killed, or crashed).
    LOST: ClassVar[int] = -1

    def __init__(self, argv: list[str]) -> None:
        self.argv = argv
        self.line = " ".join(["tool", *argv])
        self.events: list[Event] = []
        self.live: tuple[Table, ...] = ()
        self.started = time.monotonic()
        self.ended: float | None = None
        self.code: int | None = None
        self.cancelled = False
        self.listeners: list[Callable[[Job, Event], None]] = []
        self.lock = threading.Lock()
        self.process: BaseProcess | None = None

    @property
    def seconds(self) -> float:
        return (self.ended or time.monotonic()) - self.started

    @property
    def running(self) -> bool:
        return self.code is None

    @property
    def ok(self) -> bool:
        return self.code == 0

    def subscribe(self, listener: Callable[[Job, Event], None]) -> None:
        """Call `listener` from the reader thread with each event from now on."""
        with self.lock:
            self.listeners.append(listener)

    @staticmethod
    def prepare() -> None:
        """Start multiprocessing's resource tracker while stderr is still the real one.

        Textual swaps `sys.stderr` for a capture while an app runs, and the tracker, started
        lazily by the first spawn, passes `sys.stderr`'s descriptor to its own process.
        """
        resource_tracker.ensure_running()

    def start(self) -> None:
        context = multiprocessing.get_context("spawn")
        ours, theirs = context.Pipe(duplex=False)
        log = Workspace.open().scratch / "tui" / f"{time.strftime('%Y%m%d-%H%M%S')}.log"
        log.parent.mkdir(parents=True, exist_ok=True)
        self.process = context.Process(target=Job.child, args=(self.argv, theirs, str(log)))
        self.process.start()
        theirs.close()
        threading.Thread(target=self.read, args=(ours,), daemon=True).start()

    def read(self, connection: Connection) -> None:
        with connection:
            while True:
                try:
                    event = connection.recv()
                except EOFError, OSError:
                    break
                self.take(event)
        if self.process is not None:
            self.process.join()
        if self.code is None:
            self.take(Event("exit", code=self.LOST))

    def take(self, event: Event) -> None:
        """Record one event and pass it on; the exit event ends the job."""
        with self.lock:
            if event.kind == "live":
                self.live = event.live
            else:
                self.events.append(event)
            if event.kind == "exit":
                self.code = event.code
                self.ended = time.monotonic()
                self.live = ()
            listeners = list(self.listeners)
        for listener in listeners:
            listener(self, event)

    def cancel(self) -> None:
        if self.process is None or self.process.pid is None or not self.running:
            return
        self.cancelled = True
        with contextlib.suppress(ProcessLookupError, PermissionError):
            os.killpg(self.process.pid, signal.SIGINT)

    @staticmethod
    def child(argv: list[str], connection: Connection, log: str) -> None:
        """Run `argv` in this process, drawing on a `Feed`; the entry of the job's process."""
        os.setpgid(0, 0)
        # A TUI already owns the terminal: commands' own output goes to the job's log.
        with Path(log).open("ab") as out:
            os.dup2(os.open(os.devnull, os.O_RDONLY), 0)
            os.dup2(out.fileno(), 1)
            os.dup2(out.fileno(), 2)
        os.environ.pop("TOOL_VERBOSE", None)
        feed = Feed(connection)
        try:
            code = Commands().run(argv, feed)
        except KeyboardInterrupt:
            code = 130
        except SystemExit as exited:
            code = exited.code if isinstance(exited.code, int) else 1
        feed.stop()
        feed.send(Event("exit", code=code))
        connection.close()
