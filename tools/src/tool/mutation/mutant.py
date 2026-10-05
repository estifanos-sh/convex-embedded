from dataclasses import dataclass
from typing import Any


@dataclass(frozen=True, slots=True)
class Mutant:
    """One rewrite of a source file: the bytes `start..end` of `path` replaced by `replacement`.

    Its name is cargo-mutants' shape, `path:line:column: what`, so a run's lists and a `--missed`
    pass name it the same way.
    """

    path: str
    line: int
    column: int
    start: int
    end: int
    replacement: str
    what: str

    @property
    def name(self) -> str:
        return f"{self.path}:{self.line}:{self.column}: {self.what}"

    @classmethod
    def decode(cls, match: Any, path: str, what: str) -> Mutant | None:  # noqa: ANN401 -- JSON
        """Read one ast-grep match with a fix; `None` for one that carries no replacement."""
        if not isinstance(match, dict):
            return None
        replacement = match.get("replacement")
        span = match.get("range")
        if not isinstance(replacement, str) or not isinstance(span, dict):
            return None
        offsets, start = span.get("byteOffset", {}), span.get("start", {})
        begin, end = offsets.get("start"), offsets.get("end")
        line, column = start.get("line"), start.get("column")
        if not all(isinstance(value, int) for value in (begin, end, line, column)):
            return None
        return cls(path, line + 1, column + 1, begin, end, replacement, what)

    def apply(self, source: bytes) -> bytes:
        """Return `source` with this mutant's bytes replaced."""
        return source[: self.start] + self.replacement.encode() + source[self.end :]
