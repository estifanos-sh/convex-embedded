from dataclasses import dataclass
import sys
import time
from typing import TYPE_CHECKING

if TYPE_CHECKING:
    from pathlib import Path


@dataclass(frozen=True, slots=True)
class Output:
    """Everything `tool` shows: results on stdout; steps, progress and warnings on stderr."""

    def result(self, text: object = "", *, end: str = "\n") -> None:
        print(text, end=end, flush=True)

    def step(self, name: str) -> None:
        self.progress(f"== {name} {time.strftime('%H:%M:%S')}")

    def progress(self, text: object) -> None:
        print(text, file=sys.stderr, flush=True)

    def running(self, label: str) -> None:
        """Show a command that started; on a terminal its line is replaced once it finishes."""
        if sys.stderr.isatty():
            print(f"\x1b[2m… {label}\x1b[0m", end="\r", file=sys.stderr, flush=True)

    def finished(self, label: str, *, ok: bool, seconds: float) -> None:
        if sys.stderr.isatty():
            mark = "\x1b[32m✓\x1b[0m" if ok else "\x1b[31m✗\x1b[0m"
            line = f"\x1b[2K{mark} {label} \x1b[2m{seconds:.1f}s\x1b[0m"
        else:
            line = f"{'✓' if ok else '✗'} {label} {seconds:.1f}s"
        print(line, file=sys.stderr, flush=True)

    def excerpt(self, log: Path, lines: int = 40) -> None:
        """Show the end of a failed command's log, and where the whole of it is."""
        tail = log.read_text(errors="replace").splitlines()[-lines:]
        print("\n".join(f"  {line}" for line in tail), file=sys.stderr, flush=True)
        print(f"  full log: {log}", file=sys.stderr, flush=True)

    def warning(self, text: object) -> None:
        print(text, file=sys.stderr, flush=True)

    def error(self, command: str, error: Exception) -> None:
        print(f"tool {command}: {error}", file=sys.stderr, flush=True)
