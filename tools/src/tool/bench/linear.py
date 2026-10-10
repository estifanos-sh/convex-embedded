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
    (`browser` `node`) carries the process's instead (`process`: its physical footprint and peak
    on macOS, `pss` and `uss` on Linux, V8's heapUsed and heapTotal, and rss, external,
    arrayBuffers and maxRss bytes). RSS counts every shared library page the process maps, so a
    Node cell leads with the footprint. Memory is reported, never gated.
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

    def refusals(self) -> list[str]:
        """Return each row that wrote past a bound on purpose, with the refusal it was answered."""
        return [
            f"{row['subject']} {row['workload']} at {int(row['scale']):,}: {row['refusal']}"
            for row in self.rows
            if isinstance(row.get("refusal"), str)
        ]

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
        if self.browser in {"ios", "android"}:
            return "MiB: the app's footprint (iOS) or resident set (Android), then its peak"
        if self.browser == "node":
            return (
                "MiB: physical footprint / its peak (Linux: PSS / USS), V8 heapUsed / heapTotal, "
                "the addon's heap peak, rss / maxRSS"
            )
        return "MiB: WASM linear memory, the module's heap peak, the page's JS (Chromium)"

    @classmethod
    def peak(cls, memory: object) -> str | None:
        """Return a row's memory in MiB as a cell's text, or `None` when it read none.

        A mobile row is the app's memory and its peak; a Node row its process's footprint, V8's
        heap, the addon's counted peak where it counts one, and its RSS; a browser row the module's
        linear memory, `heap` and its counted peak where the module counts one, and `js` and the
        page's JavaScript where Chromium measures it.
        """
        if not isinstance(memory, dict):
            return None
        parts: list[str] = []
        process = memory.get("process")
        heap = memory.get("heap")
        peak = heap.get("peak") if isinstance(heap, dict) else None
        device = memory.get("device")
        if isinstance(device, dict):
            parts.append(f"{cls.mib(device.get('current'))} / peak {cls.mib(device.get('peak'))}")
        elif isinstance(process, dict):
            physical = ("pss", "uss") if "pss" in process else ("footprint", "footprintPeak")
            parts.append(" / ".join(cls.mib(process.get(name)) for name in physical))
            parts.append(
                f"v8 {cls.mib(process.get('heapUsed'))} / {cls.mib(process.get('heapTotal'))}",
            )
            if isinstance(peak, int | float):
                parts.append(f"heap {cls.mib(peak)}")
            parts.append(f"rss {cls.mib(process.get('rss'))} / {cls.mib(process.get('maxRss'))}")
            return " ".join(parts)
        elif isinstance(memory.get("wasmBytes"), int | float):
            parts.append(cls.mib(memory["wasmBytes"]))
        if isinstance(peak, int | float):
            parts.append(f"heap {cls.mib(peak)}")
        if isinstance(memory.get("jsBytes"), int | float):
            parts.append(f"js {cls.mib(memory['jsBytes'])}")
        return " ".join(parts) or None

    @classmethod
    def mib(cls, value: object) -> str:
        return f"{value / cls.MIB:.1f}" if isinstance(value, int | float) else "-"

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
