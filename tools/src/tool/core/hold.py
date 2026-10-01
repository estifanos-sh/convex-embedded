"""A per-checkout lock that readers share and a writer holds alone.

`gate` gives a waiting writer priority over readers that ask after it.
"""

import contextlib
from dataclasses import dataclass
from typing import TYPE_CHECKING, Literal

from tool.core.budget import Budget
from tool.core.error import RefusalError
from tool.core.lock import Lock

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

    from tool.core.shell import Shell

type Mode = Literal["read", "write"]


@dataclass(frozen=True, slots=True)
class Hold:
    path: Path
    gate: Path
    # Set in the environment of whatever runs under the lock, child `tool` processes included, as
    # `<mode>:<lock path>`, so a step nested in a held one runs inside it instead of waiting on it.
    variable: str
    # Who a writer waits for, and who a reader waits for.
    readers: str
    writer: str

    def held(self, shell: Shell) -> Mode | None:
        mode, _, path = shell.env.get(self.variable, "").partition(":")
        if path != str(self.path):
            return None
        return "write" if mode == "write" else "read" if mode == "read" else None

    @contextlib.contextmanager
    def read(self, shell: Shell, what: str) -> Iterator[Shell]:
        """Hold it shared while `what` runs."""
        if self.held(shell) is not None:
            yield shell
            return
        with self._take(shell, what, shared=True) as held:
            yield held

    @contextlib.contextmanager
    def write(self, shell: Shell, what: str) -> Iterator[Shell]:
        """Hold it alone while `what` runs."""
        match self.held(shell):
            case "write":
                yield shell
                return
            case "read":
                raise RefusalError(
                    action=f"{what} in {self.path.parent}",
                    reason=f"this process holds the {self.path.stem} lock shared, as a reader",
                )
            case None:
                with self._take(shell, what, shared=False) as held:
                    yield held

    @contextlib.contextmanager
    def _take(self, shell: Shell, what: str, *, shared: bool) -> Iterator[Shell]:
        Budget.open(shell.env).ordered(shell.env, f"take the {self.path.stem} lock for {what}")
        self.path.parent.mkdir(parents=True, exist_ok=True)
        gate = self._wait(self.gate, shell, what, shared=shared)
        try:
            lock = self._wait(self.path, shell, what, shared=shared)
        finally:
            gate.close()
        try:
            yield shell.with_env({self.variable: f"{'read' if shared else 'write'}:{self.path}"})
        finally:
            lock.close()

    def _wait(self, path: Path, shell: Shell, what: str, *, shared: bool) -> Lock:
        lock = Lock.open(path, shared=shared, block=False)
        if lock is None:
            holders = self.writer if shared else self.readers
            where = self.path.parent
            with shell.waiting(f"{self.path.stem}: {what} waits for {holders} using {where}"):
                lock = Lock.open(path, shared=shared)
        return lock
