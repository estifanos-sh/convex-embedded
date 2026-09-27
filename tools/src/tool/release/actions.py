from dataclasses import dataclass
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from collections.abc import Mapping
    from pathlib import Path

    from tool.core.output import Output


@dataclass(frozen=True, slots=True)
class Actions:
    """The files GitHub Actions reads back from a step: its outputs and the job summary.

    Outside Actions neither is set, and what a step would write is shown instead.
    """

    outputs: Path | None
    summary: Path | None
    output: Output

    def write(self, values: Mapping[str, str]) -> None:
        lines = "".join(f"{name}={value}\n" for name, value in values.items())
        self.append(self.outputs, lines)

    def describe(self, markdown: str) -> None:
        self.append(self.summary, markdown)

    def append(self, path: Path | None, text: str) -> None:
        if path is None:
            self.output.result(text.rstrip("\n"))
            return
        with path.open("a") as out:
            out.write(text)
