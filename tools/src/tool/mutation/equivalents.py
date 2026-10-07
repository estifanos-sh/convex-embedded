from dataclasses import dataclass
import hashlib
import tomllib
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import InvalidError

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

    @property
    def name(self) -> str:
        """The file it is listed in: a digest of what names the mutant, never of its reason."""
        named = "\n".join((self.file, self.rule, self.line, self.match or ""))
        return f"{hashlib.sha256(named.encode()).hexdigest()[:16]}.toml"


@dataclass(frozen=True, slots=True)
class Equivalents:
    """The tracked TypeScript mutants proven equivalent, each with its reason.

    Only a true equivalence belongs here: a mutant in code no input reaches is a reason to delete
    that code, never an entry. Each entry is a file of its own under `PATH`, named by
    `Equivalence.name`, so lanes listing different mutants never touch the same file, and two
    listing the same one write the same file; the set is every file the directory holds.
    """

    entries: tuple[Equivalence, ...]

    PATH: ClassVar[str] = ".ast-grep/equivalent"

    @classmethod
    def open(cls, workspace: Workspace) -> Equivalents:
        directory = workspace.root / cls.PATH
        entries: list[Equivalence] = []
        for path in sorted(directory.glob("*.toml")) if directory.is_dir() else ():
            entry = Equivalence.decode(tomllib.loads(path.read_text()))
            if entry is None or entry.name != path.name:
                raise InvalidError(
                    what=f"{cls.PATH}/{path.name}",
                    expected=(
                        "file, rule, line and reason, with an optional match, in the file its "
                        "identity names"
                    ),
                    received=entry.name if entry is not None else "no entry",
                )
            entries.append(entry)
        return cls(tuple(entries))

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
