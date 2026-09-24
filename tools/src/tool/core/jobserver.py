"""The machine's one GNU make jobserver, which every build `tool` runs draws its jobs from.

It is a named FIFO (`--jobserver-auth=fifo:<path>`, GNU make 4.4's form, which cargo reads since
rust-lang/cargo#11767) holding `tokens` bytes. Cargo, rustc's codegen threads, build scripts and the
`cc` crate each run a job only while they hold a token, so every build on the machine together runs
at most `tokens` jobs. Cargo reads an inherited jobserver only when neither `-j` nor `build.jobs` is
set, so a build under it never sets them. A process handed a jobserver runs one job on an implicit
token; `tool` takes a token before it starts cargo and returns it after, so that job counts too.

A FIFO keeps its bytes only while some descriptor holds it open, so one detached owner
(`python -m tool.core.jobserver`, holding `owner.lock`) keeps it and exits after `IDLE` seconds with
no build. Tokens a killed process held are lost from the FIFO; whenever no build runs (no process
holds `users.lock`, which every build and its descendants inherit), the owner drains the FIFO and
refills it to exactly `tokens`.
"""

import contextlib
import os
import select
import subprocess
import sys
import time
from collections.abc import Iterator
from dataclasses import dataclass
from pathlib import Path

from tool.core.lock import Lock
from tool.core.shell import Shell

IDLE = 600.0
TOKEN = b"+"


@dataclass(frozen=True)
class Owner:
    pid: int
    tokens: int


@dataclass(frozen=True)
class Jobserver:
    directory: Path
    tokens: int

    @classmethod
    def open(cls, directory: Path, tokens: int) -> Jobserver:
        directory.mkdir(parents=True, exist_ok=True)
        return cls(directory, tokens)

    @property
    def fifo(self) -> Path:
        return self.directory / "jobserver.fifo"

    @property
    def owner(self) -> Owner | None:
        """The process serving the FIFO, or `None` when none does."""
        fields = Lock.holder(self.directory / "owner.lock")
        if fields is None:
            return None
        pid, tokens = fields.get("pid", 0), fields.get("tokens", 0)
        return Owner(pid if isinstance(pid, int) else 0, tokens if isinstance(tokens, int) else 0)

    def serve(self) -> None:
        """Owns the FIFO: fills it, refills it while no build runs, and exits once idle."""
        owner = Lock.open(self.directory / "owner.lock", block=False)
        if owner is None:
            print("ready", flush=True)
            return
        owner.write({"pid": os.getpid(), "tokens": self.tokens})
        self.fifo.unlink(missing_ok=True)
        os.mkfifo(self.fifo, 0o600)
        pipe = os.open(self.fifo, os.O_RDWR | os.O_NONBLOCK)
        os.write(pipe, TOKEN * self.tokens)
        print("ready", flush=True)
        sys.stdout.close()
        idle_since = time.monotonic()
        while True:
            time.sleep(1.0)
            users = Lock.open(self.directory / "users.lock", block=False)
            if users is None:
                idle_since = time.monotonic()
                continue
            if time.monotonic() - idle_since > IDLE:
                # Exiting with `users.lock` held: a build that starts now waits on it, then finds
                # no owner and starts the next one.
                return
            with contextlib.suppress(BlockingIOError):
                while os.read(pipe, 4096):
                    pass
            os.write(pipe, TOKEN * self.tokens)
            users.close()

    def _start(self) -> None:
        start = Lock.open(self.directory / "start.lock")
        if start is None:
            raise AssertionError("a blocking flock returned without the lock")
        try:
            if self.owner is not None and self.fifo.is_fifo():
                return
            log = self.directory / "owner.log"
            with log.open("a") as errors:
                daemon = subprocess.Popen(
                    [sys.executable, "-m", "tool.core.jobserver"],
                    env={
                        **os.environ,
                        "CONVEX_EMBEDDED_BUDGET_DIR": str(self.directory),
                        "CONVEX_EMBEDDED_BUDGET_TOKENS": str(self.tokens),
                    },
                    stdin=subprocess.DEVNULL,
                    stdout=subprocess.PIPE,
                    stderr=errors,
                    start_new_session=True,
                )
            if daemon.stdout is None or daemon.stdout.readline().strip() != b"ready":
                raise RuntimeError(f"the jobserver owner did not start; see {log}")
            daemon.stdout.close()
        finally:
            start.close()

    @contextlib.contextmanager
    def acquire(self, shell: Shell, what: str = "this build") -> Iterator[Shell]:
        """A shell whose cargo draws its jobs from the jobserver, holding one token."""
        if str(self.fifo) in shell.env.get("MAKEFLAGS", ""):
            yield shell
            return
        pipe: int | None = None
        users: Lock | None = None
        try:
            announced = False
            while True:
                # A waiting build must not hold `users.lock`, or a pool that lost every token to
                # killed builds would never be refilled.
                users = Lock.open(self.directory / "users.lock", shared=True)
                if users is None:
                    raise AssertionError("a blocking flock returned without the lock")
                self._start()
                if pipe is None:
                    pipe = os.open(self.fifo, os.O_RDWR | os.O_NONBLOCK)
                with contextlib.suppress(BlockingIOError):
                    if os.read(pipe, 1):
                        break
                users.close()
                users = None
                if not announced:
                    shell.say(f"budget: {what} waits for one of {self.tokens} jobserver tokens")
                    announced = True
                select.select([pipe], [], [], 1.0)
            try:
                yield shell.holding(users.descriptor).with_env(
                    {
                        "MAKEFLAGS": f"-j --jobserver-auth=fifo:{self.fifo}",
                        "CARGO_MAKEFLAGS": None,
                        "CARGO_BUILD_JOBS": None,
                    }
                )
            finally:
                os.write(pipe, TOKEN)
        finally:
            if pipe is not None:
                os.close(pipe)
            if users is not None:
                users.close()


if __name__ == "__main__":
    Jobserver.open(
        Path(os.environ["CONVEX_EMBEDDED_BUDGET_DIR"]),
        int(os.environ["CONVEX_EMBEDDED_BUDGET_TOKENS"]),
    ).serve()
