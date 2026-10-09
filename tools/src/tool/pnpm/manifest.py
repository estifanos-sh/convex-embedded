from dataclasses import dataclass
import json
from typing import TYPE_CHECKING, Any, Self

if TYPE_CHECKING:
    from pathlib import Path

type Json = dict[str, Any]


@dataclass(frozen=True, slots=True)
class Manifest:
    """A workspace `package.json`."""

    data: Json

    @classmethod
    def open(cls, path: Path) -> Self:
        return cls(json.loads(path.read_text()))

    def write(self, path: Path) -> None:
        path.write_text(f"{json.dumps(self.data, indent=2, ensure_ascii=False)}\n")
