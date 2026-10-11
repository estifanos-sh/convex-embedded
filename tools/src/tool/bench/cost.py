from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, Any, ClassVar

from tool.core.table import Table

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Cost:
    """The deployment's replay cost function, as `bench/walker/cost.ts` fitted it on V8.

    The cost of sequencing a record against a span (S, head] is, in µs,
    `constant + entries·K + events·E + entriesSquared·K² + record·m + rendered·b`: K the span's
    records, E their events, m the record's elements and b base(V)'s. The quadratic term is
    FugueMax's scan past concurrent insertions into one gap. Each coefficient is the steepest
    measured slope times a margin; `bounds` solves it for K within half of Convex's 1 s budget.
    """

    TERMS: ClassVar[tuple[tuple[str, str], ...]] = (
        ("constant", "µs"),
        ("entries", "µs per span record"),
        ("events", "µs per span element"),
        ("entriesSquared", "µs per span record²"),
        ("record", "µs per record element"),
        ("rendered", "µs per base(V) element"),
    )

    data: dict[str, Any]

    @classmethod
    def open(cls, path: Path) -> Cost | None:
        try:
            loaded = json.loads(path.read_text())
        except OSError, ValueError:
            return None
        return cls(loaded) if isinstance(loaded, dict) and "terms" in loaded else None

    def table(self) -> Table:
        terms = self.data["terms"]
        rows = tuple(
            ((name, "label"), (f"{float(terms[name]):.4f}", ""), (unit, "dim"))
            for name, unit in self.TERMS
        )
        return Table(
            ("term", "coefficient", "per"),
            rows,
            title="Replay cost on V8 (Node), conservative",
            caption=f"every measured run within {float(self.data['worstRatio']):.0%} of it",
            right=frozenset({1}),
        )

    def bounds(self) -> Table:
        rows = tuple(
            (
                (f"{int(bound['size'])}", ""),
                (f"{int(bound['rendered']):,}", ""),
                (f"{int(bound['entries']):,}", "label"),
            )
            for bound in self.data["bounds"]
        )
        return Table(
            ("record elements", "base(V) elements", "span records within 500 ms"),
            rows,
            title="Span bound (D9), worst case",
            right=frozenset({0, 1, 2}),
        )
