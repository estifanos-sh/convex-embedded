from dataclasses import dataclass, replace
from typing import TYPE_CHECKING, Any, ClassVar, Self

from tool.notes.bump import Bump
from tool.notes.release import Release

if TYPE_CHECKING:
    from tool.notes.line import Line


@dataclass(frozen=True, slots=True)
class Entry:
    """One moved dependency's notes: where they came from, its links, and each release's lines."""

    bump: Bump
    # Where the notes were read (`GitHub releases`, `CHANGELOG.md`), or "" when none was found.
    source: str = ""
    links: tuple[str, ...] = ()
    releases: tuple[Release, ...] = ()

    # Lines one part of an entry lists before it points at its links for the rest.
    SHOWN: ClassVar[int] = 8

    @property
    def breaking(self) -> tuple[Line, ...]:
        return tuple(replace(line, version=r.version) for r in self.releases for line in r.breaking)

    @property
    def features(self) -> tuple[Line, ...]:
        return tuple(replace(line, version=r.version) for r in self.releases for line in r.features)

    @property
    def fixes(self) -> tuple[Line, ...]:
        return tuple(replace(line, version=r.version) for r in self.releases for line in r.fixes)

    @property
    def parts(self) -> tuple[tuple[str, tuple[Line, ...]], ...]:
        """Return each part with its lines, in the order the report reads them."""
        return (
            ("Breaking", self.breaking),
            ("Features", self.features),
            ("Fixes", self.fixes),
        )

    def encode(self) -> dict[str, Any]:
        return {
            **self.bump.encode(),
            "source": self.source,
            "links": list(self.links),
            "releases": [release.encode() for release in self.releases],
        }

    @classmethod
    def decode(cls, loaded: object) -> Self | None:
        bump = Bump.decode(loaded)
        if bump is None or not isinstance(loaded, dict):
            return None
        releases = tuple(
            release for item in loaded.get("releases") or () if (release := Release.decode(item))
        )
        links = tuple(str(link) for link in loaded.get("links") or ())
        return cls(bump, str(loaded.get("source", "")), links, releases)
