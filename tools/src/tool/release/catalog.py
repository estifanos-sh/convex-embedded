from dataclasses import dataclass
from typing import TYPE_CHECKING, Self

from tool.pnpm.settings import Settings

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Catalog:
    """The flat default pnpm catalog."""

    ranges: dict[str, str]

    @classmethod
    def open(cls, root: Path) -> Self:
        return cls(Settings.open(root).catalog)
