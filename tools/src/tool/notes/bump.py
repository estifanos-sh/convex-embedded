from dataclasses import dataclass
from typing import Self

from tool.notes.kind import Kind
from tool.notes.scope import Scope


@dataclass(frozen=True, slots=True, order=True)
class Bump:
    """One dependency an update moved: which scope owns it, where it comes from, old and new."""

    scope: Scope
    name: str
    kind: Kind
    old: str
    new: str

    @property
    def key(self) -> str:
        """Return a file name for this move: kind, name and both versions, with no slash."""
        return f"{self.kind}/{self.name.replace('/', '%2F')}@{self.old}..{self.new}.json"

    @property
    def sort(self) -> tuple[int, str, str]:
        """Return where the report lists this move: by scope, then by name."""
        return list(Scope).index(self.scope), self.name.casefold(), self.kind.value

    def encode(self) -> dict[str, str]:
        return {
            "scope": self.scope.value,
            "name": self.name,
            "kind": self.kind.value,
            "old": self.old,
            "new": self.new,
        }

    @classmethod
    def decode(cls, loaded: object) -> Self | None:
        if not isinstance(loaded, dict):
            return None
        try:
            return cls(
                Scope(loaded["scope"]),
                str(loaded["name"]),
                Kind(loaded["kind"]),
                str(loaded["old"]),
                str(loaded["new"]),
            )
        except KeyError, ValueError:
            return None
