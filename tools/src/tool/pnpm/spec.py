from dataclasses import dataclass
import re
from typing import ClassVar, Self


@dataclass(frozen=True, slots=True)
class Spec:
    """A version range a manifest or the catalog declares: `^1.2.3`, or `npm:other@~1.2.3`."""

    # The package an `npm:` alias installs in place of the declared name.
    alias: str | None
    prefix: str
    version: str

    PATTERN: ClassVar[re.Pattern[str]] = re.compile(
        r"(?:npm:(?P<alias>@?[^@\s]+)@)?(?P<prefix>[\^~]?)"
        r"(?P<version>\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?)",
    )

    @classmethod
    def decode(cls, text: str) -> Self | None:
        """Read a plain range; `catalog:`, `workspace:*` and compound ranges are not moved."""
        match = cls.PATTERN.fullmatch(text)
        if match is None:
            return None
        return cls(match["alias"], match["prefix"], match["version"])

    def installs(self, name: str) -> str:
        return self.alias or name

    def moved(self, version: str) -> str:
        alias = f"npm:{self.alias}@" if self.alias else ""
        return f"{alias}{self.prefix}{version}"
