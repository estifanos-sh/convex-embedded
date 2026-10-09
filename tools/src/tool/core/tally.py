from dataclasses import dataclass
import json
from pathlib import Path
from typing import Any


@dataclass(frozen=True, slots=True)
class Tally:
    """What a test run executed, from its machine-readable report."""

    executed: int = 0
    failed: int = 0
    skipped: int = 0
    failures: tuple[str, ...] = ()
    # Runs whose runner exited failing although no test did: a file vitest could not start, or an
    # unhandled error, leaves its tests out of the report instead of failing them.
    errors: int = 0

    def __add__(self, other: Tally) -> Tally:
        return Tally(
            self.executed + other.executed,
            self.failed + other.failed,
            self.skipped + other.skipped,
            self.failures + other.failures,
            self.errors + other.errors,
        )

    @classmethod
    def open(cls, report: Path) -> Tally | None:
        """Read a vitest `--reporter=json` report; `None` when the run wrote none."""
        try:
            return cls.vitest(json.loads(report.read_text()))
        except OSError, ValueError:
            return None

    @classmethod
    def vitest(cls, report: dict[str, Any]) -> Tally:
        failed = report.get("numFailedTests", 0)
        failures = tuple(
            f"{Path(suite.get('name', '')).name} > {test.get('fullName', test.get('title', ''))}"
            for suite in report.get("testResults", [])
            for test in suite.get("assertionResults", [])
            if test.get("status") == "failed"
        )
        return cls(
            executed=report.get("numPassedTests", 0) + failed,
            failed=failed,
            skipped=report.get("numPendingTests", 0) + report.get("numTodoTests", 0),
            failures=failures,
        )
