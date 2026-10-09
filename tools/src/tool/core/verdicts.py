from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Verdicts:
    """The input fingerprint each gate last passed on, one file a gate, so unchanged work skips."""

    directory: Path

    def passed(self, gate: str, key: str) -> bool:
        path = self.directory / gate
        try:
            return path.read_text() == key
        except OSError:
            return False

    def record(self, gate: str, key: str) -> None:
        self.directory.mkdir(parents=True, exist_ok=True)
        (self.directory / gate).write_text(key)
