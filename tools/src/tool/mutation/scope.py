from dataclasses import dataclass
import re
from typing import ClassVar


@dataclass(frozen=True, slots=True)
class Scope:
    """The package sources a TypeScript mutants run may rewrite, and in each the lines it may.

    `lines` is `None` for a whole file. Tests, declarations and generated files are never in
    scope: `tool generate` rewrites the generated ones, and a test is what judges a mutant.
    """

    files: tuple[tuple[str, frozenset[int] | None], ...]

    # The package, which its tests judge; everything in it but its sources is no mutant's.
    PACKAGE: ClassVar[str] = "packages/embedded/"
    UNTESTED: ClassVar[re.Pattern[str]] = re.compile(r"packages/embedded/(?!src/)")

    SOURCE: ClassVar[re.Pattern[str]] = re.compile(r"packages/embedded/src/.+\.tsx?$")
    # `tool contract` writes the binding's call table and each boundary's contract module.
    GENERATED: ClassVar[re.Pattern[str]] = re.compile(
        r"(/_generated/|/contract/generated\.ts$|/storage/call\.ts$|/contract\.ts$|\.d\.ts$)",
    )
    HUNK: ClassVar[re.Pattern[str]] = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")

    @classmethod
    def mutable(cls, path: str) -> bool:
        return bool(cls.SOURCE.match(path)) and not cls.GENERATED.search(path)

    @classmethod
    def changed(cls, patch: str) -> Scope:
        """Scope the lines a git patch adds or changes in the package's mutable sources."""
        files: dict[str, set[int]] = {}
        current: set[int] | None = None
        line = 0
        for text in patch.splitlines():
            if text.startswith("diff --git "):
                path = text.rsplit(" b/", 1)[-1]
                current = files.setdefault(path, set()) if cls.mutable(path) else None
            elif hunk := cls.HUNK.match(text):
                line = int(hunk.group(1))
            elif current is None or text.startswith(("---", "+++")):
                continue
            elif text.startswith("+"):
                current.add(line)
                line += 1
            elif not text.startswith("-"):
                line += 1
        return cls(tuple((path, frozenset(lines)) for path, lines in files.items() if lines))

    @classmethod
    def whole(cls, paths: list[str]) -> Scope:
        return cls(tuple((path, None) for path in paths if cls.mutable(path)))

    @property
    def paths(self) -> tuple[str, ...]:
        return tuple(path for path, _ in self.files)

    def holds(self, path: str, line: int) -> bool:
        lines = dict(self.files).get(path, frozenset())
        return lines is None or line in lines
