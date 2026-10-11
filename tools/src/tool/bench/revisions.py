from dataclasses import dataclass
import json
import sqlite3
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Revisions:
    """Document revisions a local backend has persisted, by table name.

    Every write of a document appends a revision to the backend's SQLite `documents` log, keyed by
    the table's own document in `_tables`, so the counts are what the deployment wrote, system
    tables (scheduled jobs, session requests) included.
    """

    counts: dict[str, int]

    @classmethod
    def read(cls, database: Path) -> Revisions:
        with sqlite3.connect(f"file:{database}?mode=ro", uri=True) as connection:
            rows = connection.execute(
                "SELECT table_id, COUNT(*) FROM documents GROUP BY table_id",
            ).fetchall()
            names = dict(
                connection.execute(
                    "SELECT id, json_value FROM documents WHERE id IN "
                    "(SELECT DISTINCT table_id FROM documents)",
                ).fetchall(),
            )
        counts: dict[str, int] = {}
        for table, count in rows:
            name = cls.name(names.get(table))
            counts[name] = counts.get(name, 0) + count
        return cls(counts)

    @staticmethod
    def name(value: object) -> str:
        """Return the table name a `_tables` document holds, or `?` when it holds none."""
        try:
            decoded = json.loads(value) if isinstance(value, str | bytes) else None
        except ValueError:
            return "?"
        name = decoded.get("name") if isinstance(decoded, dict) else None
        return name if isinstance(name, str) else "?"

    def since(self, before: Revisions) -> dict[str, int]:
        """Return the revisions written since `before`, by table, the busiest first."""
        grown = {
            table: count - before.counts.get(table, 0)
            for table, count in self.counts.items()
            if count > before.counts.get(table, 0)
        }
        return dict(sorted(grown.items(), key=lambda item: -item[1]))
