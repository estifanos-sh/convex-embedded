"""Drives `holder.py` processes: start one, see when it holds or waits, and release it."""

from pathlib import Path
import select
import subprocess
import sys
import threading
from typing import TYPE_CHECKING

import pytest

if TYPE_CHECKING:
    from collections.abc import Callable, Iterable, Mapping

HOLDER = Path(__file__).with_name("holder.py")
# A hang guard only: every wait below ends on its condition, and reaches this only when the code
# under test hangs.
HANG = 120.0
POLL = 0.05


class Contender:
    def __init__(self, env: Mapping[str, str], kind: str, record: Path) -> None:
        self.process = subprocess.Popen(
            [sys.executable, str(HOLDER), kind, str(record)],
            env=dict(env),
            cwd=record.parent,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
        )

    @property
    def pid(self) -> int:
        return self.process.pid

    @property
    def stdout(self) -> int:
        assert self.process.stdout is not None
        return self.process.stdout.fileno()

    def held(self, line: str = "held") -> Contender:
        """Wait until it says `line`: by default, that it holds what it contends for."""
        assert self.process.stdout is not None
        assert select.select([self.stdout], [], [], HANG)[0], "holder never held"
        assert self.process.stdout.readline().strip() == line
        return self

    def proceed(self) -> None:
        """Let a holder that waits for a line take its next hold."""
        assert self.process.stdin is not None
        self.process.stdin.write("\n")
        self.process.stdin.flush()

    def refused(self) -> str:
        """Wait for it to exit failing; return what it said on stderr."""
        assert self.process.wait(timeout=HANG) != 0
        assert self.process.stderr is not None
        return self.process.stderr.read()

    @property
    def holding(self) -> bool:
        """Whether it has said it holds, without waiting."""
        return bool(select.select([self.stdout], [], [], 0)[0])

    def said(self) -> str:
        """Wait for its next line of status on stderr."""
        assert self.process.stderr is not None
        assert select.select([self.process.stderr.fileno()], [], [], HANG)[0], "holder is silent"
        return self.process.stderr.readline()

    def release(self) -> None:
        assert self.process.stdin is not None
        self.process.stdin.close()
        assert self.process.wait(timeout=HANG) == 0, (
            self.process.stderr and self.process.stderr.read()
        )

    def kill(self) -> None:
        self.process.kill()
        self.process.wait(timeout=HANG)

    @staticmethod
    def next(contenders: Iterable[Contender]) -> Contender:
        """Wait until one of `contenders` holds; return it."""
        waiting = {contender.stdout: contender for contender in contenders}
        ready, _, _ = select.select(list(waiting), [], [], HANG)
        assert ready, "no holder ever held"
        return waiting[ready[0]].held()

    @staticmethod
    def until(condition: Callable[[], object], thread: threading.Thread | None = None) -> None:
        """Wait until `condition` holds, failing if `thread` finishes first."""
        pause = threading.Event()
        for _ in range(int(HANG / POLL)):
            if condition():
                return
            assert thread is None or thread.is_alive(), "finished before it should have waited"
            pause.wait(POLL)
        pytest.fail("hung")

    @staticmethod
    def thread(body: Callable[[], None]) -> threading.Thread:
        thread = threading.Thread(target=body, daemon=True)
        thread.start()
        return thread

    @staticmethod
    def joined(thread: threading.Thread) -> None:
        thread.join(HANG)
        assert not thread.is_alive(), "hung"
