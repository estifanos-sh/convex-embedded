from dataclasses import dataclass
import re
from typing import Any, ClassVar, Self

from tool.notes.line import Line


@dataclass(frozen=True, slots=True)
class Release:
    """One release's notes, sorted into what breaks, what is new and what is fixed.

    A changelog's own headings decide where a bullet goes (keep-a-changelog's `Added`, `Fixed`,
    `Removed`; GitHub's `Breaking changes`, `New features`, `Bug fixes`); under any other heading,
    or none, its conventional-commit prefix or first word does. Everything else is left out.
    """

    version: str
    link: str
    breaking: tuple[Line, ...] = ()
    features: tuple[Line, ...] = ()
    fixes: tuple[Line, ...] = ()

    HEADINGS: ClassVar[tuple[tuple[str, tuple[str, ...]], ...]] = (
        (
            "breaking",
            (
                "breaking",
                "major",
                "removed",
                "removal",
                "deprecat",
                "migrat",
                "incompat",
                "compatib",
            ),
        ),
        ("fixes", ("fix", "bug", "patch", "security", "regression")),
        (
            "features",
            (
                "feature",
                "added",
                "new",
                "minor",
                "enhancement",
                "improve",
                "perf",
                "stabiliz",
                "language",
                "compiler",
                "librar",
                "platform",
                "rustdoc",
            ),
        ),
        ("", ("chore", "doc", "internal", "test", "depend", "contributor", "build", "ci", "misc")),
    )
    PREFIX: ClassVar[re.Pattern[str]] = re.compile(
        r"^(?:\*\*)?(\w+)(?:\([^)]*\))?(!)?(?:\*\*)?:\s*",
    )
    BULLET: ClassVar[re.Pattern[str]] = re.compile(r"^( {0,3})[-*+]\s+(.*)$")
    HEADING: ClassVar[re.Pattern[str]] = re.compile(r"^#{1,6}\s+(.*?)\s*#*$")
    LABEL: ClassVar[re.Pattern[str]] = re.compile(r"\*\*[^*]+\*\*:?")
    # A conventional-commit type, or the verb a line opens with, and where it goes.
    WORDS: ClassVar[dict[str, str]] = {
        "feat": "features",
        "feature": "features",
        "add": "features",
        "added": "features",
        "adds": "features",
        "support": "features",
        "introduce": "features",
        "new": "features",
        "allow": "features",
        "perf": "features",
        "fix": "fixes",
        "fixed": "fixes",
        "fixes": "fixes",
    }

    @classmethod
    def parse(cls, version: str, link: str, body: str) -> Self:
        """Return a release from its markdown notes."""
        found: dict[str, list[Line]] = {"breaking": [], "features": [], "fixes": []}
        for heading, bullet in cls.bullets(body):
            where = cls.sort(bullet, heading)
            prefix = cls.PREFIX.match(bullet)
            words = {*cls.WORDS, "chore", "docs", "ci"}
            text = bullet[prefix.end() :] if prefix and prefix[1].lower() in words else bullet
            line = Line.clean(text, version)
            if where and line is not None:
                found[where].append(line)
        breaking, features, fixes = (
            tuple(found[part]) for part in ("breaking", "features", "fixes")
        )
        return cls(version, link, breaking, features, fixes)

    @classmethod
    def bullets(cls, body: str) -> list[tuple[str | None, str]]:
        """Return each bullet, its wrapped lines joined, with the part its heading names.

        A bullet that is only a bold label (`**reporter**:`) groups the bullets nested under it
        and says nothing itself.
        """
        found: list[tuple[str | None, str]] = []
        heading: str | None = None
        wrapping = False
        for raw in cls.atx(body):
            stripped = raw.strip()
            title = cls.HEADING.match(stripped)
            bullet = cls.BULLET.match(raw)
            if title is not None or cls.LABEL.fullmatch(stripped):
                heading = cls.category(title[1] if title is not None else stripped.strip("*:"))
                wrapping = False
            elif bullet is not None:
                wrapping = not cls.LABEL.fullmatch(bullet[2].strip())
                if wrapping:
                    found.append((heading, bullet[2].strip()))
            elif wrapping and stripped and raw[:1].isspace():
                found[-1] = (found[-1][0], f"{found[-1][1]} {stripped}")
            else:
                wrapping = False
        return found

    @staticmethod
    def atx(text: str) -> list[str]:
        """Return `text`'s lines with each underlined (setext) heading written as `#` or `##`."""
        lines = text.replace("\r\n", "\n").split("\n")
        out: list[str] = []
        index = 0
        while index < len(lines):
            line = lines[index]
            rule = lines[index + 1].strip() if index + 1 < len(lines) else ""
            setext = len(set(rule)) == 1 and rule[0] in "=-" and len(rule) >= len("---")
            if setext and line.strip() and not line.lstrip().startswith(("-", "*", "#", ">")):
                out.append(("# " if rule[0] == "=" else "## ") + line.strip())
                index += 2
            else:
                out.append(line)
                index += 1
        return out

    @classmethod
    def category(cls, heading: str) -> str | None:
        """Return where bullets under `heading` go: a part, `""` to drop them, `None` to ask."""
        words = heading.lower()
        for part, stems in cls.HEADINGS:
            if any(re.search(rf"\b{stem}", words) for stem in stems):
                return part
        return None

    @classmethod
    def sort(cls, text: str, heading: str | None) -> str:
        """Return the part a bullet goes to: breaking wherever it says so, else by its heading."""
        prefix = cls.PREFIX.match(text)
        if "BREAKING" in text or (prefix is not None and prefix[2]):
            return "breaking"
        if heading is not None:
            return heading
        first = prefix[1] if prefix is not None else (text.split() or [""])[0]
        return cls.WORDS.get(first.lower().strip("*`:"), "")

    @property
    def empty(self) -> bool:
        return not (self.breaking or self.features or self.fixes)

    def encode(self) -> dict[str, Any]:
        return {
            "version": self.version,
            "link": self.link,
            "breaking": [line.encode() for line in self.breaking],
            "features": [line.encode() for line in self.features],
            "fixes": [line.encode() for line in self.fixes],
        }

    @classmethod
    def decode(cls, loaded: object) -> Self | None:
        if not isinstance(loaded, dict) or not isinstance(loaded.get("version"), str):
            return None
        parts = (
            tuple(line for item in loaded.get(part) or () if (line := Line.decode(item)))
            for part in ("breaking", "features", "fixes")
        )
        return cls(loaded["version"], str(loaded.get("link", "")), *parts)
