from dataclasses import dataclass
import re
from typing import ClassVar, Self


@dataclass(frozen=True, slots=True, order=True)
class Version:
    """A release number as npm, crates.io and PyPI write one, ordered as they order it.

    A prerelease sorts before its release; prerelease labels compare by their parts, numbers as
    numbers. A date (a nightly's) reads as its three numbers.
    """

    numbers: tuple[int, int, int]
    # Whether this is the release itself, not a prerelease of it: a release sorts after them.
    final: bool
    label: tuple[tuple[int, str], ...]

    PATTERN: ClassVar[re.Pattern[str]] = re.compile(
        r"(?<![\d.])v?(\d+)(?:\.(\d+))?(?:\.(\d+))?"
        r"(?:[-.]?((?:alpha|beta|rc|pre|a|b|dev|canary|next)[\w.-]*))?(?!\w)",
        re.IGNORECASE,
    )

    @classmethod
    def decode(cls, text: str) -> Self | None:
        """Return the version `text` is, written whole (a leading `v` allowed), or `None`."""
        found = cls.PATTERN.fullmatch(text.strip())
        return None if found is None else cls.read(found)

    @classmethod
    def find(cls, text: str) -> Self | None:
        """Return the last version `text` names (a tag such as `pkg@1.2.3`), or `None`."""
        found = [match for match in cls.PATTERN.finditer(text) if match[2] is not None]
        return None if not found else cls.read(found[-1])

    @classmethod
    def read(cls, found: re.Match[str]) -> Self:
        major, minor, patch, label = found.groups()
        parts = re.split(r"[.-]", label) if label else []
        return cls(
            (int(major), int(minor or 0), int(patch or 0)),
            final=not label,
            label=tuple(
                (int(part), "") if part.isdigit() else (-1, part.lower()) for part in parts
            ),
        )

    def within(self, old: Version, new: Version) -> bool:
        """Whether this release is one an update from `old` to `new` brings in."""
        if not (old < self <= new):
            return False
        return self.final or not new.final

    @property
    def text(self) -> str:
        label = ".".join(text or str(number) for number, text in self.label)
        return ".".join(map(str, self.numbers)) + (f"-{label}" if label else "")
