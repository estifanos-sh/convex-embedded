import json
import sys
import time
from collections.abc import Callable, Iterable, Mapping
from dataclasses import asdict, dataclass, field
from typing import TYPE_CHECKING

from tool.core.error import ToolError
from tool.core.outcome import Outcome
from tool.core.shell import Shell

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.tally import Tally

type Body = Callable[[Shell], Outcome | None]


@dataclass(frozen=True, slots=True)
class Step:
    name: str
    ok: bool
    seconds: float
    log: str | None
    tally: Tally | None
    problems: tuple[str, ...]

    def line(self) -> str:
        status = "ok  " if self.ok else "FAIL"
        tests = ""
        if self.tally is not None:
            tests = f"  {self.tally.executed} run, {self.tally.failed} failed, {self.tally.skipped} skipped"
        return f"{status} {self.name:<12} {self.seconds:7.1f}s{tests}"


@dataclass
class Report:
    """One validation run: every step, written as `report.json` and `summary.txt`."""

    name: str
    directory: Path
    steps: list[Step] = field(default_factory=list)

    @classmethod
    def open(cls, name: str, directory: Path) -> Report:
        directory.mkdir(parents=True, exist_ok=True)
        return cls(name, directory)

    def run(self, bodies: Mapping[str, Body], shell: Shell) -> None:
        """Run each body as a step, its output logged to the step's own file."""
        for name, body in bodies.items():
            print(f"== {name} {time.strftime('%H:%M:%S')}", file=sys.stderr, flush=True)
            done = self.step(name, lambda log, body=body: body(shell.logged(log)))
            print(done.line(), file=sys.stderr, flush=True)

    def step(self, name: str, body: Callable[[Path], Outcome | None]) -> Step:
        log = self.directory / f"{name}.txt"
        log.write_text("")
        started = time.monotonic()
        try:
            outcome = body(log) or Outcome()
        except ToolError as failure:
            outcome = Outcome(problems=(str(failure),))
        step = Step(
            name,
            outcome.ok,
            round(time.monotonic() - started, 1),
            str(log),
            outcome.tally,
            outcome.problems,
        )
        self.steps.append(step)
        self.write()
        return step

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
