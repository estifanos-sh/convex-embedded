from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, Any, ClassVar

from tool.core.table import Table

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.table import Cell


@dataclass(frozen=True, slots=True)
class Linear:
    """One browser's Linear bench report: each subject's time per workload, scale and phase.

    A row may carry `memory`: the store module's linear memory (`wasmBytes`, its high-water), the
    page's as Chromium measures it (`jsBytes`), and the counted heap of a module built with
    `tool build wasm --heap` (`heap`: allocated, blocks, live and peak bytes). A Node race
    (`browser` `node`) carries the process's instead (`process`: rss, external, arrayBuffers and
    maxRss bytes). Memory is reported, never gated.
    """

    # A floor measures the storage beneath every subject, so it is shown but never wins.
    FLOORS: ClassVar[frozenset[str]] = frozenset({"opfs-floor"})
    # A row measuring stored bytes, not milliseconds.
    BYTES: ClassVar[str] = "stored-bytes"
    MIB: ClassVar[int] = 1024 * 1024

    browser: str
    rows: tuple[dict[str, Any], ...]
    seed: int = 0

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
            return cls(str(loaded["browser"]), rows, int(loaded.get("seed", 0)))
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

    def memory(self) -> Table | None:
        """Return each subject's peak MiB per workload, or `None` when no row read its memory.

        A cell is the store module's linear memory, then its counted heap's peak where the module
        counts one.
        """
        subjects = self.subjects
        cells: dict[tuple[int, str, str], dict[str, str]] = {}
        for row in self.rows:
            text = self.peak(row.get("memory"))
            if text is not None:
                key = (int(row["scale"]), str(row["workload"]), str(row["phase"]))
                cells.setdefault(key, {})[row["subject"]] = text
        if not cells:
            return None
        rows = tuple(
            (
                (f"{scale:,}", "dim"),
                (workload, "label"),
                (phase, "dim"),
                *(
                    (measured.get(subject, "-"), "" if subject in measured else "dim")
                    for subject in subjects
                ),
            )
            for (scale, workload, phase), measured in cells.items()
        )
        return Table(
            ("scale", "workload", "phase", *subjects),
            rows,
            title=f"Linear bench memory, {self.browser} ({self.measured})",
            right=frozenset({0, *range(3, 3 + len(subjects))}),
        )

    @property
    def measured(self) -> str:
        """Return what a memory cell holds, as its table's title names it."""
        if self.browser == "node":
            return "MiB: rss / external / arrayBuffers / maxRSS"
        return "peak MiB: WASM linear memory / heap peak"

    @classmethod
    def peak(cls, memory: object) -> str | None:
        """Return a row's memory in MiB as a cell's text, or `None` when it read none."""
        if not isinstance(memory, dict):
            return None
        process = memory.get("process")
        if isinstance(process, dict):
            fields = ("rss", "external", "arrayBuffers", "maxRss")
            return " / ".join(f"{float(process.get(name, 0)) / cls.MIB:.1f}" for name in fields)
        if not isinstance(memory.get("wasmBytes"), int | float):
            return None
        text = f"{memory['wasmBytes'] / cls.MIB:.1f}"
        heap = memory.get("heap")
        if isinstance(heap, dict) and isinstance(heap.get("peak"), int | float):
            text += f" / {heap['peak'] / cls.MIB:.1f}"
        return text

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
