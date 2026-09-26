from collections.abc import Mapping
from dataclasses import dataclass, field, replace
import os
from pathlib import Path
import shlex
import shutil
import subprocess
import time

from tool.core.error import FailureError, MissingError
from tool.core.output import Output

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
        """Run a command to completion; a `tty` one (a dev server, a prompt) keeps the terminal."""
        command = self.argv(args)
        where = cwd or self.cwd
        environment = self.merge(self.env, env or {})
        if self.log is None and self.logs is not None and not tty:
            return self.quiet(command, where, environment, self.logs, check=check)
        self.say(f"$ {shlex.join(command)}  ({where})")
        if self.log is None:
            code = subprocess.run(
                command,
                cwd=where,
                env=environment,
                pass_fds=self.keep,
                check=False,
            ).returncode
        else:
            with self.log.open("a") as out:
                code = subprocess.run(
                    command,
                    cwd=where,
                    env=environment,
                    stdout=out,
                    stderr=subprocess.STDOUT,
                    pass_fds=self.keep,
                    check=False,
                ).returncode
        if check and code != 0:
            raise FailureError(what=f"`{shlex.join(command)}`", code=code)
        return code

    def quiet(
        self,
        command: list[str],
        where: Path,
        environment: Mapping[str, str],
        logs: Path,
        *,
        check: bool,
    ) -> int:
        label = self.label(command)
        logs.mkdir(parents=True, exist_ok=True)
        log = logs / f"{time.strftime('%Y%m%d-%H%M%S')}-{label.replace(' ', '-')[:60]}.log"
        self.output.running(label)
        started = time.monotonic()
        with log.open("w") as out:
            out.write(f"$ {shlex.join(command)}  ({where})\n")
            out.flush()
            code = subprocess.run(
                command,
                cwd=where,
                env=environment,
                stdout=out,
                stderr=subprocess.STDOUT,
                pass_fds=self.keep,
                check=False,
            ).returncode
        self.output.finished(label, ok=code == 0, seconds=time.monotonic() - started)
        if code != 0:
            self.output.excerpt(log)
            if check:
                raise FailureError(what=f"`{label}`", code=code)
        return code

    @staticmethod
    def label(command: list[str]) -> str:
        """Name a command by its program and its first few words that are not flags or paths."""
        words = [
            word
            for word in command[1:]
            if not word.startswith("-") and "/" not in word and "=" not in word
        ]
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
        return subprocess.run(
            self.argv(args),
            cwd=cwd or self.cwd,
            env=self.merge(self.env, env or {}),
            capture_output=True,
            text=True,
            pass_fds=self.keep,
            check=False,
        )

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
                stdin=subprocess.DEVNULL if piped else None,
                stdout=subprocess.PIPE if piped else out,
                stderr=out if piped else subprocess.STDOUT,
                pass_fds=self.keep,
                start_new_session=piped,
            )

    def succeeds(self, *args: Arg) -> bool:
        try:
            self.read(*args)
        except FailureError, OSError:
            return False
        return True
