from dataclasses import dataclass, field
import queue
import threading
from typing import TYPE_CHECKING

from tool.core.board import Board
from tool.core.cancel import Cancel
from tool.core.outcome import Outcome

if TYPE_CHECKING:
    from collections.abc import Callable, Mapping

    from tool.core.report import Body, Report, Step
    from tool.core.shell import Shell
    from tool.core.verdicts import Verdicts


@dataclass
class Graph:
    """One run of a report's steps: what is pending, what runs, and what each finished as.

    Each step runs on a daemon thread of its own and hands its result back on `finished`, so a
    stopped run never waits on a step that is only waiting for a lock.
    """

    report: Report
    bodies: Mapping[str, Body]
    needs: dict[str, tuple[str, ...]]
    shell: Shell
    cache: tuple[Verdicts, Callable[[str], str | None]] | None
    refresh: bool
    cancel: Cancel | None
    pending: dict[str, None] = field(default_factory=dict)
    running: set[str] = field(default_factory=set)
    keys: dict[str, str | None] = field(default_factory=dict)
    finished: queue.SimpleQueue[Step] = field(default_factory=queue.SimpleQueue)
    CANCELLED = ("cancelled: an earlier step failed",)

    def run(self) -> None:
        """Start each step once what it needs passed; with a `cancel`, stop at the first failure."""
        self.pending = dict.fromkeys(self.bodies)
        with Board(self.shell.output, self.needs) as board:
            try:
                while self.pending or self.running:
                    if self.cancel is not None and self.cancel.cancelled:
                        self.abandon(board)
                        return
                    self.begin(board)
                    if self.running:
                        self.collect(board, self.finished.get())
            except BaseException:
                if self.cancel is not None:
                    self.cancel.cancel()
                raise

    def begin(self, board: Board) -> None:
        """Start every pending step whose needs have all finished."""
        for name in [n for n in self.bodies if n in self.pending]:
            if self.cancel is not None and self.cancel.cancelled:
                return
            if any(n in self.pending or n in self.running for n in self.needs[name]):
                continue
            del self.pending[name]
            self.keys[name] = None if self.cache is None else self.cache[1](name)
            settled = self.report.settle(
                name,
                self.needs[name],
                self.cache,
                self.keys[name],
                refresh=self.refresh,
            )
            if settled is not None:
                board.finish(settled)
                continue
            board.start(name)
            scoped = self.shell.showing(self.shell.output.within(board.row(name)))
            self.running.add(name)
            threading.Thread(
                target=self.step,
                args=(name, scoped),
                name=f"step-{name}",
                daemon=True,
            ).start()

    def collect(self, board: Board, step: Step) -> None:
        self.running.discard(step.name)
        board.finish(step)
        if self.cache is not None:
            self.report.remember(step, self.cache[0], self.keys.get(step.name))

    def step(self, name: str, shell: Shell) -> None:
        """Run one step and hand its result to the run, however it ends.

        A failure cancels the run here, before the run hears of it, so no step starts after it.
        """
        body = self.bodies[name]
        try:
            step = self.report.step(name, lambda log: body(shell.logged(log)), self.cancel)
        except BaseException as crash:
            problem = f"{type(crash).__name__}: {crash}"
            if self.cancel is not None:
                self.cancel.cancel()
            self.finished.put(self.report.record(name, 0.0, None, Outcome(problems=(problem,))))
            raise
        if self.cancel is not None and not step.ok and not step.cancelled:
            self.cancel.cancel()
        self.finished.put(step)

    def abandon(self, board: Board) -> None:
        """Record what a stopped run will not finish: the steps not started, then those running.

        Each running step's commands were stopped, so it ends at once unless it waits on a lock;
        one still running after the grace is recorded as cancelled where it stands.
        """
        for name in list(self.pending):
            del self.pending[name]
            board.finish(self.cancelled(name))
        while self.running:
            try:
                step = self.finished.get(timeout=Cancel.GRACE)
            except queue.Empty:
                break
            self.running.discard(step.name)
            board.finish(step)
        for name in sorted(self.running):
            board.finish(self.cancelled(name))
        self.running.clear()

    def cancelled(self, name: str) -> Step:
        return self.report.record(name, 0.0, None, Outcome(problems=self.CANCELLED), cancelled=True)
