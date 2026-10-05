from dataclasses import dataclass
import re
from typing import TYPE_CHECKING, ClassVar

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Importers:
    """The package's test files that import a source file by a relative specifier.

    They judge a mutant first: they are what the file's own laws live in, and running a handful
    of files is minutes cheaper than every file `vitest related` reaches through the import graph.
    """

    package: Path

    TESTS: ClassVar[str] = "tests"
    SPECIFIER: ClassVar[re.Pattern[str]] = re.compile(
        r"""(?:from|import\(|mock\()\s*["'](\.[^"']+)["']""",
    )
    SUFFIXES: ClassVar[tuple[str, ...]] = (".ts", ".tsx", ".js")

    def of(self, source: str) -> tuple[str, ...]:
        """Return the test files, relative to the package, importing `source` (package-relative)."""
        target = self.stem(self.package / source)
        found: list[str] = []
        for test in sorted((self.package / self.TESTS).rglob("*.ts")):
            text = test.read_text()
            if any(
                self.stem(test.parent / specifier) == target
                for specifier in self.SPECIFIER.findall(text)
            ):
                found.append(test.relative_to(self.package).as_posix())
        return tuple(found)

    @classmethod
    def stem(cls, path: Path) -> Path:
        resolved = path.resolve()
        if resolved.suffix in cls.SUFFIXES:
            return resolved.with_suffix("")
        return resolved
