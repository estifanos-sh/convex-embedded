from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Target:
    """Where the replication workloads run: a private local backend or the shared dev deployment.

    `url` is what clients connect to, `env` what points the Convex CLI at it, and `database` the
    local backend's SQLite file revisions are counted from, which a cloud deployment has none of.
    """

    url: str
    env: dict[str, str]
    database: Path | None
