from dataclasses import dataclass
from typing import Self


@dataclass(frozen=True, slots=True)
class Patch:
    """A `patchedDependencies` entry: the exact package version it patches, and its file."""

    name: str
    version: str
    path: str

    @classmethod
    def decode(cls, key: str, path: str) -> Self | None:
        """Read an entry keyed `name@version`; a key without an exact version is not one."""
        name, at, version = key.rpartition("@")
        if not at or not name or not version[:1].isdigit():
            return None
        return cls(name, version, path)

    @property
    def key(self) -> str:
        return f"{self.name}@{self.version}"
