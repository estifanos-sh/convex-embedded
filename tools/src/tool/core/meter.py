import re
from typing import ClassVar, Literal

from tool.core.tally import Tally

type Runner = Literal["vitest", "nextest"]


class Meter:
    """A test run's progress, counted from the lines its runner writes as it goes.

    vitest's default reporter writes a line per finished file (`✓ |unit| tests/a.ts (6 tests)`);
    nextest one per finished test (`PASS [ 0.01s] ( 12/783) crate::binary name`).
    """

    FILE: ClassVar[re.Pattern[str]] = re.compile(
        r"^\s*[\u2713\u276f\u00d7\u2193]\s+(?:\|[^|]*\|\s+)?\S+\s+"
        r"\((\d+) tests?(?: \| (\d+) failed)?",
    )
    TEST: ClassVar[re.Pattern[str]] = re.compile(
        r"^\s*(PASS|FAIL|FLAKY|LEAK|TIMEOUT|SIG\w+|ABORT)\s+\[[^\]]*\]\s+\(\s*(\d+)/(\d+)\)"
        r"\s*(.*)$",
    )
    # nextest's closing line: `Summary [  12.3s] 783 tests run: 783 passed, 4 skipped`.
    SUMMARY: ClassVar[re.Pattern[str]] = re.compile(
        r"^\s*Summary \[[^\]]*\]\s+(\d+) tests? run:.*?(?:(\d+) skipped)?\s*$",
    )

    def __init__(self, runner: Runner) -> None:
        self.runner = runner
        self.files = 0
        self.tests = 0
        self.total = 0
        self.failed = 0
        self.skipped = 0
        self.failures: list[str] = []

    def feed(self, line: str) -> None:
        if self.runner == "vitest":
            if found := self.FILE.match(line):
                self.files += 1
                self.tests += int(found.group(1))
                self.failed += int(found.group(2) or 0)
            return
        if found := self.TEST.match(line):
            done, total = int(found.group(2)), int(found.group(3))
            # nextest repeats each failure in its closing summary, at a count already reached.
            if done > self.tests:
                self.tests, self.total = done, total
                if found.group(1) not in {"PASS", "FLAKY"}:
                    self.failed += 1
                    self.failures.append(" ".join(found.group(4).split()))
        elif found := self.SUMMARY.match(line):
            self.skipped = int(found.group(2) or 0)

    @property
    def tally(self) -> Tally:
        """What the run executed, as far as its lines tell."""
        return Tally(self.tests, self.failed, self.skipped, tuple(self.failures))

    @property
    def text(self) -> str:
        if self.runner == "vitest":
            files = f"{self.files} file{'s' if self.files != 1 else ''}"
            done = f"{files} · {self.tests} tests" if self.files else ""
        else:
            done = f"{self.tests}/{self.total} tests" if self.total else ""
        return done + (f" · {self.failed} failed" if self.failed and done else "")
