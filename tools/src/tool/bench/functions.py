from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, Any, ClassVar

from tool.core.table import Table

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Functions:
    """What the backend ran during each workload's timed part, by function.

    Read from `convex logs --jsonl --success`: one completion per execution, a nested component
    call among them, each with its execution time (`executionTime`, and `userExecutionTime`, its
    own JavaScript) and what it read and wrote (`usageStats`). Beside them, the document revisions
    the workload's process wrote, by table (`Revisions`). Reported, never gated.
    """

    # How long the log stream is given to deliver the last executions once a race ends.
    SETTLE: ClassVar[float] = 2.0
    # The usage counts a function's row reports, each a mean per execution.
    USAGE: ClassVar[tuple[str, ...]] = (
        "databaseReadDocuments",
        "databaseReadBytes",
        "databaseWriteDocuments",
        "databaseWriteBytes",
    )

    events: tuple[dict[str, Any], ...]
    windows: tuple[tuple[str, float, float], ...]
    revisions: dict[str, dict[str, int]]

    @classmethod
    def open(
        cls,
        path: Path,
        windows: list[tuple[str, float, float]],
        revisions: dict[str, dict[str, int]],
    ) -> Functions:
        """Read the completions the log stream wrote to `path`; any other line is the CLI's."""
        events: list[dict[str, Any]] = []
        for line in path.read_text().splitlines() if path.exists() else []:
            try:
                event = json.loads(line)
            except ValueError:
                continue
            if isinstance(event, dict) and event.get("kind") == "Completion":
                events.append(event)
        return cls(tuple(events), tuple(windows), revisions)

    def report(self) -> dict[str, Any]:
        """Return each workload's functions and revisions, written beside the report."""
        return {
            name: {"functions": self.functions(first, last), "revisions": self.revisions.get(name)}
            for name, first, last in self.windows
        }

    def functions(self, first: float, last: float) -> dict[str, dict[str, float]]:
        """Return each function that completed between `first` and `last`: count, time, usage."""
        grouped: dict[str, list[dict[str, Any]]] = {}
        for event in self.events:
            stamp = event.get("timestamp")
            if isinstance(stamp, int | float) and first <= stamp <= last:
                grouped.setdefault(self.name(event), []).append(event)
        stats = {name: self.stats(found) for name, found in grouped.items()}
        return dict(sorted(stats.items(), key=lambda item: -item[1]["totalMs"]))

    @staticmethod
    def name(event: dict[str, Any]) -> str:
        """Return a function's name: its component's path, when it runs in one, and identifier."""
        component = event.get("componentPath")
        identifier = str(event.get("identifier"))
        return f"{component}/{identifier}" if component else identifier

    @classmethod
    def stats(cls, events: list[dict[str, Any]]) -> dict[str, float]:
        def milliseconds(key: str) -> list[float]:
            return sorted(
                float(event[key]) * 1000
                for event in events
                if isinstance(event.get(key), int | float)
            )

        def median(values: list[float]) -> float:
            return values[len(values) // 2] if values else 0.0

        times = milliseconds("executionTime")
        usage = [event.get("usageStats") or {} for event in events]
        return {
            "count": len(events),
            # Attempts that lost an optimistic concurrency race; `willRetry` is false on the one
            # that exhausted Convex's retries and closed the client's socket.
            "occ": sum(1 for event in events if event.get("occInfo")),
            "occExhausted": sum(
                1 for event in events if event.get("occInfo") and not event.get("willRetry")
            ),
            "totalMs": round(sum(times), 1),
            "p50Ms": round(median(times), 1),
            "p90Ms": round(times[int(len(times) * 0.9)] if times else 0.0, 1),
            "userP50Ms": round(median(milliseconds("userExecutionTime")), 1),
            **{
                key: round(sum(float(each.get(key, 0)) for each in usage) / len(events), 1)
                for key in cls.USAGE
            },
        }

    def table(self) -> Table:
        """Return a row per workload and function: runs, time and what each read and wrote."""
        rows: list[tuple[tuple[str, str], ...]] = []
        for name, first, last in self.windows:
            for function, stat in self.functions(first, last).items():
                rows.append(
                    (
                        (name, "label"),
                        (function, ""),
                        (f"{stat['count']:.0f}", ""),
                        (f"{stat['totalMs']:,.0f}", ""),
                        (f"{stat['p50Ms']:.1f}", ""),
                        (f"{stat['userP50Ms']:.1f}", "dim"),
                        (f"{stat['databaseReadDocuments']:.0f}", "dim"),
                        (f"{stat['databaseWriteDocuments']:.0f}", "dim"),
                    ),
                )
        return Table(
            ("workload", "function", "runs", "total ms", "p50 ms", "own p50", "reads", "writes"),
            tuple(rows),
            title="Backend executions over each timed part (reads and writes: documents per run)",
            right=frozenset(range(2, 8)),
        )
