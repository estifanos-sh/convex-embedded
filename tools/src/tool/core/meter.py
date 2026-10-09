import re
from typing import ClassVar


class Meter:
    """A vitest run's progress, counted from the lines its default reporter writes as it goes.

    It writes a line per finished file (`✓ |linear-chromium| bench/race.ts (1 test)`).
    """

    FILE: ClassVar[re.Pattern[str]] = re.compile(
        r"^\s*[\u2713\u276f\u00d7\u2193]\s+(?:\|[^|]*\|\s+)?\S+\s+"
        r"\((\d+) tests?(?: \| (\d+) failed)?",
    )

    def __init__(self) -> None:
        self.files = 0
        self.tests = 0
        self.failed = 0

    def feed(self, line: str) -> None:
        if found := self.FILE.match(line):
            self.files += 1
            self.tests += int(found.group(1))
            self.failed += int(found.group(2) or 0)

    @property
    def text(self) -> str:
        files = f"{self.files} file{'s' if self.files != 1 else ''}"
        done = f"{files} · {self.tests} tests" if self.files else ""
        return done + (f" · {self.failed} failed" if self.failed and done else "")
