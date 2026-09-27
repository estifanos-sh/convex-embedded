from dataclasses import asdict, dataclass
import json
import os
import re
from typing import TYPE_CHECKING, ClassVar

if TYPE_CHECKING:
    from tool.core.shell import Shell


@dataclass(frozen=True, slots=True)
class Quiet:
    """How quiet the machine was while an exclusive hold measured.

    `start` and `end` are the jobserver tokens the hold held as it began and ended, of `tokens`;
    `others` are the processes, as `pid command`, that look like another lane's heavy work outside
    the budget (a cargo, rustc or test runner `tool` did not start), seen at either end.
    """

    tokens: int
    start: int
    end: int
    others: tuple[str, ...]

    HEAVY: ClassVar[re.Pattern[str]] = re.compile(
        r"(^|/)(cargo|rustc|cargo-mutants|cargo-nextest|wasm-opt)( |$)|vitest|playwright",
    )

    WIDTH: ClassVar[int] = 160

    @property
    def quiet(self) -> bool:
        return self.start == self.end == self.tokens and not self.others

    @classmethod
    def seen(cls, shell: Shell) -> tuple[str, ...]:
        """Return the heavy processes running now outside this process's own tree."""
        listed = shell.read("ps", "-Ao", "pid=,ppid=,command=", check=False)
        parents: dict[int, int] = {}
        commands: dict[int, str] = {}
        for line in listed.splitlines():
            fields = line.split(None, 2)
            if len(fields) == 3 and fields[0].isdigit() and fields[1].isdigit():  # noqa: PLR2004
                parents[int(fields[0])] = int(fields[1])
                commands[int(fields[0])] = fields[2]
        ours = {os.getpid()}
        grown = True
        while grown:
            children = {pid for pid, parent in parents.items() if parent in ours} - ours
            ours |= children
            grown = bool(children)
        return tuple(
            f"{pid} {command[: cls.WIDTH]}"
            for pid, command in sorted(commands.items())
            if pid not in ours and cls.HEAVY.search(command)
        )

    @classmethod
    def decode(cls, text: str) -> Quiet | None:
        try:
            stored = json.loads(text)
        except ValueError:
            return None
        if not isinstance(stored, dict):
            return None
        counts = [stored.get(name) for name in ("tokens", "start", "end")]
        others = stored.get("others")
        if not all(isinstance(count, int) for count in counts) or not isinstance(others, list):
            return None
        tokens, start, end = (int(str(count)) for count in counts)
        return cls(tokens, start, end, tuple(str(other) for other in others))

    def encode(self) -> str:
        return json.dumps({**asdict(self), "quiet": self.quiet}, indent=1) + "\n"
