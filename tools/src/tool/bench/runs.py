from dataclasses import dataclass, field
import json
import random
from typing import TYPE_CHECKING, Any

if TYPE_CHECKING:
    from collections.abc import Mapping
    from pathlib import Path

    from tool.bench.quiet import Verdict


@dataclass(frozen=True, slots=True)
class Schedule:
    """The order each trial runs the subjects in, drawn from a seed the report records."""

    seed: int
    orders: tuple[tuple[str, ...], ...]

    @classmethod
    def draw(cls, subjects: list[str], trials: int, seed: int) -> Schedule:
        """Shuffle the subjects for each trial, so no subject always runs first or last."""
        rng = random.Random(seed)  # noqa: S311 -- an order, not a secret
        orders = []
        for _ in range(trials):
            order = list(subjects)
            rng.shuffle(order)
            orders.append(tuple(order))
        return cls(seed, tuple(orders))


@dataclass
class Runs:
    """Every run one browser's race made, gathered into its report.

    Each run is one subject at one scale in one browser process and profile of its own (`run`), or
    a later process reopening that profile (`restart`). A run's rows carry its trial and whether
    the machine stayed quiet through it; a noisy run's rows are kept and marked invalid.
    """

    browser: str
    entries: list[dict[str, Any]] = field(default_factory=list)

    def add(  # noqa: PLR0913 -- what identifies one run
        self,
        path: Path,
        *,
        trial: int,
        subject: str,
        mode: str,
        verdict: Verdict,
        code: int,
    ) -> None:
        """Record the run that wrote `path` (or failed with `code` before it could)."""
        try:
            written = json.loads(path.read_text())
        except OSError, ValueError:
            written = {}
        valid = verdict.quiet and code == 0
        rows = [
            {**row, "trial": trial, "valid": valid}
            for row in written.get("rows", [])
            if isinstance(row, dict)
        ]
        checks = [{**check, "trial": trial} for check in written.get("checks", [])]
        self.entries.append(
            {
                "trial": trial,
                "subject": subject,
                "mode": mode,
                "code": code,
                "machine": verdict.encode(),
                "page": written.get("page"),
                "certificates": written.get("certificates", {}),
                "rows": rows,
                "checks": checks,
            },
        )

    def write(self, path: Path, header: Mapping[str, object]) -> None:
        certificates: dict[str, object] = {}
        for entry in self.entries:
            certificates |= entry["certificates"]
        report = {
            **header,
            "browser": self.browser,
            "certificates": certificates,
            "runs": [
                {key: value for key, value in entry.items() if key not in {"rows", "checks"}}
                for entry in self.entries
            ],
            "rows": [row for entry in self.entries for row in entry["rows"]],
            "checks": [check for entry in self.entries for check in entry["checks"]],
        }
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(json.dumps(report, indent=2))
