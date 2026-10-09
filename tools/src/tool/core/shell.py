from collections.abc import Mapping
import contextlib
from dataclasses import dataclass, field, replace
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import time
from typing import TYPE_CHECKING

from tool.core.error import FailureError, MissingError
from tool.core.output import Output

if TYPE_CHECKING:
    from collections.abc import Iterator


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
    output: Output = field(default_factory=Output)
    # Where a command's output goes when no `log` is set: one line per command on the terminal, and
    # its whole output in a file shown only when it fails. `None` streams everything, as
    # TOOL_VERBOSE=1 asks.
    logs: Path | None = None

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

    def showing(self, output: Output) -> Shell:
        return replace(self, output=output)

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
    ) -> int:
        """Run a command to completion; a `tty` one (a dev server, a prompt) keeps the terminal.

        Its output goes to this shell's `log`, else to a fresh file under `logs`, while one line
        (a spinner, then ✓ or ✕) stands for it.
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
                check=False,
            ).returncode
            what = f"`{shlex.join(command)}`"
        else:
            code = self.record(command, where, environment)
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
    ) -> int:
        label = self.label(command)
        log = self.log or self.fresh(label)
        task = self.output.start(label)
        code = -1
        try:
            with log.open("a") as out:
                out.write(f"$ {shlex.join(command)}  ({where})\n")
                out.flush()
                # A logged command never reads the terminal: a prompt it shows lands in its log,
                # where nobody answers it (`convex dev` asks about AI files when stdin is a TTY).
                code = subprocess.run(
                    command,
                    cwd=where,
                    env=environment,
                    stdin=subprocess.DEVNULL,
                    stdout=out,
                    stderr=subprocess.STDOUT,
                    check=False,
                ).returncode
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
        check: bool = True,
    ) -> str:
        result = self.capture(*args, cwd=cwd)
        if check and result.returncode != 0:
            raise FailureError(
                what=f"`{shlex.join(result.args)}`",
                code=result.returncode,
                detail=result.stderr.strip(),
            )
        return result.stdout

    def capture(self, *args: Arg, cwd: Path | None = None) -> Captured:
        """Run a command to completion; return its exit code and both streams, however it exits."""
        return subprocess.run(
            self.argv(args),
            cwd=cwd or self.cwd,
            env=self.env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            check=False,
            text=True,
            errors="replace",
        )

    def raw(self, *args: Arg, cwd: Path | None = None) -> bytes:
        """Run a command that must succeed; return its standard output exactly as it wrote it."""
        command = self.argv(args)
        done = subprocess.run(
            command,
            cwd=cwd or self.cwd,
            env=self.env,
            stdin=subprocess.DEVNULL,
            capture_output=True,
            check=False,
        )
        if done.returncode != 0:
            raise FailureError(
                what=self.label(command),
                code=done.returncode,
                detail=done.stderr.decode(errors="replace").strip(),
            )
        return done.stdout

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
                start_new_session=piped,
            )

    def succeeds(self, *args: Arg) -> bool:
        try:
            self.read(*args)
        except FailureError, OSError:
            return False
        return True
