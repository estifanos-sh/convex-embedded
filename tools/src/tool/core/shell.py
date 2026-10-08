from collections.abc import Mapping
import contextlib
from dataclasses import dataclass, field, replace
import os
from pathlib import Path
import shlex
import shutil
import signal
import subprocess
import time
from typing import IO, TYPE_CHECKING, Any, ClassVar

from tool.core.error import FailureError, MissingError
from tool.core.output import Output

if TYPE_CHECKING:
    from collections.abc import Iterable, Iterator

    from tool.core.cancel import Cancel
    from tool.core.meter import Meter
    from tool.core.task import Task

type Arg = str | Path
type Env = Mapping[str, str | None]
type Captured = subprocess.CompletedProcess[str]
type Process = subprocess.Popen[bytes]


@dataclass(frozen=True, slots=True)
class Shell:
    """Runs tools in a directory; with a `log`, their output goes to that file instead."""

    cwd: Path
    env: Mapping[str, str] = field(default_factory=lambda: dict(os.environ))
    log: Path | None = None
    # Descriptors every command inherits, such as the budget's build lock.
    keep: tuple[int, ...] = ()
    output: Output = field(default_factory=Output)
    # Where a command's output goes when no `log` is set: one line per command on the terminal, and
    # its whole output in a file shown only when it fails. `None` streams everything, as
    # TOOL_VERBOSE=1 asks.
    logs: Path | None = None
    # A run that stops at its first failure starts each command through this, which can stop them.
    cancel: Cancel | None = None
    # How often a metered run's log is read for progress.
    TICK: ClassVar[float] = 0.2

    @staticmethod
    def merge(base: Mapping[str, str], overrides: Env) -> dict[str, str]:
        """Return `base` with `overrides` applied; a `None` override unsets its variable."""
        merged = dict(base)
        for name, value in overrides.items():
            if value is None:
                merged.pop(name, None)
            else:
                merged[name] = value
        return merged

    def at(self, cwd: Path) -> Shell:
        return replace(self, cwd=cwd)

    def with_env(self, overrides: Env) -> Shell:
        return replace(self, env=self.merge(self.env, overrides))

    def logged(self, log: Path | None) -> Shell:
        return replace(self, log=log)

    def holding(self, descriptor: int) -> Shell:
        return replace(self, keep=(*self.keep, descriptor))

    def showing(self, output: Output) -> Shell:
        return replace(self, output=output)

    def cancelling(self, cancel: Cancel) -> Shell:
        return replace(self, cancel=cancel)

    def launch(
        self,
        command: list[str],
        where: Path,
        environment: Mapping[str, str],
        stdout: int | IO[Any],
        stderr: int | IO[Any],
    ) -> Process:
        """Start a process; under a `cancel`, in a process group of its own that it can stop."""

        def start() -> Process:
            return subprocess.Popen(
                command,
                cwd=where,
                env=environment,
                stdin=subprocess.DEVNULL,
                stdout=stdout,
                stderr=stderr,
                pass_fds=self.keep,
                process_group=None if self.cancel is None else 0,
            )

        return start() if self.cancel is None else self.cancel.start(start)

    def settle(self, process: Process) -> None:
        if self.cancel is not None:
            self.cancel.forget(process)

    @staticmethod
    def stop(processes: Iterable[Process], grace: float) -> None:
        """Terminate each process's group, and kill a group whose leader outlives `grace`."""
        running = list(processes)
        for process in running:
            with contextlib.suppress(ProcessLookupError, PermissionError):
                os.killpg(process.pid, signal.SIGTERM)
        for process in running:
            try:
                process.wait(timeout=grace)
            except subprocess.TimeoutExpired:
                with contextlib.suppress(ProcessLookupError, PermissionError):
                    os.killpg(process.pid, signal.SIGKILL)
                process.wait()

    @contextlib.contextmanager
    def waiting(self, message: str) -> Iterator[None]:
        """Show a wait on another process for as long as it lasts, and log it."""
        if self.log is not None:
            with self.log.open("a") as out:
                out.write(f"{message}\n")
        with self.output.wait(message):
            yield

    def say(self, message: str) -> None:
        if self.log is None:
            self.output.progress(message)
        else:
            with self.log.open("a") as out:
                out.write(f"{message}\n")

    def argv(self, args: tuple[Arg, ...]) -> list[str]:
        """Return `args` with the program resolved to an absolute path on this shell's PATH."""
        program, *rest = (str(arg) for arg in args)
        found = shutil.which(program, path=self.env.get("PATH"))
        if found is None:
            raise MissingError(what=f"`{program}` on PATH")
        return [found, *rest]

    def run(
        self,
        *args: Arg,
        cwd: Path | None = None,
        env: Env | None = None,
        check: bool = True,
        tty: bool = False,
        meter: Meter | None = None,
    ) -> int:
        """Run a command to completion; a `tty` one (a dev server, a prompt) keeps the terminal.

        Its output goes to this shell's `log`, else to a fresh file under `logs`, while one line
        (a spinner, then ✓ or ✕) stands for it; a `meter` counts the run's progress into that line.
        """
        command = self.argv(args)
        where = cwd or self.cwd
        environment = self.merge(self.env, env or {})
        if tty or (self.log is None and self.logs is None):
            self.output.close()
            self.say(f"$ {shlex.join(command)}  ({where})")
            code = subprocess.run(
                command,
                cwd=where,
                env=environment,
                pass_fds=self.keep,
                check=False,
            ).returncode
            what = f"`{shlex.join(command)}`"
        else:
            code = self.record(command, where, environment, meter)
            named = [Path(command[0]).name, *command[1:]]
            what = f"`{shlex.join(named)}`" if self.log else f"`{self.label(command)}`"
        if check and code != 0:
            raise FailureError(what=what, code=code)
        return code

    def record(
        self,
        command: list[str],
        where: Path,
        environment: Mapping[str, str],
        meter: Meter | None,
    ) -> int:
        label = self.label(command)
        log = self.log or self.fresh(label)
        task = self.output.start(label)
        code = -1
        try:
            with log.open("a") as out:
                out.write(f"$ {shlex.join(command)}  ({where})\n")
                out.flush()
                offset = out.tell()
                # A logged command never reads the terminal: a prompt it shows lands in its log,
                # where nobody answers it (`convex dev` asks about AI files when stdin is a TTY).
                process = self.launch(command, where, environment, out, subprocess.STDOUT)
                try:
                    code = self.follow(process, log, offset, task, meter)
                finally:
                    self.settle(process)
        finally:
            task.done(ok=code == 0)
        if code != 0:
            self.output.excerpt(label, log, f"{label} exited {code}")
        return code

    def fresh(self, label: str) -> Path:
        logs = self.logs or self.cwd
        logs.mkdir(parents=True, exist_ok=True)
        return logs / f"{time.strftime('%Y%m%d-%H%M%S')}-{label.replace(' ', '-')[:60]}.log"

    @staticmethod
    def follow(process: Process, log: Path, offset: int, task: Task, meter: Meter | None) -> int:
        """Wait for `process`, feeding each line it appends to `log` to `meter`."""
        if meter is None:
            return process.wait()
        with log.open("rb") as tail:
            tail.seek(offset)
            partial = b""
            while True:
                try:
                    code = process.wait(timeout=Shell.TICK)
                except subprocess.TimeoutExpired:
                    code = None
                *lines, partial = (partial + tail.read()).split(b"\n")
                for line in lines:
                    meter.feed(line.decode(errors="replace"))
                task.update(meter.text)
                if code is not None:
                    return code

    @staticmethod
    def label(command: list[str]) -> str:
        """Name a command by its program and its first few words that are not flags or paths.

        A word after a `--long` flag is that flag's value, and nothing after `--` names it.
        """
        words: list[str] = []
        previous = ""
        for word in command[1:]:
            if word == "--":
                break
            if not (
                word.startswith("-") or previous.startswith("--") or "/" in word or "=" in word
            ):
                words.append(word)
            previous = word
        return " ".join([Path(command[0]).name, *words[:3]])

    def read(
        self,
        *args: Arg,
        cwd: Path | None = None,
        env: Env | None = None,
        check: bool = True,
    ) -> str:
        result = self.capture(*args, cwd=cwd, env=env)
        if check and result.returncode != 0:
            raise FailureError(
                what=f"`{shlex.join(result.args)}`",
                code=result.returncode,
                detail=result.stderr.strip(),
            )
        return result.stdout

    def capture(self, *args: Arg, cwd: Path | None = None, env: Env | None = None) -> Captured:
        """Run a command to completion; return its exit code and both streams, however it exits."""
        command = self.argv(args)
        environment = self.merge(self.env, env or {})
        pipe = subprocess.PIPE
        process = self.launch(command, cwd or self.cwd, environment, pipe, pipe)
        try:
            stdout, stderr = process.communicate()
        finally:
            self.settle(process)
        return subprocess.CompletedProcess(
            command,
            process.returncode,
            stdout.decode(errors="replace"),
            stderr.decode(errors="replace"),
        )

    def raw(self, *args: Arg, cwd: Path | None = None) -> bytes:
        """Run a command that must succeed; return its standard output exactly as it wrote it."""
        command = self.argv(args)
        process = self.launch(command, cwd or self.cwd, self.env, subprocess.PIPE, subprocess.PIPE)
        try:
            stdout, stderr = process.communicate()
        finally:
            self.settle(process)
        if process.returncode != 0:
            raise FailureError(
                what=self.label(command),
                code=process.returncode,
                detail=stderr.decode(errors="replace").strip(),
            )
        return stdout

    def spawn(self, *args: Arg, log: Path, env: Env | None = None, piped: bool = False) -> Process:
        """Start a command without waiting for it, its output appended to `log`.

        A `piped` command keeps its stdout for the caller to read, logs only its stderr, and runs
        detached in its own session so it outlives this process.
        """
        with log.open("ab") as out:
            return subprocess.Popen(
                self.argv(args),
                cwd=self.cwd,
                env=self.merge(self.env, env or {}),
                stdin=subprocess.DEVNULL,
                stdout=subprocess.PIPE if piped else out,
                stderr=out if piped else subprocess.STDOUT,
                pass_fds=self.keep,
                start_new_session=piped,
            )

    def bounded(
        self,
        *args: Arg,
        timeout: float,
        log: Path,
        cwd: Path | None = None,
        env: Env | None = None,
    ) -> int | None:
        """Run a command to completion, its output in `log`; `None` once it outlives `timeout`.

        It runs in a process group of its own, which a timeout stops whole: a hang guard for one
        run of a suite, never a measurement.
        """
        with log.open("wb") as out:
            process = subprocess.Popen(
                self.argv(args),
                cwd=cwd or self.cwd,
                env=self.merge(self.env, env or {}),
                stdin=subprocess.DEVNULL,
                stdout=out,
                stderr=subprocess.STDOUT,
                pass_fds=self.keep,
                process_group=0,
            )
            try:
                return process.wait(timeout=timeout)
            except subprocess.TimeoutExpired:
                self.stop([process], grace=5.0)
                return None

    def succeeds(self, *args: Arg) -> bool:
        try:
            self.read(*args)
        except FailureError, OSError:
            return False
        return True
