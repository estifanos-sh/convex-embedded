from dataclasses import dataclass
import json
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Verdict:
    """A step that passed on inputs whose fingerprint was `key`."""

    key: str
    seconds: float


@dataclass(frozen=True, slots=True)
class Verdicts:
    """The passing verdicts of earlier runs, one file per step, so unchanged work is skipped."""

    directory: Path

    def read(self, step: str, key: str) -> Verdict | None:
        path = self.directory / f"{step}.json"
        try:
            stored = json.loads(path.read_text())
        except OSError, ValueError:
            return None
        if stored.get("key") != key:
            return None
        return Verdict(key, float(stored.get("seconds", 0.0)))

    def write(self, step: str, verdict: Verdict) -> None:
        self.directory.mkdir(parents=True, exist_ok=True)
        document = {"key": verdict.key, "seconds": verdict.seconds}
        (self.directory / f"{step}.json").write_text(json.dumps(document) + "\n")
