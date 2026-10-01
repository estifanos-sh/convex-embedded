from dataclasses import dataclass
import re
from typing import ClassVar, Self

from tool.notes.release import Release
from tool.notes.version import Version


@dataclass(frozen=True, slots=True)
class Document:
    """A `CHANGELOG.md`: one section per release, each opened by a heading naming its version.

    The first heading that names a version sets the level every release heading is at; a
    section runs to the next heading at that level or above, so its own subheadings (`Added`,
    `Fixed`) stay inside it.
    """

    sections: tuple[tuple[Version, str, str], ...]

    HEADING: ClassVar[re.Pattern[str]] = re.compile(r"^(#{1,4})\s+(.*)$")
    # How much of a changelog is read: the newest releases sit at its top.
    LIMIT: ClassVar[int] = 400_000

    @classmethod
    def parse(cls, text: str) -> Self:
        level = 0
        sections: list[tuple[Version, str, list[str]]] = []
        for raw in Release.atx(text[: cls.LIMIT]):
            heading = cls.HEADING.match(raw)
            if heading is not None and (not level or len(heading[1]) <= level):
                version = Version.find(re.sub(r"\(\S*\)", "", heading[2]))
                if version is not None:
                    level = level or len(heading[1])
                    sections.append((version, heading[2].strip(), []))
                    continue
                if level:
                    sections.append((Version((0, 0, 0), final=False, label=()), "", []))
                    continue
            if sections:
                sections[-1][2].append(raw)
        return cls(
            tuple(
                (version, title, "\n".join(lines)) for version, title, lines in sections if title
            ),
        )

    def releases(self, old: Version, new: Version, link: str) -> tuple[Release, ...]:
        """Return the releases an update from `old` to `new` brings in, newest first."""
        found = sorted(
            ((version, body) for version, _, body in self.sections if version.within(old, new)),
            key=lambda section: section[0],
            reverse=True,
        )
        return tuple(Release.parse(version.text, link, body) for version, body in found)
