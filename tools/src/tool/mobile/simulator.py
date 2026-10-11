from dataclasses import dataclass
import json
import os
from pathlib import Path
import select
import sys
import time
from typing import TYPE_CHECKING, ClassVar

from tool.core.error import FailureError, MissingError
from tool.core.holder import COMMAND, Holder
from tool.core.lock import Lock
from tool.core.screen import Screen

if TYPE_CHECKING:
    from collections.abc import Callable, Iterator

    from tool.core.shell import Process, Shell
    from tool.core.workspace import Workspace


@dataclass(frozen=True, slots=True)
class Simulator:
    """The iOS simulator a checkout runs its app on, held for as long as a run uses it.

    Each checkout has a simulator of its own, named for its workspace key and created the first
    time it is wanted: every lane's app is the same bundle, so a lane installing it on a simulator
    another lane runs replaces that lane's app mid-run. A run holds an `flock` on its checkout's
    simulator (`~/.cache/convex-embedded/simulator-<workspace key>.lock`), so two runs of one
    checkout take turns and a waiter is told who holds it. A run shuts the simulator down after it
    when it booted it.
    """

    MARK: ClassVar[str] = "convex-embedded-diagnostics"
    # A hang guard, deciding no outcome: the app logs a line per workload and the slowest takes
    # minutes, so this long a silence is an app that died, never started its JavaScript, or hung.
    SILENCE: ClassVar[float] = 15 * 60

    shell: Shell
    udid: str
    name: str
    booted: bool
    lock: Lock

    @classmethod
    def open(cls, shell: Shell, workspace: Workspace, what: str) -> Simulator:
        """Return this checkout's simulator, held, booted, and created when it has none."""
        name = f"convex-embedded {workspace.root.name} {workspace.key[:8]}"
        lock = cls.hold(shell, workspace.key, name, what)
        try:
            udid, booted = cls.find(shell, name)
            simulator = cls(shell, udid, name, booted=booted, lock=lock)
        except BaseException:
            lock.close()
            raise
        try:
            if booted:
                shell.run("xcrun", "simctl", "boot", udid)
            shell.run("xcrun", "simctl", "bootstatus", udid)
        except BaseException:
            simulator.close()
            raise
        return simulator

    @staticmethod
    def find(shell: Shell, name: str) -> tuple[str, bool]:
        """Return the udid of the simulator named `name` and whether it needs booting.

        One that does not exist is created with the first available iPhone's kind and runtime.
        """
        listed = json.loads(shell.read("xcrun", "simctl", "list", "devices", "available", "-j"))
        phones = [
            (runtime, device)
            for runtime, devices in listed.get("devices", {}).items()
            for device in devices
            if str(device.get("name", "")).startswith("iPhone")
        ]
        own = next((device for _, device in phones if device.get("name") == name), None)
        if own is not None:
            return str(own["udid"]), own.get("state") != "Booted"
        template = next((pair for pair in phones if pair[1].get("deviceTypeIdentifier")), None)
        if template is None:
            raise MissingError(
                what="an available iPhone simulator to copy",
                fix="add one in Xcode; tool installs no system software",
            )
        runtime, device = template
        kind = str(device["deviceTypeIdentifier"])
        return shell.read("xcrun", "simctl", "create", name, kind, runtime).strip(), True

    @classmethod
    def hold(cls, shell: Shell, key: str, name: str, what: str) -> Lock:
        """Take the checkout's simulator lock, waiting while another run holds it, named."""
        cache = Path(shell.env.get("XDG_CACHE_HOME") or Path.home() / ".cache") / "convex-embedded"
        cache.mkdir(parents=True, exist_ok=True)
        path = cache / f"simulator-{key}.lock"
        lock = Lock.open(path, block=False)
        if lock is None:
            with shell.waiting(f"{name}: {what} waits for {cls.describe(shell, path)}"):
                lock = Lock.open(path)
        lock.write(
            {
                "pid": os.getpid(),
                "lane": shell.cwd.name,
                "command": shell.env.get(COMMAND) or " ".join(sys.argv[1:]),
                "what": what,
                "since": time.time(),
            },
        )
        return lock

    @staticmethod
    def describe(shell: Shell, path: Path) -> str:
        fields = Lock.holder(path)
        if fields is None:
            return "a holder that just let go"
        owners = Lock.owners(shell, [path]).get(path.name, [])
        holder = Holder.decode(fields).verified(owners)
        held = Screen.span(time.time() - holder.since) if holder.since else "?"
        return f"{holder.lane} `{holder.command}` (pid {holder.pid}, held {held})"

    def diagnose(self, app: Path, bundle: str, log: Path) -> tuple[list[object], list[str]]:
        """Install `app`, launch it, and return the rows and errors it logs until it is done.

        The device's log streams from before the launch, so no line is missed; the stream and the
        app are stopped however the run ends.
        """
        shell = self.shell
        shell.run("xcrun", "simctl", "install", self.udid, app)
        stream = shell.spawn(
            "xcrun",
            "simctl",
            "spawn",
            self.udid,
            "log",
            "stream",
            "--style",
            "ndjson",
            "--level",
            "debug",
            "--predicate",
            f'eventMessage CONTAINS "{self.MARK}"',
            log=log,
            piped=True,
        )
        try:
            shell.run("xcrun", "simctl", "launch", "--terminate-running-process", self.udid, bundle)
            return self.rows(stream)
        finally:
            stream.terminate()
            stream.wait()
            shell.run("xcrun", "simctl", "terminate", self.udid, bundle, check=False)

    def rows(self, stream: Process) -> tuple[list[object], list[str]]:
        """Return the rows and the workload errors the app logged, once it logs `done`."""
        rows: list[object] = []
        errors: list[str] = []
        for message in self.messages(stream, lambda: self.awaited(rows, errors)):
            text = message.split(self.MARK, 1)[1].strip()
            if text == "done":
                return rows, errors
            if text.startswith("error"):
                errors.append(text.removeprefix("error").strip())
            else:
                rows.append(json.loads(text))
        raise FailureError(what="the diagnostics run", detail="the device's log ended first")

    @staticmethod
    def awaited(rows: list[object], errors: list[str]) -> str:
        """Name what the run waited for when the app fell silent, for the hang guard."""
        if not rows and not errors:
            return "the app's first diagnostics line (its JavaScript never ran a workload)"
        last = rows[-1] if rows else None
        workload = last.get("workload") if isinstance(last, dict) else None
        return f"the app's next diagnostics line after {workload or 'a workload error'}"

    def messages(self, stream: Process, awaited: Callable[[], str]) -> Iterator[str]:
        """Yield each logged message that carries `MARK`; fail once the app is silent too long.

        The stream is read from its descriptor, never through a buffered reader, so a line the
        reader had already taken in can never sit unseen while the guard counts silence.
        """
        out = stream.stdout
        if out is None:
            return
        pending = b""
        while True:
            ready, _, _ = select.select([out], [], [], self.SILENCE)
            if not ready:
                raise FailureError(
                    what="the diagnostics run",
                    detail=f"{self.name} logged nothing for {int(self.SILENCE // 60)} minutes "
                    f"while the run waited for {awaited()}",
                )
            chunk = os.read(out.fileno(), 1 << 16)
            if not chunk:
                return
            *lines, pending = (pending + chunk).split(b"\n")
            for line in lines:
                try:
                    event = json.loads(line)
                except ValueError:
                    continue
                message = event.get("eventMessage") if isinstance(event, dict) else None
                if isinstance(message, str) and self.MARK in message:
                    yield message

    def close(self) -> None:
        """Shut the simulator down when this run booted it, and let it go."""
        try:
            if self.booted:
                self.shell.run("xcrun", "simctl", "shutdown", self.udid, check=False)
        finally:
            self.lock.close()
