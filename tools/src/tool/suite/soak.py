from dataclasses import dataclass
import json
from typing import TYPE_CHECKING

from tool.core.table import Table

if TYPE_CHECKING:
    from pathlib import Path

    from tool.core.shell import Env


@dataclass(frozen=True, slots=True)
class Soak:
    """A long pass of the remote model machine (`tests/remote/model.ts`) at one Hegel seed.

    Every case draws up to `steps` steps, so a failing case shrinks; `latency`, `devices` and the
    weight of `page` and `more` (`pages`) are fixed when given and drawn otherwise.
    """

    seed: int
    cases: int
    steps: int
    latency: int | None = None
    devices: int | None = None
    pages: int | None = None

    def env(self, tally: Path) -> Env:
        settings = {
            "HEGEL_SOAK": "1",
            "HEGEL_SEED": str(self.seed),
            "HEGEL_CASES": str(self.cases),
            "MODEL_STEPS": str(self.steps),
            "MODEL_LATENCY": self.latency,
            "MODEL_DEVICES": self.devices,
            "MODEL_PAGES": self.pages,
            "MODEL_TALLY": str(tally),
        }
        return {name: str(value) for name, value in settings.items() if value is not None}

    @staticmethod
    def drawn(tally: Path) -> Table | None:
        """Count the steps the pass drew per kind, most drawn first; `None` when it wrote none."""
        if not tally.exists():
            return None
        counts: dict[str, int] = json.loads(tally.read_text())
        rows = tuple(
            ((kind, "label"), (str(count), ""))
            for kind, count in sorted(counts.items(), key=lambda item: -item[1])
        )
        total = sum(counts.values())
        return Table(
            ("step", "drawn"),
            (*rows, (("total", "label"), (str(total), ""))),
            right=frozenset({1}),
        )
