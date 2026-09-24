import os
import shlex
import subprocess
import sys
from collections.abc import Mapping
from dataclasses import dataclass, field, replace
from pathlib import Path

type Arg = str | Path
type Env = Mapping[str, str | None]


class Failure(Exception):
    """A step that cannot continue; the CLI prints it and exits non-zero."""


def _environment(base: Mapping[str, str], overrides: Env) -> dict[str, str]:
    merged = dict(base)
    for name, value in overrides.items():
        if value is None:
            merged.pop(name, None)
        else:
            merged[name] = value
    return merged


@dataclass(frozen=True)
class Shell:
    """Runs tools in a directory; with a `log`, their output goes to that file instead."""

    cwd: Path
    env: Mapping[str, str] = field(default_factory=lambda: dict(os.environ))
    log: Path | None = None
    # Descriptors every command inherits, such as the budget's build lock.
    keep: tuple[int, ...] = ()

    def at(self, cwd: Path) -> Shell:
        return replace(self, cwd=cwd)

    def with_env(self, overrides: Env) -> Shell:
        return replace(self, env=_environment(self.env, overrides))

    def logged(self, log: Path | None) -> Shell:
        return replace(self, log=log)

    def holding(self, descriptor: int) -> Shell:
        return replace(self, keep=(*self.keep, descriptor))

    def say(self, message: str) -> None:
        if self.log is None:
            print(message, file=sys.stderr, flush=True)
        else:
            with self.log.open("a") as out:
                out.write(f"{message}\n")

    def run(
        self, *args: Arg, cwd: Path | None = None, env: Env | None = None, check: bool = True
    ) -> int:
        command = [str(arg) for arg in args]
        where = cwd or self.cwd
        self.say(f"$ {shlex.join(command)}  ({where})")
        environment = _environment(self.env, env or {})
        if self.log is None:
            code = subprocess.run(
                command, cwd=where, env=environment, pass_fds=self.keep, check=False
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
            raise Failure(f"`{shlex.join(command)}` exited {code}")
        return code

    def read(
        self, *args: Arg, cwd: Path | None = None, env: Env | None = None, check: bool = True
    ) -> str:
        command = [str(arg) for arg in args]
        result = subprocess.run(
            command,
            cwd=cwd or self.cwd,
            env=_environment(self.env, env or {}),
            capture_output=True,
            text=True,
            pass_fds=self.keep,
            check=False,
        )
        if check and result.returncode != 0:
            raise Failure(
                f"`{shlex.join(command)}` exited {result.returncode}: {result.stderr.strip()}"
            )
        return result.stdout

    def succeeds(self, *args: Arg) -> bool:
        try:
            self.read(*args)
        except Failure, OSError:
            return False
        return True
