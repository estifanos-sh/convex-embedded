from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, Any, ClassVar

from tool.core.table import Table

if TYPE_CHECKING:
    from collections.abc import Callable
    from pathlib import Path

    from tool.core.table import Cell


@dataclass(frozen=True, slots=True)
class Merge:
    """One host's merge trace race report: each engine's measurements on each editing trace.

    A row (`crates/race/examples/race.rs` natively, `bench/merge.ts` in a browser) carries the
    replay applying every patch as its own transaction (`applyMs`), a second replay encoding each
    transaction's update (`updateMs`, `updateBytes`), the memory the document held after the first
    (`residentBytes`: the counted heap natively, the page's agent cluster as Chromium measures it
    in a browser, `null` where neither is measured), and a whole save and a load of it.
    """

    KIB: ClassVar[int] = 1024
    MIB: ClassVar[int] = 1024 * 1024
    # Each measure a row shows: its label, and the name `reader` reads it by.
    MEASURES: ClassVar[tuple[tuple[str, str], ...]] = (
        ("µs / op", "apply"),
        ("µs / op, with update", "update"),
        ("wire B / op", "wire"),
        ("resident MiB", "resident"),
        ("save ms", "save"),
        ("save KiB", "saved"),
        ("load ms", "load"),
    )

    host: str
    rows: tuple[dict[str, Any], ...]

    @classmethod
    def open(cls, path: Path) -> Merge | None:
        """Read a report the race wrote, or `None` when it wrote none or another shape."""
        try:
            return cls.decode(json.loads(path.read_text()))
        except OSError, ValueError:
            return None

    @classmethod
    def decode(cls, loaded: object) -> Merge | None:
        """Return the report `loaded` holds, or `None` for any other shape."""
        if not isinstance(loaded, dict):
            return None
        try:
            rows = tuple(loaded["rows"])
            for row in rows:
                str(row["engine"]), str(row["trace"]), int(row["patches"])
                float(row["applyMs"]), float(row["updateMs"]), int(row["updateBytes"])
                float(row["saveMs"]), int(row["saveBytes"]), float(row["loadMs"])
            return cls(str(loaded["host"]), rows)
        except KeyError, TypeError, ValueError:
            return None

    @property
    def engines(self) -> list[str]:
        return list(dict.fromkeys(row["engine"] for row in self.rows))

    def table(self) -> Table:
        """Return a row per trace and measure and a column per engine, the least marked."""
        engines = self.engines
        traces: dict[str, dict[str, dict[str, Any]]] = {}
        for row in self.rows:
            traces.setdefault(str(row["trace"]), {})[str(row["engine"])] = row
        rows: list[tuple[Cell, ...]] = []
        for trace, measured in traces.items():
            patches = next(iter(measured.values()))["patches"]
            for index, (label, measure) in enumerate(self.MEASURES):
                head: Cell = (f"{trace} ({patches:,} ops)", "label") if index == 0 else ("", "")
                rows.append((head, (label, "dim"), *self.compared(measure, measured, engines)))
        return Table(
            ("trace", "measure", *engines),
            tuple(rows),
            title=f"Merge trace race, {self.host} (one transaction per patch; * least)",
            right=frozenset(range(2, 2 + len(engines))),
        )

    def compared(
        self,
        measure: str,
        measured: dict[str, dict[str, Any]],
        engines: list[str],
    ) -> tuple[Cell, ...]:
        read = self.reader(measure)
        values = {engine: read(row) for engine, row in measured.items()}
        known = [value for value in values.values() if value is not None]
        best = min(known) if len(known) > 1 else None
        cells: list[Cell] = []
        for engine in engines:
            value = values.get(engine)
            if value is None:
                cells.append(("-  ", "dim"))
                continue
            text = f"{value:,.3f}" if value < 10 else f"{value:,.1f}"  # noqa: PLR2004 -- digits
            cells.append((f"{text} *", "best") if value == best else (f"{text}  ", ""))
        return tuple(cells)

    @classmethod
    def reader(cls, measure: str) -> Callable[[dict[str, Any]], float | None]:
        """Return how a row reads `measure`, `None` where the row did not measure it."""

        def per(field: str, scale: float) -> Callable[[dict[str, Any]], float | None]:
            return lambda row: float(row[field]) * scale / max(int(row["patches"]), 1)

        def size(field: str, unit: int) -> Callable[[dict[str, Any]], float | None]:
            def read(row: dict[str, Any]) -> float | None:
                value = row.get(field)
                return None if value is None else float(value) / unit

            return read

        readers: dict[str, Callable[[dict[str, Any]], float | None]] = {
            "apply": per("applyMs", 1000),
            "update": per("updateMs", 1000),
            "wire": per("updateBytes", 1),
            "resident": size("residentBytes", cls.MIB),
            "save": size("saveMs", 1),
            "saved": size("saveBytes", cls.KIB),
            "load": size("loadMs", 1),
        }
        return readers[measure]
