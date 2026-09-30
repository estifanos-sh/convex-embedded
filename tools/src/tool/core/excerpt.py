from dataclasses import dataclass
import re
from typing import TYPE_CHECKING, ClassVar, Self

from tool.core.kind import Kind
from tool.theme.glyph import Glyph

if TYPE_CHECKING:
    from collections.abc import Iterable
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Excerpt:
    """A failed command's output folded to what a reader needs: the error first, then a tail.

    The lines naming an error (and the caller's own problems) lead; the rest shows as its last
    few kinds, where lines of one shape (the same warning about a different package) are one
    line counted with its repeats. `hidden` counts what neither shows, which the log keeps.
    """

    lines: tuple[str, ...]
    hidden: int = 0

    ERRORS: ClassVar[int] = 8
    TAIL: ClassVar[int] = 8
    ANSI: ClassVar[re.Pattern[str]] = re.compile(r"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07")
    # pnpm's ERR_PNPM codes, a failed mark, a compiler's error line, an exception's name, a
    # panic, the lint code that opens a ruff diagnostic, and a test runner's failed test.
    ERROR: ClassVar[re.Pattern[str]] = re.compile(
        r"\bERR(?:_|!|\b)|✕|✗|(?:^|[\s\[])(?:error|Error|ERROR)(?:[\[:\]]|\s|$)|\w+Error:"
        r"|\bpanicked\b|^[A-Z]{1,4}\d{3,4}\b|\bFAIL(?:ED)?\b",
    )
    WARNING: ClassVar[re.Pattern[str]] = re.compile(r"\W*(?:WARN|(?i:warning))")
    # A word that names one instance (a version, a path, a spec, a count) rather than the message.
    VARIABLE: ClassVar[re.Pattern[str]] = re.compile(r"[0-9@/\\:.'\"`=^~<>]")
    # Words that key a long line's shape at each end; the middle may name a package.
    ENDS: ClassVar[int] = 3

    @classmethod
    def error(cls, line: str) -> bool:
        """Whether `line` names an error rather than warning about one."""
        return cls.ERROR.search(line) is not None and cls.WARNING.match(line) is None

    @classmethod
    def fold(cls, lines: Iterable[str], lead: Iterable[str] = (), reason: str = "") -> Self:
        """Fold a log's `lines` under the caller's `lead`; `reason` leads when nothing else does.

        Shows at most `ERRORS` error lines beyond the lead and `TAIL` kinds of the rest.
        """
        errors: dict[str, int] = {}
        kinds: dict[tuple[str, ...], Kind] = {}
        total = 0
        for index, raw in enumerate(lines):
            line = cls.ANSI.sub("", raw).rstrip()
            if not line.strip():
                continue
            total += 1
            if cls.error(line):
                errors[line] = errors.get(line, 0) + 1
                continue
            words = line.split()
            key = cls.key(words)
            kind = kinds.get(key)
            if kind is None:
                kinds[key] = Kind(list[str | None](words), last=index)
            else:
                kind.add(words, index)
        shown = list(errors.items())[: cls.ERRORS]
        head = [line if count == 1 else f"{Glyph.TIMES}{count} {line}" for line, count in shown]
        if len(errors) > len(shown):
            head.append(f"{Glyph.ELIDED} {len(errors) - len(shown)} more errors")
        leading = [*lead, *head]
        if not leading and reason:
            leading = [reason]
        tail = sorted(kinds.values(), key=lambda kind: kind.last)[-cls.TAIL :]
        represented = sum(count for _, count in shown) + sum(kind.count for kind in tail)
        return cls((*leading, *(kind.text for kind in tail)), total - represented)

    @classmethod
    def key(cls, words: list[str]) -> tuple[str, ...]:
        masked = [Glyph.ELIDED if cls.VARIABLE.search(word) else word for word in words]
        if len(masked) <= 2 * cls.ENDS:
            return tuple(masked)
        return (str(len(masked)), *masked[: cls.ENDS], *masked[-cls.ENDS :])

    def footer(self, log: Path | None) -> str:
        more = f"{self.hidden} more lines" if self.hidden else ""
        if log is None:
            return more
        return f"{more} in {log}" if more else f"log  {log}"
