from dataclasses import dataclass, field
import threading
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import RefusalError
from tool.core.shell import Shell

if TYPE_CHECKING:
    from collections.abc import Callable

    from tool.core.shell import Process


@dataclass(frozen=True, slots=True)
class Cancel:
    """A run's switch that stops every command its steps started, and starts no other.

    Each command it watches runs in a process group of its own, so stopping the group reaches what
    the command started too (cargo's rustc, vitest's workers). Starting a command and cancelling
    take one lock, so no command starts after a cancel has begun.
    """

    event: threading.Event = field(default_factory=threading.Event)
    lock: threading.Lock = field(default_factory=threading.Lock)
    processes: set[Process] = field(default_factory=set)
    # How long a terminated group has to exit before it is killed.
    GRACE: ClassVar[float] = 5.0

    @property
    def cancelled(self) -> bool:
        return self.event.is_set()

    def start(self, launch: Callable[[], Process]) -> Process:
        """Launch a command and watch it; refuse once the run is cancelled."""
        with self.lock:
            if self.event.is_set():
                raise RefusalError(
                    action="start a command",
                    reason="the run was cancelled",
                    fix="nothing: an earlier step failed and the run stopped",
                )
            process = launch()
            self.processes.add(process)
        return process

    def forget(self, process: Process) -> None:
        with self.lock:
            self.processes.discard(process)

    def cancel(self) -> None:
        """Stop every watched command's process group; return once each has exited."""
        with self.lock:
            self.event.set()
            running = list(self.processes)
        Shell.stop(running, self.GRACE)
