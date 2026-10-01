import re
from typing import TYPE_CHECKING, ClassVar

if TYPE_CHECKING:
    from tool.notes.entry import Entry


class Mention:
    """Finds which moved packages a line of ours names.

    A package is named by its full name, by its name without its npm scope, by an issue link
    into its repository, or by a distinctive stem: a part of its name five letters or longer
    that a word of the line starts or that starts the word ("Turso" names
    `@tursodatabase/database-wasm`).
    """

    # Name parts too common to say which package a comment means.
    COMMON: ClassVar[frozenset[str]] = frozenset({
        "types", "database", "plugin", "runtime", "react", "native", "build", "utils", "common",
        "server", "client", "derive", "macros", "testing", "browser", "devtools", "static",
        "hosting", "migrations", "context", "router", "status", "screens", "forms", "convex",
        "embedded",
    })  # fmt: skip
    # Letters an unscoped name, and a stem, need before they say which package a line means.
    SHORT: ClassVar[int] = 3
    STEM: ClassVar[int] = 5
    WORD: ClassVar[re.Pattern[str]] = re.compile(r"[a-z][a-z0-9]{4,}")

    def __init__(self, entries: tuple[Entry, ...]) -> None:
        self.names: list[tuple[str, re.Pattern[str], frozenset[str]]] = []
        for entry in entries:
            name = entry.bump.name
            short = name.rsplit("/", 1)[-1]
            spelled = {name, *((short,) if len(short) >= self.SHORT else ())}
            spelled |= {
                f"{link.removeprefix('https://')}/issues"
                for link in entry.links
                if link.startswith("https://github.com/")
            }
            pattern = re.compile(
                "|".join(rf"(?<![\w@/-]){re.escape(word)}(?![\w-])" for word in sorted(spelled)),
                re.IGNORECASE,
            )
            stems = frozenset(
                part
                for part in re.split(r"[@/._-]", name.casefold())
                if len(part) >= self.STEM and part not in self.COMMON
            )
            self.names.append((name, pattern, stems))

    def named(self, text: str) -> tuple[str, ...]:
        words = set(self.WORD.findall(text.casefold())) - self.COMMON
        return tuple(
            name
            for name, pattern, stems in self.names
            if pattern.search(text)
            or any(
                stem.startswith(word) or word.startswith(stem) for stem in stems for word in words
            )
        )
