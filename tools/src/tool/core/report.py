import json
import time
from collections.abc import Callable, Iterable
from dataclasses import asdict, dataclass, field
from pathlib import Path
from xml.etree import ElementTree

from tool.core.shell import Failure


@dataclass(frozen=True)
class Tally:
    """What a test run executed, from its machine-readable report."""

    executed: int = 0
    failed: int = 0
    skipped: int = 0
    failures: tuple[str, ...] = ()

    def __add__(self, other: Tally) -> Tally:
        return Tally(
            self.executed + other.executed,
            self.failed + other.failed,
            self.skipped + other.skipped,
            self.failures + other.failures,
        )

    @staticmethod
    def vitest(path: Path) -> Tally | None:
        """A vitest `--reporter=json` report, or `None` when the run wrote none."""
        try:
            report = json.loads(path.read_text())
        except OSError, ValueError:
            return None
        failed = report.get("numFailedTests", 0)
        failures = tuple(
            f"{Path(suite.get('name', '')).name} > {test.get('fullName', test.get('title', ''))}"
            for suite in report.get("testResults", [])
            for test in suite.get("assertionResults", [])
            if test.get("status") == "failed"
        )
        return Tally(
            executed=report.get("numPassedTests", 0) + failed,
            failed=failed,
            skipped=report.get("numPendingTests", 0) + report.get("numTodoTests", 0),
            failures=failures,
        )

    @staticmethod
    def junit(path: Path) -> Tally | None:
        """A nextest JUnit report, or `None` when the run wrote none."""
        try:
            root = ElementTree.parse(path).getroot()
        except OSError, ElementTree.ParseError:
            return None
        executed = skipped = 0
        failures: list[str] = []
        for case in root.iter("testcase"):
            if case.find("skipped") is not None:
                skipped += 1
                continue
            executed += 1
            if case.find("failure") is not None or case.find("error") is not None:
                failures.append(f"{case.get('classname', '')} {case.get('name', '')}".strip())
        return Tally(executed, len(failures), skipped, tuple(failures))


@dataclass(frozen=True)
class Outcome:
    """A step's result: the tests it ran, if it ran any, and why it failed, if it did."""

    tally: Tally | None = None
    problems: tuple[str, ...] = ()

    @property
    def ok(self) -> bool:
        return not self.problems

    def __add__(self, other: Outcome) -> Outcome:
        tallies = [tally for tally in (self.tally, other.tally) if tally is not None]
        tally = sum(tallies[1:], tallies[0]) if tallies else None
        return Outcome(tally, self.problems + other.problems)

    def raise_problems(self) -> None:
        if self.problems:
            raise Failure("\n".join(self.problems))


@dataclass(frozen=True)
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

    def step(self, name: str, body: Callable[[Path], Outcome | None]) -> Step:
        log = self.directory / f"{name}.txt"
        log.write_text("")
        started = time.monotonic()
        try:
            outcome = body(log) or Outcome()
        except Failure as failure:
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
            lines.extend(f"     {problem}" for problem in _clip(step.problems, 5))
            if step.tally is not None:
                lines.extend(f"     - {failure}" for failure in _clip(step.tally.failures, 20))
        return "\n".join(lines) + "\n"

    def write(self) -> None:
        document = {
            "name": self.name,
            "ok": self.ok,
            "steps": [asdict(step) for step in self.steps],
        }
        (self.directory / "report.json").write_text(json.dumps(document, indent=2) + "\n")
        (self.directory / "summary.txt").write_text(self.summary())


def _clip(items: Iterable[str], limit: int) -> list[str]:
    listed = list(items)
    return listed[:limit] + ([f"... {len(listed) - limit} more"] if len(listed) > limit else [])
