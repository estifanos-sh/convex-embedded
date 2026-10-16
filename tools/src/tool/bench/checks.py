from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, Any

from tool.core.table import Table

if TYPE_CHECKING:
    from pathlib import Path

    from tool.bench.functions import Functions


@dataclass(frozen=True, slots=True)
class Checks:
    """The product checks' verdicts (`bench/checks.ts`), with what each cost the deployment.

    Each check's report carries its verdict and the counts it rests on; beside them, the calls the
    devices made and the documents those calls read and wrote over its timed part, per keystroke,
    from the backend's completions. A component call is counted inside the call that made it.
    """

    # (window, report) for every report that carries a check.
    rows: tuple[tuple[str, dict[str, Any]], ...]
    functions: Functions
    # The checks whose process failed, by window: each is red whatever its report says.
    red: frozenset[str]
    # The red checks that wrote no report.
    silent: tuple[str, ...]

    @classmethod
    def open(cls, written: list[Path], functions: Functions, red: list[str]) -> Checks:
        """Read the check reports among `written`; a red check that wrote none is kept as such."""
        rows: list[tuple[str, dict[str, Any]]] = []
        named: set[str] = set()
        for path in written:
            try:
                report = json.loads(path.read_text())
            except OSError, ValueError:
                continue
            if isinstance(report, dict) and isinstance(report.get("check"), dict):
                row = report["rows"][0]
                name = f"{row['scale']} {row['workload']}"
                named.add(name)
                rows.append((name, report))
        silent = tuple(name for name in red if name not in named)
        return cls(tuple(rows), functions, frozenset(red), silent)

    def passed(self, name: str, report: dict[str, Any]) -> bool:
        return bool(report["check"]["pass"]) and name not in self.red

    @property
    def failures(self) -> list[str]:
        """Return each red check's first failures."""
        return [
            f"{name}: {', '.join(report['check']['failures'][:3]) or 'its process failed'}"
            for name, report in self.rows
            if not self.passed(name, report)
        ] + [f"{name}: it wrote no report" for name in self.silent]

    def window(self, name: str) -> tuple[float, float] | None:
        return next(
            ((first, last) for each, first, last in self.functions.windows if each == name),
            None,
        )

    def health(self, name: str) -> tuple[str, str]:
        """Return the conflicts over `name` and those failed for good, and the nearest limit."""
        window = self.window(name)
        if window is None:
            return "-", "-"
        pairs = self.functions.conflicts(*window)
        conflicts = sum(pair["count"] for pair in pairs)
        failed = sum(pair["failed"] for pair in pairs)
        limits = self.functions.limits(*window)
        nearest = max((row["peak"] / row["of"] for row in limits), default=0.0)
        return f"{conflicts}/{failed}", f"{nearest:.0%}" if limits else "-"

    def cost(self, name: str, keystrokes: float) -> tuple[float, float]:
        """Return the calls, and the documents they read and wrote, per keystroke over `name`."""
        window = self.window(name)
        if window is None or not keystrokes:
            return 0.0, 0.0
        calls = documents = 0.0
        for function, stat in self.functions.functions(*window).items():
            if "/" in function:
                continue
            calls += stat["count"]
            documents += stat["count"] * (
                stat["databaseReadDocuments"] + stat["databaseWriteDocuments"]
            )
        return calls / keystrokes, documents / keystrokes

    def table(self) -> Table:
        """Return a row per check: its verdict, delivery, outcomes, cascade and cost a keystroke."""
        rows = []
        for name, report in self.rows:
            check = report["check"]
            happened = check["happened"]
            cascade = check["cascade"]
            visible = report.get("visible") or {}
            calls, documents = self.cost(name, float(report["rows"][0]["ops"]))
            conflicts, nearest = self.health(name)
            idle = sum(1 for device in check["devices"] if not device["idle"])
            parted = sum(1 for device in check["devices"] if not device["valuesMatch"])
            rows.append(
                (
                    (name, "label"),
                    ("pass", "green") if self.passed(name, report) else ("red", "red"),
                    (self.ms(visible.get("p50")), ""),
                    (self.ms(visible.get("p99")), "dim"),
                    (f"{calls:.1f}", ""),
                    (f"{documents:.1f}", ""),
                    (conflicts, "red" if not conflicts.endswith("/0") and conflicts != "-" else ""),
                    (nearest, ""),
                    (f"{happened['heads']}/{check['intended']['heads']}", ""),
                    (f"{happened['rejected']}/{check['intended']['rejected']}", ""),
                    (f"{cascade['count']} ({cascade['fraction']:.1%})", ""),
                    (str(check["lost"]), ""),
                    (str(parted), ""),
                    (str(idle), ""),
                ),
            )
        rows.extend(
            ((name, "label"), ("red", "red"), *(("-", "dim"),) * 12) for name in self.silent
        )
        return Table(
            (
                "check",
                "verdict",
                "visible p50",
                "p99",
                "calls/key",
                "docs/key",
                "occ",
                "limit",
                "heads",
                "rejected",
                "cascade",
                "lost",
                "parted",
                "busy",
            ),
            tuple(rows),
            title=(
                "Product checks (occ: write conflicts/mutations failed after their retries; limit:"
                " the nearest a transaction came to one; heads and rejected: happened/intended;"
                " cascade: unintended Heads and rejections, and their share of records; parted and"
                " busy: devices)"
            ),
            right=frozenset(range(2, 14)),
        )

    @staticmethod
    def ms(value: object) -> str:
        return f"{value:,.0f}" if isinstance(value, int | float) else "-"
