from dataclasses import dataclass
import json
from typing import TYPE_CHECKING

from tool.core.tally import Tally

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Verdict:
    """A step that passed on inputs whose fingerprint was `key`."""

    key: str
    seconds: float
    tally: Tally | None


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
        tally = stored.get("tally")
        return Verdict(
            key,
            float(stored.get("seconds", 0.0)),
            None
            if tally is None
            else Tally(
                int(tally["executed"]),
                int(tally["failed"]),
                int(tally["skipped"]),
                tuple(str(failure) for failure in tally["failures"]),
            ),
        )

    def write(self, step: str, verdict: Verdict) -> None:
        self.directory.mkdir(parents=True, exist_ok=True)
        tally = verdict.tally
        document = {
            "key": verdict.key,
            "seconds": verdict.seconds,
            "tally": None
            if tally is None
            else {
                "executed": tally.executed,
                "failed": tally.failed,
                "skipped": tally.skipped,
                "failures": list(tally.failures),
            },
        }
        (self.directory / f"{step}.json").write_text(json.dumps(document) + "\n")
