"""The machine budget, which every `tool` process on this machine, from any lane, shares.

Builds draw their jobs from its `Jobserver`. Work that does not speak the jobserver (nextest's test
threads, vitest's workers, cargo-mutants' copies, fuzzing) takes a slot instead: a `Lock` on
`slot-<n>.lock` sized `cores`, which the kernel drops when its holder exits, crashes or is killed.
A step asking for several slots takes those free when it asks, at least one, and runs narrower
when fewer are free: a step waiting to collect slots others hold would hold back every step behind
it for as long as those holders run, so no step but `exclusive` waits for more than one slot.
`gate.lock` keeps `exclusive`, the one hold that needs every slot, from being starved: it holds the
gate exclusively while it collects them, and every other step takes it shared while it tries them.
"""

import contextlib
from dataclasses import dataclass, replace
import os
from pathlib import Path
import sys
import time
import tomllib
from typing import TYPE_CHECKING

from tool.core.error import RefusalError
from tool.core.jobserver import Jobserver
from tool.core.lock import Lock

if TYPE_CHECKING:
    from collections.abc import Callable, Iterator, Mapping, Sequence
    from contextlib import ExitStack

    from tool.core.shell import Shell

# Set in the environment of whatever runs under a slot, child `tool` processes included, so a step
# nested in a leased one runs inside that lease instead of waiting on the budget it holds.
LEASE = "CONVEX_EMBEDDED_BUDGET_LEASE"
COMMAND = "CONVEX_EMBEDDED_BUDGET_COMMAND"
# Set by `tool land` for its children: their steps may take the slots reserved for landings.
LANDING = "CONVEX_EMBEDDED_LANDING"
POLL = 0.25
# How long an exclusive hold waits for tokens builds still hold before it refuses to measure: a
# release build or a mutant's rebuild ends well within it.
PATIENCE = 1200.0


@dataclass(frozen=True, slots=True)
class Lease:
    """The cores a step's slots grant it."""

    cores: int

    @classmethod
    def decode(cls, env: Mapping[str, str]) -> Lease | None:
        value = env.get(LEASE, "")
        return cls(int(value)) if value.isdigit() and int(value) > 0 else None


@dataclass(frozen=True, slots=True)
class Holder:
    slot: int
    pid: int
    lane: str
    command: str
    since: float

    @classmethod
    def decode(cls, slot: int, fields: Mapping[str, object]) -> Holder:
        pid, since = fields.get("pid"), fields.get("since")
        return cls(
            slot,
            pid if isinstance(pid, int) else 0,
            str(fields.get("lane", "?")),
            str(fields.get("command", "?")),
            float(since) if isinstance(since, int | float) else 0.0,
        )

    def verified(self, owners: Sequence[tuple[int, str]]) -> Holder:
        """Return this holder as the processes with its slot open confirm or correct it.

        With no process listed (no `lsof`, or one it cannot see), a live recorded pid stands.
        """
        alive = self.pid > 0 and self.running(self.pid)
        if alive and (not owners or any(pid == self.pid for pid, _ in owners)):
            return self
        reason = f"recorded pid {self.pid} " + ("no longer holds it" if alive else "exited")
        if not owners:
            return replace(self, lane="unknown holder", command=reason)
        pid, command = owners[0]
        return replace(self, pid=pid, lane="unknown holder", command=f"{command}; {reason}")

    @staticmethod
    def running(pid: int) -> bool:
        try:
            os.kill(pid, 0)
        except ProcessLookupError:
            return False
        except PermissionError:
            return True
        return True


