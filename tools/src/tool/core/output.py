from dataclasses import dataclass
import sys
import time


@dataclass(frozen=True, slots=True)
class Output:
    """Everything `tool` shows: results on stdout; steps, progress and warnings on stderr."""

    def result(self, text: object = "", *, end: str = "\n") -> None:
        print(text, end=end, flush=True)

    def step(self, name: str) -> None:
        self.progress(f"== {name} {time.strftime('%H:%M:%S')}")

    def progress(self, text: object) -> None:
        print(text, file=sys.stderr, flush=True)

    def warning(self, text: object) -> None:
        print(text, file=sys.stderr, flush=True)

    def error(self, command: str, error: Exception) -> None:
        print(f"tool {command}: {error}", file=sys.stderr, flush=True)
