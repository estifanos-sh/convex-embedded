"""The checkout's built package, which builds write and test runs read.

`tool generate`, `tool build` and `vp pack` rewrite `dist/` (the native addon and the WASM
artifact among it) in place, so a build under a running test run swaps the artifact that run
loaded. A build takes `dist.lock` exclusively and a test run takes it shared, both in the
checkout's own scratch directory, so the two serialize per checkout and lanes never wait on each
other. `dist-gate.lock` gives a waiting build priority over test runs that start after it.
"""

import contextlib
from dataclasses import dataclass
from typing import TYPE_CHECKING, Literal

from tool.core.error import RefusalError
from tool.core.lock import Lock

if TYPE_CHECKING:
    from collections.abc import Iterator
    from pathlib import Path

    from tool.core.shell import Shell
    from tool.core.workspace import Workspace

# Set in the environment of whatever runs under the lock, child `tool` processes included, as
# `<mode>:<lock path>`, so a step nested in a held one runs inside it instead of waiting on it.
HELD = "CONVEX_EMBEDDED_ARTIFACTS"
type Mode = Literal["read", "write"]


@dataclass(frozen=True, slots=True)
class Dist:
    path: Path
    gate: Path

    @classmethod
    def open(cls, workspace: Workspace) -> Dist:
        return cls(workspace.scratch / "dist.lock", workspace.scratch / "dist-gate.lock")

    def held(self, shell: Shell) -> Mode | None:
        mode, _, path = shell.env.get(HELD, "").partition(":")
        if path != str(self.path):
            return None
        return "write" if mode == "write" else "read" if mode == "read" else None

    @contextlib.contextmanager
    def read(self, shell: Shell, what: str) -> Iterator[Shell]:
        """Hold the built package unchanged while `what` runs on it."""
        if self.held(shell) is not None:
            yield shell
            return
        with self._take(shell, what, shared=True) as held:
            yield held

    @contextlib.contextmanager
    def write(self, shell: Shell, what: str) -> Iterator[Shell]:
        """Hold the built package alone while `what` rebuilds it."""
        match self.held(shell):
            case "write":
                yield shell
                return
            case "read":
                raise RefusalError(
                    action=f"{what} in {self.path.parent}",
                    reason="this process is running tests on the build it would replace",
                )
            case None:
                with self._take(shell, what, shared=False) as held:
                    yield held

    @contextlib.contextmanager
    def _take(self, shell: Shell, what: str, *, shared: bool) -> Iterator[Shell]:
        self.path.parent.mkdir(parents=True, exist_ok=True)
        gate = self._wait(self.gate, shell, what, shared=shared)
        try:
            lock = self._wait(self.path, shell, what, shared=shared)
        finally:
            gate.close()
        try:
            yield shell.with_env({HELD: f"{'read' if shared else 'write'}:{self.path}"})
        finally:
            lock.close()

    def _wait(self, path: Path, shell: Shell, what: str, *, shared: bool) -> Lock:
        lock = Lock.open(path, shared=shared, block=False)
        if lock is None:
            holders = "a build" if shared else "the test runs and builds"
            with shell.waiting(f"dist: {what} waits for {holders} using {self.path.parent}"):
                lock = Lock.open(path, shared=shared)
        return lock
