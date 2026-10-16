from dataclasses import dataclass
import json
import re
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
    the workload's process wrote, by table (`Revisions`), and the backend's health as Convex's
    insights report it for a cloud deployment, which reads no local one: write conflicts and the
    transaction limits functions came near. Reported, never gated.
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

    # The backend's warning once a transaction passes a share of a limit, and its refusal past one,
    # each naming what it counts, as `convex logs` shows them.
    NEAR: ClassVar[re.Pattern[str]] = re.compile(
        r"Many (.+?) in a single function execution \(actual: (\d+), limit: (\d+)\)",
    )
    CROSSED: ClassVar[re.Pattern[str]] = re.compile(
        r"Too many (.+?) in a single function execution \(limit: (\d+)\)",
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
            name: {
                "functions": self.functions(first, last),
                "revisions": self.revisions.get(name),
                "conflicts": self.conflicts(first, last),
                "limits": self.limits(first, last),
            }
            for name, first, last in self.windows
        }

    def within(self, first: float, last: float) -> list[dict[str, Any]]:
        return [
            event
            for event in self.events
            if isinstance(stamp := event.get("timestamp"), int | float) and first <= stamp <= last
        ]

    def functions(self, first: float, last: float) -> dict[str, dict[str, float]]:
        """Return each function that completed between `first` and `last`: count, time, usage."""
        grouped: dict[str, list[dict[str, Any]]] = {}
        for event in self.within(first, last):
            grouped.setdefault(self.name(event), []).append(event)
        stats = {name: self.stats(found) for name, found in grouped.items()}
        return dict(sorted(stats.items(), key=lambda item: -item[1]["totalMs"]))

    def conflicts(self, first: float, last: float) -> list[dict[str, Any]]:
        """Return each pair of functions that conflicted between `first` and `last`, most first.

        An attempt that lost an optimistic concurrency race carries `occInfo`, the log stream's
        `occ_info` (https://docs.convex.dev/production/integrations/log-streams): `writeSource`,
        the function whose write changed what this one read, the table it wrote
        (`componentPath`, `tableName`), and `retryCount`, the attempts that failed before this
        one. An attempt Convex will not retry (`willRetry` false) failed the mutation for good.
        """
        pairs: dict[tuple[str, str, str], dict[str, Any]] = {}
        for event in self.within(first, last):
            occ = event.get("occInfo")
            if not isinstance(occ, dict):
                continue
            table = "/".join(
                str(part) for part in (occ.get("componentPath"), occ.get("tableName")) if part
            )
            key = (str(occ.get("writeSource")), self.name(event), table or "-")
            pair = pairs.setdefault(
                key,
                {
                    "writer": key[0],
                    "reader": key[1],
                    "table": key[2],
                    "count": 0,
                    "failed": 0,
                    "attempts": 0,
                },
            )
            pair["count"] += 1
            pair["failed"] += not event.get("willRetry")
            pair["attempts"] = max(pair["attempts"], int(occ.get("retryCount") or 0) + 1)
        return sorted(pairs.values(), key=lambda pair: -pair["count"])

    def limits(self, first: float, last: float) -> list[dict[str, Any]]:
        """Return each limit a function came near or crossed between `first` and `last`."""
        found: dict[tuple[str, str], dict[str, Any]] = {}
        for event in self.within(first, last):
            for kind, (actual, limit, at) in self.peaks(event).items():
                key = (self.name(event), kind)
                row = found.setdefault(
                    key,
                    {"function": key[0], "limit": kind, "runs": 0, "crossed": 0, "peak": 0},
                )
                row["runs"] += 1
                row["crossed"] += actual >= limit
                if actual / limit > row["peak"] / row.get("of", 1):
                    row.update(peak=actual, of=limit, at=at)
        return sorted(found.values(), key=lambda row: -row["peak"] / row["of"])

    @classmethod
    def peaks(cls, event: dict[str, Any]) -> dict[str, tuple[int, int, str]]:
        """Return the nearest one execution came to each limit: actual, limit, and the call.

        A top-level execution logs the warnings for its whole transaction, its nested calls' reads
        and writes included, each naming the call it was in (`udfPath`); a refusal is the limit
        reached.
        """
        peaks: dict[str, tuple[int, int, str]] = {}
        lines = [line for line in event.get("logLines") or [] if isinstance(line, dict)]
        for line in lines:
            for message in line.get("messages") or []:
                near = cls.NEAR.search(str(message))
                if near and int(near[2]) > peaks.get(near[1], (-1, 0, ""))[0]:
                    peaks[near[1]] = (int(near[2]), int(near[3]), str(line.get("udfPath") or ""))
        if crossed := cls.CROSSED.search(str(event.get("error") or "")):
            peaks[crossed[1]] = (int(crossed[2]), int(crossed[2]), "")
        return peaks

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

    def health(self) -> tuple[Table, Table]:
        """Return the write conflicts and the limits approached over each timed part."""
        conflicts: list[tuple[tuple[str, str], ...]] = []
        limits: list[tuple[tuple[str, str], ...]] = []
        for name, first, last in self.windows:
            conflicts.extend(
                (
                    (name, "label"),
                    (pair["reader"], ""),
                    (pair["writer"], ""),
                    (pair["table"], "dim"),
                    (str(pair["count"]), ""),
                    (str(pair["attempts"]), "dim"),
                    (str(pair["failed"]), "red" if pair["failed"] else ""),
                )
                for pair in self.conflicts(first, last)
            )
            limits.extend(
                (
                    (name, "label"),
                    (row["function"], ""),
                    (row["limit"], ""),
                    (str(row["runs"]), ""),
                    (str(row["crossed"]), "red" if row["crossed"] else ""),
                    (f"{row['peak']:,}/{row['of']:,} ({row['peak'] / row['of']:.0%})", ""),
                    (row["at"], "dim"),
                )
                for row in self.limits(first, last)
            )
        return (
            Table(
                ("workload", "function", "conflicted with", "table", "count", "attempt", "failed"),
                tuple(conflicts),
                title=(
                    "Write conflicts over each timed part (attempt: the most a retry reached;"
                    " failed: mutations that failed after their retries)"
                ),
                right=frozenset(range(4, 7)),
            ),
            Table(
                ("workload", "function", "limit", "runs near", "crossed", "peak", "at"),
                tuple(limits),
                title="Transaction limits approached over each timed part (runs near: warned)",
                right=frozenset(range(3, 6)),
            ),
        )
