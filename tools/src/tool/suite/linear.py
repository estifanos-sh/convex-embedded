from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, Any, ClassVar

from tool.core.table import Table

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.table import Cell


@dataclass(frozen=True, slots=True)
class Linear:
    """One browser's Linear bench report: each subject's time per workload, scale and phase."""

    # A floor measures the storage beneath every subject, so it is shown but never wins.
    FLOORS: ClassVar[frozenset[str]] = frozenset({"opfs-floor"})
    # A row measuring stored bytes, not milliseconds.
    BYTES: ClassVar[str] = "stored-bytes"

    browser: str
    rows: tuple[dict[str, Any], ...]
    seed: int = 0
    quiet: dict[str, Any] | None = None

    @classmethod
    def open(cls, path: Path) -> Linear | None:
        """Read a report the bench wrote, or `None` when it wrote none or another shape."""
        try:
            return cls.decode(json.loads(path.read_text()))
        except OSError, ValueError:
            return None

    @classmethod
    def decode(cls, loaded: object) -> Linear | None:
        """Return the report `loaded` holds, or `None` for any other shape."""
        if not isinstance(loaded, dict):
            return None
        try:
            rows = tuple(loaded["rows"])
            for row in rows:
                int(row["scale"]), str(row["subject"]), str(row["workload"]), str(row["phase"])
                float(row["ms"])
            quiet = loaded.get("quiet")
            return cls(
                str(loaded["browser"]),
                rows,
                int(loaded.get("seed", 0)),
                quiet if isinstance(quiet, dict) else None,
            )
        except KeyError, TypeError, ValueError:
            return None

    @property
    def subjects(self) -> list[str]:
        return list(dict.fromkeys(row["subject"] for row in self.rows))

    def table(self) -> Table:
        """Return a row per workload and a column per subject, the fastest contender marked."""
        subjects = self.subjects
        cells: dict[tuple[int, str, str], dict[str, float]] = {}
        for row in self.rows:
            key = (int(row["scale"]), str(row["workload"]), str(row["phase"]))
            cells.setdefault(key, {})[row["subject"]] = float(row["ms"])
        rows = tuple(
            (
                (f"{scale:,}", "dim"),
                (workload, "label"),
                (phase, "dim"),
                *self.compared(workload, measured, subjects),
            )
            for (scale, workload, phase), measured in cells.items()
        )
        return Table(
            ("scale", "workload", "phase", *subjects),
            rows,
            title=f"Linear bench, {self.browser} (ms; stored bytes in MiB; * fastest, floor aside)",
            right=frozenset({0, *range(3, 3 + len(subjects))}),
        )

    def compared(
        self,
        workload: str,
        measured: dict[str, float],
        subjects: list[str],
    ) -> tuple[Cell, ...]:
        contenders = {name: value for name, value in measured.items() if name not in self.FLOORS}
        best = min(contenders.values()) if len(contenders) > 1 else None
        cells: list[Cell] = []
        for subject in subjects:
            value = measured.get(subject)
            if value is None:
                cells.append(("-  ", "dim"))
                continue
            text = f"{value / 1024 / 1024:.1f}" if workload == self.BYTES else f"{value:,.1f}"
            # The mark reads without color too; every other cell pads for it, so digits align.
            if value == best and subject not in self.FLOORS:
                cells.append((f"{text} *", "best"))
            else:
                cells.append((f"{text}  ", "dim" if subject in self.FLOORS else ""))
        return tuple(cells)
