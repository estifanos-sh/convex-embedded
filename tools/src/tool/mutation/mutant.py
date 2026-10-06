from dataclasses import dataclass
from typing import Any


@dataclass(frozen=True, slots=True)
class Mutant:
    """One rewrite of a source file: the bytes `start..end` of `path` replaced by `replacement`.

    Its name is cargo-mutants' shape, `path:line:column: what`, with the end of the rewritten span
    after the start, since nested expressions (`a && b && c`) start at one column; a run's lists
    and a `--missed` pass name it the same way.
    """

    path: str
    line: int
    column: int
    start: int
    end: int
    replacement: str
    what: str
    until: tuple[int, int] = (0, 0)
    rule: str = ""

    @property
    def name(self) -> str:
        line, column = self.until
        return f"{self.path}:{self.line}:{self.column}-{line}:{column}: {self.what}"

    @classmethod
    def decode(cls, match: Any, path: str, what: str) -> Mutant | None:  # noqa: ANN401 -- JSON
        """Read one ast-grep match with a fix; `None` for one that carries no replacement."""
        if not isinstance(match, dict):
            return None
        replacement = match.get("replacement")
        span = match.get("range")
        if not isinstance(replacement, str) or not isinstance(span, dict):
            return None
        offsets, start, stop = (
            span.get("byteOffset", {}),
            span.get("start", {}),
            span.get("end", {}),
        )
        begin, end = offsets.get("start"), offsets.get("end")
        line, column = start.get("line"), start.get("column")
        last, after = stop.get("line"), stop.get("column")
        if not all(isinstance(value, int) for value in (begin, end, line, column, last, after)):
            return None
        until = (last + 1, after + 1)
        rule = str(match.get("ruleId") or "")
        return cls(path, line + 1, column + 1, begin, end, replacement, what, until, rule)

    def apply(self, source: bytes) -> bytes:
        """Return `source` with this mutant's bytes replaced."""
        return source[: self.start] + self.replacement.encode() + source[self.end :]