@dataclass(frozen=True, slots=True)
class Budget:
    directory: Path
    slots: int
    cores: int
    jobserver: Jobserver
    # Slots past `slots` that only a landing takes, ahead of the shared ones, so lane work holding
    # every shared slot never delays a landing.
    reserved: int = 2

    @classmethod
    def open(cls, env: Mapping[str, str]) -> Budget:
        """Open the budget `CONVEX_EMBEDDED_BUDGET_{DIR,SLOTS,CORES,TOKENS}` sets.

        A variable that is unset falls back to the budget's `config.toml`.
        """
        cache = Path(env.get("XDG_CACHE_HOME") or Path.home() / ".cache")
        directory = Path(env.get("CONVEX_EMBEDDED_BUDGET_DIR") or cache / "convex-embedded/budget")
        directory.mkdir(parents=True, exist_ok=True)
        config: dict[str, object] = {}
        with contextlib.suppress(OSError, tomllib.TOMLDecodeError):
            config = tomllib.loads((directory / "config.toml").read_text())

        def setting(name: str, default: int) -> int:
            value = env.get(f"CONVEX_EMBEDDED_BUDGET_{name.upper()}") or config.get(name)
            try:
                number = int(str(value))
            except ValueError:
                return default
            return number if number > 0 else default

        machine = os.cpu_count() or 1
        slots = setting("slots", 3)
        return cls(
            directory,
            slots,
            setting("cores", max(1, machine // slots)),
            Jobserver.open(directory, setting("tokens", machine)),
            setting("reserved", 2),
        )

    def _path(self, slot: int) -> Path:
        return self.directory / f"slot-{slot}.lock"

    def _waiting(self, shell: Shell, what: str, waits: ExitStack) -> Callable[[], None]:
        """Return a callback showing what `what` waits for, until `waits` ends."""
        said: list[bool] = []

        def wait() -> None:
            if said:
                return
            said.append(True)
            held = self.held(shell)
            waits.enter_context(
                shell.waiting(f"budget: {what} waits for {held or 'a step taking every slot'}"),
            )

        return wait

    @property
    def gate(self) -> Path:
        return self.directory / "gate.lock"

    @contextlib.contextmanager
    def _gate(
        self,
        wait: Callable[[], None],
        *,
        shared: bool,
        record: Mapping[str, object] | None = None,
    ) -> Iterator[None]:
        lock = Lock.open(self.gate, shared=shared, block=False)
        if lock is None:
            wait()
            lock = Lock.open(self.gate, shared=shared)
        try:
            # An exclusive holder names itself, so a step waiting on the gate can say for whom.
            if not shared and record is not None:
                lock.write({**record, "since": time.time()})
            yield
        finally:
            lock.close()

    def _take(self, slot: int, record: Mapping[str, object]) -> Lock | None:
        """Take `slot` if it is free, and name its holder at once.

        `exclusive` holds each slot it collects for as long as it waits for the rest; until it
        writes its own, a slot's file still names whoever held it last.
        """
        lock = Lock.open(self._path(slot), block=False)
        if lock is not None:
            lock.write({"slot": slot, **record, "since": time.time()})
        return lock

    def candidates(self, env: Mapping[str, str]) -> list[int]:
        """Return the slots a process with `env` may take, in the order it tries them."""
        shared = list(range(self.slots))
        if env.get(LANDING):
            return [*range(self.slots, self.slots + self.reserved), *shared]
        return shared

    def _free(
        self,
        wait: Callable[[], None],
        count: int,
        record: Mapping[str, object],
        candidates: list[int],
    ) -> dict[int, Lock]:
        """Take up to `count` of the slots free now, waiting only while none is.

        Reserved slots are taken outside the gate: it only keeps `exclusive` from being starved of
        the shared slots, so a landing never waits behind it for a slot no lane may take.
        """
        reserved = [slot for slot in candidates if slot >= self.slots]
        shared = [slot for slot in candidates if slot < self.slots]
        while True:
            locks = self._take_free(reserved, count, record, {})
            if len(locks) < count and shared:
                with self._gate(wait, shared=True):
                    locks = self._take_free(shared, count, record, locks)
            if locks:
                return locks
            wait()
            time.sleep(POLL)

    def _take_free(
        self,
        candidates: list[int],
        count: int,
        record: Mapping[str, object],
        locks: dict[int, Lock],
    ) -> dict[int, Lock]:
        for slot in candidates:
            if len(locks) == count:
                break
            lock = self._take(slot, record)
            if lock is not None:
                locks[slot] = lock
        return locks

    def _all(
        self,
        wait: Callable[[], None],
        record: Mapping[str, object],
        candidates: list[int],
    ) -> dict[int, Lock]:
        """Collect every slot in `candidates`, keeping each as it frees until all are held."""
        locks: dict[int, Lock] = {}
        try:
            with self._gate(wait, shared=False, record={**record, "collecting": len(candidates)}):
                while True:
                    for slot in candidates:
                        if slot in locks:
                            continue
                        lock = self._take(slot, record)
                        if lock is not None:
                            locks[slot] = lock
                    if len(locks) == len(candidates):
                        return locks
                    wait()
                    time.sleep(POLL)
        except BaseException:
            for lock in locks.values():
                lock.close()
            raise

    @contextlib.contextmanager
    def acquire(
        self,
        shell: Shell,
        what: str = "this step",
        *,
        slots: int = 1,
    ) -> Iterator[Shell]:
        """Hold up to `slots` slots, those free once one is; the shell it yields sizes nextest."""
        with self._lease(shell, what, slots, every=False) as leased:
            yield leased

    @contextlib.contextmanager
    def _lease(self, shell: Shell, what: str, slots: int, *, every: bool) -> Iterator[Shell]:
        if Lease.decode(shell.env) is not None:
            yield shell
            return
        candidates = self.candidates(shell.env)
        count = min(self.granted(slots), len(candidates))
        record = {
            "pid": os.getpid(),
            "lane": shell.env.get("CONVEX_EMBEDDED_BUDGET_LANE") or shell.cwd.name,
            "command": shell.env.get(COMMAND) or " ".join(sys.argv[1:]),
        }
        with contextlib.ExitStack() as waits:
            wait = self._waiting(shell, what, waits)
            locks = (
                self._all(wait, record, list(range(self.slots)))
                if every
                else self._free(wait, count, record, candidates)
            )
        try:
            cores = str(self.cores * len(locks))
            yield shell.with_env({LEASE: cores, "NEXTEST_TEST_THREADS": cores})
        finally:
            for lock in locks.values():
                lock.close()

    def holds(self, env: Mapping[str, str]) -> str | None:
        """Name what of the budget a process running with `env` holds, or `None`."""
        if Lease.decode(env) is not None:
            return "budget slots"
        if str(self.jobserver.fifo) in env.get("MAKEFLAGS", ""):
            return "a jobserver token"
        return None

    def ordered(self, env: Mapping[str, str], action: str) -> None:
        """Refuse `action`, a wait on a lease or a file lock, while `env` holds part of the budget.

        The budget is taken last and released first: a holder of slots or a token that waits on a
        lock can wait on a holder of that lock who waits for those slots, and neither ever runs.
        """
        held = self.holds(env)
        if held is not None:
            raise RefusalError(
                action=action,
                reason=f"this process holds {held}, which are taken after every lock and lease",
                fix="take the lock or lease before the budget",
            )

    def granted(self, slots: int) -> int:
        """Return how many slots a request for `slots` holds: at least one, at most every one."""
        return min(max(1, slots), self.slots)

    @contextlib.contextmanager
    def exclusive(
        self,
        shell: Shell,
        what: str = "this measurement",
        *,
        patience: float = PATIENCE,
        record: Path | None = None,
    ) -> Iterator[Shell]:
        """Hold every slot and every jobserver token, so nothing else the budget runs competes.

        A wall-clock measurement takes it after its builds: other lanes' tests, mutants and build
        jobs wait instead of skewing what it measures. It never yields on a partial drain: it
        refuses once `patience` passes with a token still held. With `record`, it writes how quiet
        the machine was.
        """
        if Lease.decode(shell.env) is not None:
            yield shell
            return
        with (
            self._lease(shell, what, self.slots, every=True) as leased,
            self.jobserver.drain(leased, what, patience=patience, record=record) as quiet,
        ):
            yield quiet

    def held(self, shell: Shell) -> str:
        """Name each process holding slots once, with how many it holds."""
        counts: dict[tuple[int, str, str], int] = {}
        for holder in self.holders(shell):
            key = (holder.pid, holder.lane, holder.command)
            counts[key] = counts.get(key, 0) + 1
        return "; ".join(
            f"{lane} `{command}` (pid {pid}, {count} slot{'s' if count > 1 else ''})"
            for (pid, lane, command), count in counts.items()
        )

    def holders(self, shell: Shell) -> list[Holder]:
        """Return the slots held right now, each by the process whose descriptor holds it."""
        recorded = [
            Holder.decode(slot, fields)
            for slot in range(self.slots + self.reserved)
            if (fields := Lock.holder(self._path(slot))) is not None
        ]
        if not recorded:
            return []
        owners = Lock.owners(shell, [self._path(holder.slot) for holder in recorded])
        return [
            holder.verified(owners.get(self._path(holder.slot).name, ())) for holder in recorded
        ]
