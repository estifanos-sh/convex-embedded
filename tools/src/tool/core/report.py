from collections.abc import Callable
from dataclasses import asdict, dataclass, field
import json
import threading
import time
import traceback
from typing import TYPE_CHECKING, ClassVar

from tool.core.board import Board
from tool.core.cancel import Cancel
from tool.core.error import ToolError
from tool.core.graph import Graph
from tool.core.outcome import Outcome
from tool.core.screen import Screen
from tool.core.shell import Shell
from tool.core.table import Table
from tool.core.verdicts import Verdict
from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from collections.abc import Iterable, Mapping
    from pathlib import Path

    from tool.core.table import Cell
    from tool.core.tally import Tally
    from tool.core.verdicts import Verdicts

type Body = Callable[[Shell], Outcome | None]


@dataclass(frozen=True, slots=True)
class Step:
    name: str
    ok: bool
    seconds: float
    log: str | None
    tally: Tally | None
    problems: tuple[str, ...]
    # Skipped because its inputs are unchanged since it last passed; `seconds` is that run's.
    cached: bool = False
    # Stopped, or never started, because another step failed first in a run that stops there.
    cancelled: bool = False

    def line(self) -> str:
        status = (
            "hit " if self.cached else "ok  " if self.ok else "STOP" if self.cancelled else "FAIL"
        )
        tests = ""
        if self.tally is not None:
            tally = self.tally
            tests = f"  {tally.executed} run, {tally.failed} failed, {tally.skipped} skipped"
        return f"{status} {self.name:<12} {self.seconds:7.1f}s{tests}"

    @property
    def state(self) -> str:
        if self.cached:
            return "hit"
        if self.ok:
            return "ok"
        if self.cancelled:
            return "cancelled"
        return "needs" if self.log is None and self.problems[:1] != () else "failed"

    MARKS: ClassVar[dict[str, Cell]] = {
        "ok": (Glyph.OK, "ok"),
        "hit": (Glyph.HIT, "hit"),
        "failed": (Glyph.FAIL, "fail"),
        "needs": (Glyph.QUEUED, "skip"),
        "cancelled": (Glyph.QUEUED, "skip"),
    }

    @property
    def tests(self) -> Cell:
        tally = self.tally
        if tally is None:
            return ("", "")
        text = f"{tally.executed} run, {tally.failed} failed, {tally.skipped} skipped"
        return (text, "fail" if tally.failed or tally.errors else "dim" if self.cached else "")

    def cells(self) -> tuple[Cell, ...]:
        """Return the step as a board or summary row: mark, name, state, time, tests, detail."""
        state = self.state
        mark, style = self.MARKS[state]
        detail = self.problems[0].splitlines()[0] if self.problems else ""
        return (
            (mark, style),
            (self.name, "skip" if state in {"needs", "cancelled"} else ""),
            (state, style),
            ("" if state == "needs" else Screen.span(self.seconds), "dim"),
            self.tests,
            (detail if len(detail) <= self.DETAIL else f"{detail[: self.DETAIL - 1]}…", style),
        )

    DETAIL: ClassVar[int] = 72

    def line_cells(self, width: int) -> tuple[Cell, ...]:
        """Return the step as one status line, for a screen that redraws nothing.

        It reads like any task's line: the mark, the name padded to `width`, what the step found,
        and its time last; a passed step says nothing more than its tests.
        """
        mark, name, _, seconds, tests, detail = self.cells()
        notes = [
            cell
            for cell in (
                ("unchanged since it passed", "hit") if self.cached else ("", ""),
                tests,
                detail,
            )
            if cell[0]
        ]
        return (
            (f"{mark[0]} ", mark[1]),
            (f"{name[0]:<{width}}", "label"),
            *((f"  {text}", style) for text, style in notes),
            (f"  {seconds[0]}" if seconds[0] else "", "dim"),
        )


