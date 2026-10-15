from dataclasses import dataclass, field
import os
from pathlib import PurePosixPath
import re
import shlex
import statistics
import sys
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


@dataclass(frozen=True, slots=True)
class Process:
    """One process as `ps` lists it: its parent, its CPU, its executable and its arguments."""

    parent: int
    cpu: float
    executable: str
    arguments: tuple[str, ...]

    # A script host runs the program its first operand names.
    HOSTS: ClassVar[frozenset[str]] = frozenset({"node", "bun", "deno"})
    TOOLS: ClassVar[frozenset[str]] = frozenset({"cargo", "rustc", "wasm-opt"})
    # Matched against the npm package a program belongs to, never a pnpm store directory, whose
    # name lists the package's peers (`vite-plus@1.0.0_..._vitest@5.0.2`).
    RUNNERS: ClassVar[re.Pattern[str]] = re.compile(
        r"(@vitest/.+|vitest|@playwright/.+|playwright(-core)?)",
    )
    # Where Playwright installs the browsers it launches, each run's WebKit services included.
    BROWSERS: ClassVar[str] = "ms-playwright"

    @property
    def program(self) -> PurePosixPath:
        """Return the file this process runs: a script host's script, else its executable."""
        if PurePosixPath(self.executable).name in self.HOSTS:
            for argument in self.arguments:
                if not argument.startswith("-"):
                    return PurePosixPath(argument)
        return PurePosixPath(self.executable)

    @property
    def heavy(self) -> bool:
        """Whether it is a build, a test runner or a browser, judged by the file it runs alone."""
        program = self.program
        # A browser's crash handler outlives its parent and idles; it is no load.
        if "crashpad_handler" in program.name:
            return False
        parts = program.parts
        if "node_modules" in parts:
            package = parts[len(parts) - parts[::-1].index("node_modules") :]
            scoped = bool(package) and package[0].startswith("@")
            return bool(self.RUNNERS.fullmatch("/".join(package[: 2 if scoped else 1])))
        return program.name in self.TOOLS or self.BROWSERS in parts


@dataclass
class Monitor:
    """Samples the machine for as long as a run lasts, in a thread of its own.

    Each second it reads every process: a heavy one (a cargo, rustc, wasm-opt, vitest or
    Playwright, by the file it runs) outside the race's own processes makes the run noisy, and so
    does other work using more than one core at the median sample. A run is judged by what ran
    beside it throughout, never only by what ran as it began or ended.

    The race's processes are this one and its descendants, and on macOS every XPC service launchd
    started for one of them: WebKit's GPU, WebContent and Networking processes are children of
    launchd, recorded in the pid domain of the browser that asked for them. A process once seen
    as the race's stays the race's while it runs the same executable, so a service its browser
    leaves exiting as the run ends is still the race's, in this run and in those after it that
    share its `ours`; so is one launchd already dropped as it exits (`retiring`).
    """

    shell: Shell
    every: float = 1.0
    cpu: list[float] = field(default_factory=list)
    heavy: dict[str, None] = field(default_factory=dict)
    ours: dict[int, str] = field(default_factory=dict)
    stop: threading.Event = field(default_factory=threading.Event)
    thread: threading.Thread | None = None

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
        processes = self.processes()
        ours = self.tree(processes)
        self.ours.update((pid, processes[pid].executable) for pid in ours)
        others = {pid: process for pid, process in processes.items() if pid not in ours}
        self.cpu.append(sum(process.cpu for process in others.values()))
        for pid, process in sorted(others.items()):
            if process.heavy:
                command = shlex.join((process.executable, *process.arguments))
                self.heavy.setdefault(f"{pid} {command[:160]}")

    def processes(self) -> dict[int, Process]:
        """List every process: `comm` is its executable's path, `args` its whole command line."""
        listed = self.shell.read("ps", "-Ao", "pid=,ppid=,pcpu=,comm=", check=False)
        commands: dict[int, str] = {}
        for line in self.shell.read("ps", "-Ao", "pid=,args=", check=False).splitlines():
            pid, _, command = line.strip().partition(" ")
            if pid.isdigit():
                commands[int(pid)] = command.strip()
        processes: dict[int, Process] = {}
        for line in listed.splitlines():
            fields = line.split(None, self.FIELDS - 1)
            if len(fields) == self.FIELDS and fields[0].isdigit() and fields[1].isdigit():
                pid, executable = int(fields[0]), fields[3]
                command = commands.get(pid, executable)
                rest = command.removeprefix(executable)
                arguments = rest.split()
                # argv[0] is whatever name the process was started by, and `comm` is the
                # executable's path on macOS but only its name on Linux.
                if rest == command:
                    words = command.split()
                    arguments = words[1:]
                    if "/" not in executable and words:
                        executable = words[0]
                processes[pid] = Process(
                    int(fields[1]),
                    self.percent(fields[2]),
                    executable,
                    tuple(arguments),
                )
        return processes

    @staticmethod
    def percent(text: str) -> float:
        try:
            return float(text)
        except ValueError:
            return 0.0

    def tree(self, processes: dict[int, Process]) -> set[int]:
        """Return the race's processes: this one, those it started, and their XPC services."""
        ours = {os.getpid()} | {
            pid
            for pid, executable in self.ours.items()
            if pid in processes and processes[pid].executable == executable
        }
        hosts: dict[int, set[int]] = {}
        grown = True
        while grown:
            children = {pid for pid, process in processes.items() if process.parent in ours}
            for host in ours - hosts.keys():
                hosts[host] = self.services(host) & processes.keys()
                children |= hosts[host]
            grown = bool(children - ours)
            ours |= children
        return ours | self.retiring(processes, ours, hosts)

    def retiring(
        self,
        processes: dict[int, Process],
        ours: set[int],
        hosts: dict[int, set[int]],
    ) -> set[int]:
        """Return the services the race's hosts are retiring, which launchd lists no longer.

        WebKit swaps a page's first WebContent process for another as it navigates, and launchd
        drops the first from its host's domain while it is still exiting. Such a process runs the
        executable of one of the race's heavy services, and no other host of the same executable
        lists it; one that such a foreign host lists is that host's.
        """
        heavy = {
            host: {pid for pid in pids if processes[pid].heavy} for host, pids in hosts.items()
        }
        served = {processes[pid].executable for pids in heavy.values() for pid in pids}
        if not served:
            return set()
        ran = {processes[host].executable for host, pids in heavy.items() if pids}
        foreign = set[int]().union(
            *(
                self.services(pid)
                for pid, process in processes.items()
                if pid not in ours and process.executable in ran
            ),
        )
        return {
            pid
            for pid, process in processes.items()
            if pid not in ours | foreign and process.parent == 1 and process.executable in served
        }

    def services(self, host: int) -> set[int]:
        """Return the running XPC services launchd started in `host`'s pid domain."""
        if sys.platform != "darwin":
            return set()
        printed = self.shell.read("launchctl", "print", f"pid/{host}", check=False)
        _, _, rest = printed.partition("\n\tservices = {\n")
        block, _, _ = rest.partition("\n\t}")
        running = (line.split(None, 1)[0] for line in block.splitlines() if line.strip())
        return {int(pid) for pid in running if pid.isdigit() and pid != "0"}
