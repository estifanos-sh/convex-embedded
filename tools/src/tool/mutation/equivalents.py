from dataclasses import dataclass
import tomllib
from typing import TYPE_CHECKING, ClassVar

if TYPE_CHECKING:
    from tool.core.workspace import Workspace
    from tool.mutation.mutant import Mutant


@dataclass(frozen=True, slots=True)
class Equivalence:
    """One mutant no test can catch, because the program it makes behaves as the source does.

    It is named by what survives an edit elsewhere in the file: the source file, the rule, and the
    trimmed text of the line the mutant starts on, with the matched text when that line holds
    more than one match of the rule. Never a line number, which any edit above it moves.
    """

    file: str
    rule: str
    line: str
    reason: str
    match: str | None = None

    @classmethod
    def decode(cls, entry: object) -> Equivalence | None:
        if not isinstance(entry, dict):
            return None
        fields = [entry.get(key) for key in ("file", "rule", "line", "reason")]
        match = entry.get("match")
        if not all(isinstance(value, str) and value for value in fields):
            return None
        if match is not None and not isinstance(match, str):
            return None
        file, rule, line, reason = (str(value) for value in fields)
        return cls(file, rule, line, reason, match)


@dataclass(frozen=True, slots=True)
class Equivalents:
    """The tracked TypeScript mutants proven equivalent, each with its reason.

    Only a true equivalence belongs here: a mutant in code no input reaches is a reason to delete
    that code, never an entry.
    """

    entries: tuple[Equivalence, ...]

    PATH: ClassVar[str] = ".ast-grep/equivalent.toml"

    @classmethod
    def open(cls, workspace: Workspace) -> Equivalents:
        path = workspace.root / cls.PATH
        if not path.exists():
            return cls(())
        listed = tomllib.loads(path.read_text()).get("equivalent", [])
        decoded = [Equivalence.decode(entry) for entry in listed if isinstance(entry, dict)]
        return cls(tuple(entry for entry in decoded if entry is not None))

    def reason(self, mutant: Mutant, source: bytes) -> Equivalence | None:
        """Return the entry naming `mutant` in `source`, its file as it stands, if one does."""
        lines = source.split(b"\n")
        if not 0 < mutant.line <= len(lines):
            return None
        line = lines[mutant.line - 1].decode().strip()
        matched = source[mutant.start : mutant.end].decode()
        for entry in self.entries:
            if (entry.file, entry.rule, entry.line) != (mutant.path, mutant.rule, line):
                continue
            if entry.match is None or entry.match == matched:
                return entry
        return None