@dataclass
class Report:
    """One validation run: every step, written as `report.json` and `summary.txt`."""

    name: str
    directory: Path
    steps: list[Step] = field(default_factory=list)
    lock: threading.Lock = field(default_factory=threading.Lock, repr=False, compare=False)

    @classmethod
    def open(cls, name: str, directory: Path) -> Report:
        directory.mkdir(parents=True, exist_ok=True)
        return cls(name, directory)

    def run(  # noqa: PLR0913 -- a graph, its shell, needs and cache, and how it ends
        self,
        bodies: Mapping[str, Body],
        shell: Shell,
        needs: Mapping[str, tuple[str, ...]] | None = None,
        cache: tuple[Verdicts, Callable[[str], str | None]] | None = None,
        *,
        refresh: bool = False,
        stop: bool = False,
    ) -> None:
        """Run each body as a step, its output logged to the step's own file.

        A step starts once every step it needs has passed, so independent steps run at once; the
        budget, the jobserver and the `dist` and tree locks bound what they do concurrently. A step
        whose dependency failed is recorded as failed without running. With `cache`, a step whose
        input key, taken when the step would start (after the steps it needs), matches the verdict
        of its last pass is recorded as a hit without running; with `refresh`, every step runs and
        its verdict is still recorded.

        With `stop`, the first step that fails ends the run: every command the running steps
        started is stopped, its process group terminated, no other step starts, and each is
        recorded as cancelled. A step still waiting on a lock after the stop's grace is recorded
        too and left behind: its thread is a daemon's, and it can start no command.
        """
        graph = {
            name: tuple(n for n in (needs or {}).get(name, ()) if n in bodies) for name in bodies
        }
        cancel = Cancel() if stop else None
        scoped = shell if cancel is None else shell.cancelling(cancel)
        Graph(self, bodies, graph, scoped, cache, refresh, cancel).run()
        order = list(bodies)
        self.steps.sort(
            key=lambda step: order.index(step.name) if step.name in order else len(order),
        )
        self.write()

    def settle(
        self,
        name: str,
        needs: tuple[str, ...],
        cache: tuple[Verdicts, Callable[[str], str | None]] | None,
        key: str | None,
        *,
        refresh: bool,
    ) -> Step | None:
        """Record a step that does not run: one whose need failed, or a cache hit."""
        failed = [n for n in needs if not self.passed(n)]
        if failed:
            return self.record(name, 0.0, None, Outcome(problems=(f"needs {', '.join(failed)}",)))
        if cache is None or refresh:
            return None
        return self.hit(name, cache[0], key)

    def hit(self, name: str, verdicts: Verdicts, key: str | None) -> Step | None:
        verdict = None if key is None else verdicts.read(name, key)
        if verdict is None:
            return None
        step = Step(
            name,
            ok=True,
            seconds=verdict.seconds,
            log=None,
            tally=verdict.tally,
            problems=(),
            cached=True,
        )
        with self.lock:
            self.steps.append(step)
            self.write()
        return step

    def remember(self, step: Step, verdicts: Verdicts, key: str | None) -> None:
        if step.ok and key is not None:
            verdicts.write(step.name, Verdict(key, step.seconds, step.tally))

    def passed(self, name: str) -> bool:
        return any(step.name == name and step.ok for step in self.steps)

    def step(
        self,
        name: str,
        body: Callable[[Path], Outcome | None],
        cancel: Cancel | None = None,
    ) -> Step:
        """Run one step; one that fails once `cancel` stopped the run was cancelled, not failed."""
        log = self.directory / f"{name}.txt"
        log.write_text("")
        started = time.monotonic()
        try:
            outcome = body(log) or Outcome()
        except ToolError as failure:
            outcome = Outcome(problems=(str(failure),))
        except Exception as crash:  # noqa: BLE001 -- a crashing step fails itself, never the run
            outcome = Outcome(problems=(f"{type(crash).__name__}: {crash}",))
            with log.open("a") as out:
                out.write("".join(traceback.format_exception(crash)))
        cancelled = cancel is not None and cancel.cancelled and not outcome.ok
        if cancelled:
            outcome = Outcome(outcome.tally, Graph.CANCELLED)
        seconds = round(time.monotonic() - started, 1)
        return self.record(name, seconds, str(log), outcome, cancelled=cancelled)

    def record(
        self,
        name: str,
        seconds: float,
        log: str | None,
        outcome: Outcome,
        *,
        cancelled: bool = False,
    ) -> Step:
        """Record a step once; a step left behind by a stopped run that ends later is not kept."""
        step = Step(
            name,
            outcome.ok,
            seconds,
            log,
            outcome.tally,
            outcome.problems,
            cancelled=cancelled,
        )
        with self.lock:
            if all(kept.name != name for kept in self.steps):
                self.steps.append(step)
                self.write()
        return step

    @property
    def cancelled(self) -> list[str]:
        return [step.name for step in self.steps if step.cancelled]

    @property
    def ok(self) -> bool:
        return all(step.ok for step in self.steps)

    def summary(self) -> str:
        lines = [f"{self.name}: {'ok' if self.ok else 'FAILED'}"]
        for step in self.steps:
            lines.append(step.line())
            lines.extend(f"     {problem}" for problem in self.clip(step.problems, 5))
            if step.tally is not None:
                lines.extend(f"     - {failure}" for failure in self.clip(step.tally.failures, 20))
        return "\n".join(lines) + "\n"

    def table(self) -> Table:
        """Return the run as a table: each step's state, time, tests and first problem."""
        verdict = ("passed", "ok") if self.ok else ("failed", "fail")
        return Table(
            Board.COLUMNS,
            tuple(step.cells() for step in self.steps),
            title=f"{self.name}: {verdict[0]}",
            caption=self.caption(),
            right=Board.RIGHT,
        )

    def caption(self) -> str:
        counts = dict.fromkeys(Step.MARKS, 0)
        for step in self.steps:
            counts[step.state] += 1
        tally = [step.tally for step in self.steps if step.tally is not None]
        tests = sum(t.executed for t in tally)
        parts = [f"{count} {state}" for state, count in counts.items() if count]
        return " · ".join([*parts, f"{tests} tests"] if tally else parts)

    @staticmethod
    def clip(items: Iterable[str], limit: int) -> list[str]:
        listed = list(items)
        return listed[:limit] + ([f"... {len(listed) - limit} more"] if len(listed) > limit else [])

    def write(self) -> None:
        document = {
            "name": self.name,
            "ok": self.ok,
            "steps": [asdict(step) for step in self.steps],
        }
        (self.directory / "report.json").write_text(json.dumps(document, indent=2) + "\n")
        (self.directory / "summary.txt").write_text(self.summary())
