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

    @classmethod
    def open(cls, written: list[Path], functions: Functions) -> Checks:
        """Read the check reports among `written`; a check that wrote none is skipped."""
        rows: list[tuple[str, dict[str, Any]]] = []
        for path in written:
            try:
                report = json.loads(path.read_text())
            except OSError, ValueError:
                continue
            if isinstance(report, dict) and isinstance(report.get("check"), dict):
                row = report["rows"][0]
                rows.append((f"{row['scale']} {row['workload']}", report))
        return cls(tuple(rows), functions)

    @property
    def failures(self) -> list[str]:
        """Return each red check's first failures."""
        return [
            f"{name}: {', '.join(report['check']['failures'][:3])}"
            for name, report in self.rows
            if not report["check"]["pass"]
        ]

    def cost(self, name: str, keystrokes: float) -> tuple[float, float]:
        """Return the calls, and the documents they read and wrote, per keystroke over `name`."""
        window = next((window for window in self.functions.windows if window[0] == name), None)
        if window is None or not keystrokes:
            return 0.0, 0.0
        calls = documents = 0.0
        for function, stat in self.functions.functions(window[1], window[2]).items():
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
            idle = sum(1 for device in check["devices"] if not device["idle"])
            parted = sum(1 for device in check["devices"] if not device["valuesMatch"])
            rows.append(
                (
                    (name, "label"),
                    ("pass", "green") if check["pass"] else ("red", "red"),
                    (self.ms(visible.get("p50")), ""),
                    (self.ms(visible.get("p99")), "dim"),
                    (f"{calls:.1f}", ""),
                    (f"{documents:.1f}", ""),
                    (f"{happened['heads']}/{check['intended']['heads']}", ""),
                    (f"{happened['rejected']}/{check['intended']['rejected']}", ""),
                    (f"{cascade['count']} ({cascade['fraction']:.1%})", ""),
                    (str(check["lost"]), ""),
                    (str(parted), ""),
                    (str(idle), ""),
                ),
            )
        return Table(
            (
                "check",
                "verdict",
                "visible p50",
                "p99",
                "calls/key",
                "docs/key",
                "heads",
                "rejected",
                "cascade",
                "lost",
                "parted",
                "busy",
            ),
            tuple(rows),
            title=(
                "Product checks (heads and rejected: happened/intended; cascade: unintended Heads"
                " and rejections, and their share of records; parted and busy: devices)"
            ),
            right=frozenset(range(2, 12)),
        )

    @staticmethod
    def ms(value: object) -> str:
        return f"{value:,.0f}" if isinstance(value, int | float) else "-"
