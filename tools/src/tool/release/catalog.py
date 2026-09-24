from dataclasses import dataclass
import re
from typing import TYPE_CHECKING, Self

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Catalog:
    """The flat default pnpm catalog, read without a YAML parser."""

    ranges: dict[str, str]

    @classmethod
    def open(cls, root: Path) -> Self:
        ranges: dict[str, str] = {}
        active = False
        for line in (root / "pnpm-workspace.yaml").read_text().split("\n"):
            if line == "catalog:":
                active = True
                continue
            if not active:
                continue
            if re.match(r"\S", line):
                break
            entry = re.match(r'^  (?:("[^"]+")|([^:#][^:]*)):\s*(\S.*?)\s*$', line)
            if entry is None:
                continue
            name = entry[1][1:-1] if entry[1] is not None else entry[2].strip()
            spec = re.sub(r"\s+#.*$", "", entry[3]).strip()
            if spec:
                ranges[name] = spec
        return cls(ranges)
