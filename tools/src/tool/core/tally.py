from dataclasses import dataclass
import json
from pathlib import Path
from typing import TYPE_CHECKING, Any
from xml.etree.ElementTree import ParseError

from defusedxml import ElementTree

from tool.core.table import Table

if TYPE_CHECKING:
    from xml.etree.ElementTree import Element

    from tool.core.table import Cell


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

    @staticmethod
    def table(tallies: list[tuple[str, Tally | None]]) -> Table:
        """Each lane's counts, and their total: what `tool test` answers."""
        rows = []
        total = Tally()
        for name, tally in tallies:
            if tally is None:
                rows.append(((name, "fail"), ("no report", "fail"), ("", ""), ("", "")))
                continue
            total += tally
            rows.append(tally.row(name))
        if len(rows) > 1:
            rows.append(total.row("total"))
        return Table(
            ("lane", "tests", "failed", "skipped"),
            tuple(rows),
            right=frozenset({1, 2, 3}),
        )

    def row(self, name: str) -> tuple[Cell, ...]:
        bad = self.failed or self.errors
        return (
            (name, "fail" if bad else "label"),
            (f"{self.executed:,}", ""),
            (str(self.failed), "fail" if self.failed else "dim"),
            (str(self.skipped), "warn" if self.skipped else "dim"),
        )

    @classmethod
    def open(cls, report: Path) -> Tally | None:
        """Read a vitest `--reporter=json` or nextest JUnit report.

        Return `None` when the run wrote none.
        """
        try:
            match report.suffix:
                case ".json":
                    return cls.vitest(json.loads(report.read_text()))
                case _:
                    return cls.junit(ElementTree.parse(report).getroot())
        except OSError, ValueError, ParseError:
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

    @classmethod
    def junit(cls, root: Element) -> Tally:
        executed = skipped = 0
        failures: list[str] = []
        for case in root.iter("testcase"):
            if case.find("skipped") is not None:
                skipped += 1
                continue
            executed += 1
            if case.find("failure") is not None or case.find("error") is not None:
                failures.append(f"{case.get('classname', '')} {case.get('name', '')}".strip())
        return cls(executed, len(failures), skipped, tuple(failures))
