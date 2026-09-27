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

Each build that holds a token names itself in a `builds/<pid>-<n>.lock` its descendants inherit, so
a wait for tokens can say which builds hold them.
"""

import contextlib
from dataclasses import dataclass
import os
from pathlib import Path
import select
import sys
import threading
import time
from typing import TYPE_CHECKING

from tool.core.error import FailureError, RefusalError
from tool.core.lock import Lock
from tool.core.output import Output
from tool.core.quiet import Quiet
from tool.core.shell import Shell

if TYPE_CHECKING:
    from collections.abc import Iterator


IDLE = 600.0
TOKEN = b"+"
# Long enough for the owner, which looks once a second, to refill tokens killed builds took.
REFILL = 2.0


@dataclass(frozen=True, slots=True)
class Owner:
    pid: int
    tokens: int


@dataclass(frozen=True, slots=True)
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
    def builds(self) -> str:
        """Name each build holding tokens right now, or an empty string when none does."""
        named: list[str] = []
        for path in sorted((self.directory / "builds").glob("*.lock")):
            fields = Lock.holder(path)
            if fields is None:
                path.unlink(missing_ok=True)
                continue
            lane, command = fields.get("lane", "?"), fields.get("command", "?")
            named.append(f"{lane} `{command}` (pid {fields.get('pid', '?')})")
        return "; ".join(named)

    def claim(self, shell: Shell, what: str) -> Lock:
        """Name this build as a token holder until the returned lock and its inheritors close."""
        builds = self.directory / "builds"
        builds.mkdir(exist_ok=True)
        claim = Lock.open(builds / f"{os.getpid()}-{threading.get_ident()}-{time.time_ns()}.lock")
        claim.write(
            {
                "pid": os.getpid(),
                "lane": shell.env.get("CONVEX_EMBEDDED_BUDGET_LANE") or shell.cwd.name,
                "command": shell.env.get("CONVEX_EMBEDDED_BUDGET_COMMAND")
                or " ".join(sys.argv[1:])
                or what,
            },
        )
        return claim

    @property
    def owner(self) -> Owner | None:
        """Return the process serving the FIFO, or `None` when none does."""
        fields = Lock.holder(self.directory / "owner.lock")
        if fields is None:
            return None
        pid, tokens = fields.get("pid", 0), fields.get("tokens", 0)
        return Owner(pid if isinstance(pid, int) else 0, tokens if isinstance(tokens, int) else 0)

    def serve(self) -> None:
        """Own the FIFO: fill it, refill it while no build runs, and exit once idle."""
        owner = Lock.open(self.directory / "owner.lock", block=False)
        if owner is None:
            Output().result("ready")
            return
        owner.write({"pid": os.getpid(), "tokens": self.tokens})
        self.fifo.unlink(missing_ok=True)
        os.mkfifo(self.fifo, 0o600)
        pipe = os.open(self.fifo, os.O_RDWR | os.O_NONBLOCK)
        os.write(pipe, TOKEN * self.tokens)
        Output().result("ready")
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
        try:
            if self.owner is not None and self.fifo.is_fifo():
                return
            log = self.directory / "owner.log"
            daemon = Shell(Path.cwd(), dict(os.environ)).spawn(
                sys.executable,
                "-m",
                "tool.core.jobserver",
                log=log,
                env={
                    "CONVEX_EMBEDDED_BUDGET_DIR": str(self.directory),
                    "CONVEX_EMBEDDED_BUDGET_TOKENS": str(self.tokens),
                },
                piped=True,
            )
            if daemon.stdout is None or daemon.stdout.readline().strip() != b"ready":
                raise FailureError(what="starting the jobserver owner", detail=f"see {log}")
            daemon.stdout.close()
        finally:
            start.close()

    @contextlib.contextmanager
    def acquire(self, shell: Shell, what: str = "this build") -> Iterator[Shell]:
        """Yield a shell whose cargo draws its jobs from the jobserver, holding one token."""
        if str(self.fifo) in shell.env.get("MAKEFLAGS", ""):
            yield shell
            return
        pipe: int | None = None
        users: Lock | None = None
        try:
            with contextlib.ExitStack() as waits:
                announced = False
                while True:
                    # A waiting build must not hold `users.lock`, or a pool that lost every token to
                    # killed builds would never be refilled.
                    users = Lock.open(self.directory / "users.lock", shared=True)
                    self._start()
                    pipe = os.open(self.fifo, os.O_RDWR | os.O_NONBLOCK) if pipe is None else pipe
                    with contextlib.suppress(BlockingIOError):
                        if os.read(pipe, 1):
                            break
                    users.close()
                    users = None
                    if not announced:
                        waits.enter_context(
                            shell.waiting(
                                f"budget: {what} waits for one of {self.tokens} jobserver tokens",
                            ),
                        )
                        announced = True
                    select.select([pipe], [], [], 1.0)
            with self._built(shell.holding(users.descriptor), pipe, what) as built:
                yield built
        finally:
            if pipe is not None:
                os.close(pipe)
            if users is not None:
                users.close()

    @contextlib.contextmanager
    def _built(self, shell: Shell, pipe: int, what: str) -> Iterator[Shell]:
        """Yield the build's shell while it holds the token it took from `pipe`, then return it."""
        claim = self.claim(shell, what)
        try:
            yield shell.holding(claim.descriptor).with_env(
                {
                    "MAKEFLAGS": f"-j --jobserver-auth=fifo:{self.fifo}",
                    "CARGO_MAKEFLAGS": None,
                    "CARGO_BUILD_JOBS": None,
                },
            )
        finally:
            os.write(pipe, TOKEN)
            claim.path.unlink(missing_ok=True)
            claim.close()

    @contextlib.contextmanager
    def drain(
        self,
        shell: Shell,
        what: str,
        *,
        patience: float,
        record: Path | None = None,
    ) -> Iterator[Shell]:
        """Hold every token, so no build on the machine runs a job, or refuse.

        Tokens running builds hold come back as their jobs end, and the wait names those builds. A
        token a killed build took comes back only when no build runs, so while no live build holds
        one, the drain hands back what it holds and steps aside for the owner to refill. A drain
        that has not every token after `patience` seconds refuses rather than measure beside a
        build. With `record`, it writes how quiet the machine was (`Quiet`) as it ends.
        """
        pipe: int | None = None
        users: Lock | None = None
        held = 0
        try:
            self._start()
            pipe = os.open(self.fifo, os.O_RDWR | os.O_NONBLOCK)
            held, users = self._collect(shell, what, pipe, patience)
            start = Quiet.seen(shell)
            try:
                yield shell.with_env({"MAKEFLAGS": f"-j --jobserver-auth=fifo:{self.fifo}"})
            finally:
                if record is not None:
                    with contextlib.suppress(BlockingIOError):
                        held += len(os.read(pipe, self.tokens))
                    others = tuple(dict.fromkeys((*start, *Quiet.seen(shell))))
                    record.write_text(Quiet(self.tokens, self.tokens, held, others).encode())
        finally:
            if pipe is not None:
                if held:
                    os.write(pipe, TOKEN * held)
                os.close(pipe)
            if users is not None:
                users.close()

    def _collect(self, shell: Shell, what: str, pipe: int, patience: float) -> tuple[int, Lock]:
        """Take every token from `pipe`, holding `users.lock` shared; return what it holds.

        A process killed meanwhile loses what it took, which the owner refills once no build runs.
        """
        deadline = time.monotonic() + patience
        held = 0
        announced = False
        with contextlib.ExitStack() as waits:
            while True:
                users = Lock.open(self.directory / "users.lock", shared=True)
                while True:
                    with contextlib.suppress(BlockingIOError):
                        held += len(os.read(pipe, self.tokens - held))
                    if held == self.tokens:
                        return held, users
                    builds = self.builds
                    if not announced:
                        announced = True
                        waits.enter_context(
                            shell.waiting(
                                f"budget: {what} waits for {self.tokens - held} of {self.tokens} "
                                f"jobserver tokens, held by {builds or 'no running build'}",
                            ),
                        )
                    if time.monotonic() >= deadline or not builds:
                        break
                    select.select([pipe], [], [], 1.0)
                os.write(pipe, TOKEN * held)
                users.close()
                if time.monotonic() >= deadline:
                    raise self._refusal(what, held, patience, builds)
                # No live build holds the missing tokens: a killed one took them, and the owner
                # refills the pool only while no process holds `users.lock`.
                held = 0
                time.sleep(REFILL)

    def _refusal(self, what: str, held: int, patience: float, builds: str) -> RefusalError:
        return RefusalError(
            action=f"start {what}",
            reason=(
                f"{self.tokens - held} of {self.tokens} jobserver tokens are still held after "
                f"{patience:.0f} s by {builds or 'no running build (a killed build took them)'}"
            ),
            fix="let those builds finish, or stop them, and run it again",
        )


if __name__ == "__main__":
    Jobserver.open(
        Path(os.environ["CONVEX_EMBEDDED_BUDGET_DIR"]),
        int(os.environ["CONVEX_EMBEDDED_BUDGET_TOKENS"]),
    ).serve()
