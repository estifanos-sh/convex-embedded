from dataclasses import dataclass
from typing import TYPE_CHECKING

from tool.chart.export import Kind
from tool.suite.linear import Linear

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Shelf:
    """One bench report on disk: where it is and what it holds."""

    path: Path
    report: Linear

    @classmethod
    def open(cls, folder: Path) -> tuple[Shelf, ...]:
        """Return every report in `folder`, newest first; any other JSON is passed over."""
        paths = sorted(folder.glob("*.json"), key=lambda path: -path.stat().st_mtime)
        return tuple(
            cls(path, report) for path in paths if (report := Linear.open(path)) is not None
        )

    def beside(self, kind: Kind) -> Path:
        """Return where an export of this report goes: beside it, named for what it holds."""
        suffix = "charts.json" if kind is Kind.JSON else kind.value
        return self.path.with_name(f"{self.path.stem}.{suffix}")
