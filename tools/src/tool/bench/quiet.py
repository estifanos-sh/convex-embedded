from dataclasses import dataclass, field
import os
import re
import statistics
import threading
from typing import TYPE_CHECKING, ClassVar, Self

if TYPE_CHECKING:
    from types import TracebackType

    from tool.core.shell import Shell


@dataclass(frozen=True, slots=True)
class Verdict:
    """What ran beside one measured run: whether it was quiet, and what made it noisy."""

    samples: int
    # The CPU every process outside the race's own tree used, in percent of one core.
    median_cpu: float
    max_cpu: float
    heavy: tuple[str, ...]

    # Other work past this much of one core, at the median sample, skews a wall-clock run.
    BUSY: ClassVar[float] = 100.0

    @property
    def quiet(self) -> bool:
        return not self.heavy and self.median_cpu <= self.BUSY

    def encode(self) -> dict[str, object]:
        return {
            "quiet": self.quiet,
            "samples": self.samples,
            "medianCpu": round(self.median_cpu, 1),
            "maxCpu": round(self.max_cpu, 1),
            "heavy": list(self.heavy),
        }


@dataclass
class Monitor:
    """Samples the machine for as long as a run lasts, in a thread of its own.

    Each second it reads every process: a heavy one (a cargo, rustc, wasm-opt, vitest or
    Playwright) outside this process's own tree makes the run noisy, and so does other work using
    more than one core at the median sample. A run is judged by what ran beside it throughout,
    never only by what ran as it began or ended.
    """

    shell: Shell
    every: float = 1.0
    cpu: list[float] = field(default_factory=list)
    heavy: dict[str, None] = field(default_factory=dict)
    stop: threading.Event = field(default_factory=threading.Event)
    thread: threading.Thread | None = None

    HEAVY: ClassVar[re.Pattern[str]] = re.compile(
        r"(^|/)(cargo|rustc|wasm-opt)( |$)|vitest|playwright",
    )
    FIELDS: ClassVar[int] = 4

    def __enter__(self) -> Self:
        self.sample()
        self.thread = threading.Thread(target=self.loop, name="bench-monitor", daemon=True)
        self.thread.start()
        return self

    def __exit__(
        self,
        kind: type[BaseException] | None,
        error: BaseException | None,
        trace: TracebackType | None,
    ) -> None:
        self.stop.set()
        if self.thread is not None:
            self.thread.join()
        self.sample()

    @property
    def verdict(self) -> Verdict:
        cpu = self.cpu or [0.0]
        return Verdict(len(self.cpu), statistics.median(cpu), max(cpu), tuple(self.heavy))

    def loop(self) -> None:
        while not self.stop.wait(self.every):
            self.sample()

    def sample(self) -> None:
        """Read every process once: the others' summed CPU, and each heavy one's command."""
        listed = self.shell.read("ps", "-Ao", "pid=,ppid=,pcpu=,command=", check=False)
        parents: dict[int, int] = {}
        rows: dict[int, tuple[float, str]] = {}
        for line in listed.splitlines():
            fields = line.split(None, self.FIELDS - 1)
            if len(fields) == self.FIELDS and fields[0].isdigit() and fields[1].isdigit():
                parents[int(fields[0])] = int(fields[1])
                rows[int(fields[0])] = (self.percent(fields[2]), fields[3])
        ours = self.tree(parents)
        others = {pid: row for pid, row in rows.items() if pid not in ours}
        self.cpu.append(sum(cpu for cpu, _ in others.values()))
        for pid, (_, command) in sorted(others.items()):
            # A browser's crash handler outlives its parent and idles; it is no load.
            if self.HEAVY.search(command) and "crashpad_handler" not in command:
                self.heavy.setdefault(f"{pid} {command[:160]}")

    @staticmethod
    def percent(text: str) -> float:
        try:
            return float(text)
        except ValueError:
            return 0.0

    @staticmethod
    def tree(parents: dict[int, int]) -> set[int]:
        """Return this process and every process descended from it."""
        ours = {os.getpid()}
        grown = True
        while grown:
            children = {pid for pid, parent in parents.items() if parent in ours} - ours
            ours |= children
            grown = bool(children)
        return ours
